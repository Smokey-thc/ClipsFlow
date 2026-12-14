use std::collections::VecDeque;
use std::fs::File;
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

const BLOCK: usize = 1 << 20;
const SPARE_BLOCKS: usize = 4;

type Block = Arc<RwLock<Vec<u8>>>;

#[derive(Default)]
struct Mem {
    first: u64,
    blocks: VecDeque<Block>,
    spare: Vec<Block>,
    end: u64,
    max: u64,
}

impl Mem {
    fn append(&mut self, mut data: &[u8]) -> std::io::Result<u64> {
        let at = self.end;
        while !data.is_empty() {
            let full = self.blocks.back().map(|b| b.read().map(|v| v.len() >= BLOCK).unwrap_or(true)).unwrap_or(true);
            if full {
                let b = self.spare.pop().unwrap_or_else(|| Arc::new(RwLock::new(Vec::with_capacity(BLOCK))));
                self.blocks.push_back(b);
            }
            let last = self.blocks.back().unwrap();
            let mut v = last.write().map_err(|_| std::io::Error::other("Puffer gesperrt"))?;
            let n = (BLOCK - v.len()).min(data.len());
            v.extend_from_slice(&data[..n]);
            data = &data[n..];
            self.end += n as u64;
        }
        Ok(at)
    }

    fn release_before(&mut self, off: u64) {
        while self.blocks.len() > 1 && (self.first + 1) * BLOCK as u64 <= off {
            let b = self.blocks.pop_front().unwrap();
            self.first += 1;
            if self.spare.len() < SPARE_BLOCKS && Arc::strong_count(&b) == 1 {
                if let Ok(mut v) = b.write() {
                    v.clear();
                }
                self.spare.push(b);
            }
        }
    }
}

#[derive(Clone)]
struct MemView {
    first: u64,
    blocks: Vec<Block>,
}

impl MemView {
    fn read(&self, off: u64, len: usize, buf: &mut Vec<u8>) -> std::io::Result<()> {
        buf.clear();
        let (mut off, mut left) = (off, len);
        while left > 0 {
            let id = (off / BLOCK as u64).checked_sub(self.first).ok_or_else(|| std::io::Error::other("Puffer-Stück schon weg"))?;
            let b = self.blocks.get(id as usize).ok_or_else(|| std::io::Error::other("Puffer-Stück fehlt"))?;
            let v = b.read().map_err(|_| std::io::Error::other("Puffer gesperrt"))?;
            let at = (off % BLOCK as u64) as usize;
            let n = left.min(BLOCK - at);
            buf.extend_from_slice(v.get(at..at + n).ok_or_else(|| std::io::Error::other("Puffer-Stück zu kurz"))?);
            off += n as u64;
            left -= n;
        }
        Ok(())
    }
}

use super::Packet;

pub const VIDEO: u8 = 0;
pub const AUDIO: u8 = 1;
pub const AUDIO_GAME: u8 = 2;
pub const AUDIO_MIC: u8 = 3;
pub const MAX_AUDIO: u8 = 3;

#[derive(Clone, Copy, Debug)]
pub struct Entry {
    pub track: u8,
    pub pts: i64,
    pub dur: i64,
    pub key: bool,
    chunk: u64,
    off: u64,
    pub len: u32,
}

pub struct Ring {
    dir: PathBuf,
    run: u64,
    keep: i64,
    cur: Option<(u64, Option<BufWriter<File>>, u64, i64)>,
    mem: Option<Mem>,
    next_chunk: u64,
    gc_from: u64,
    cut_by_limit: bool,
    index: VecDeque<Entry>,
    newest_video: i64,
    pub sps: Vec<u8>,
    pub pps: Vec<u8>,
}

const CHUNK: i64 = 10 * 10_000_000;

impl Ring {
    pub fn new_mem(dir: &Path, keep_secs: u32, run: u64, max_bytes: u64) -> std::io::Result<Self> {
        let mut r = Self::new(dir, keep_secs, run)?;
        r.mem = Some(Mem { max: max_bytes, ..Default::default() });
        Ok(r)
    }

    #[cfg(test)]
    pub fn ram_bytes(&self) -> u64 {
        self.mem.as_ref().map(|m| ((m.blocks.len() + m.spare.len()) * BLOCK) as u64).unwrap_or(0)
    }

    pub fn new(dir: &Path, keep_secs: u32, run: u64) -> std::io::Result<Self> {
        std::fs::create_dir_all(dir)?;
        for e in std::fs::read_dir(dir)?.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if n.starts_with("n_") && n.ends_with(".pkt") {
                let _ = std::fs::remove_file(e.path());
            }
        }
        Ok(Self {
            dir: dir.to_path_buf(),
            run,
            keep: keep_secs as i64 * 10_000_000,
            cur: None,
            mem: None,
            next_chunk: 0,
            gc_from: 0,
            cut_by_limit: false,
            index: VecDeque::new(),
            newest_video: 0,
            sps: Vec::new(),
            pps: Vec::new(),
        })
    }

    fn path(&self, chunk: u64) -> PathBuf {
        self.dir.join(format!("n_{}_{chunk:05}.pkt", self.run))
    }

    pub fn push(&mut self, track: u8, p: &Packet) -> std::io::Result<()> {
        if track == VIDEO {
            self.newest_video = self.newest_video.max(p.pts);
            if p.key {
                if let Some((sps, pps)) = super::h264::param_sets(&p.data) {
                    self.sps = sps;
                    self.pps = pps;
                }
            }
            let rotate = self.mem.is_none() && match &self.cur {
                None => true,
                Some((_, _, _, start)) => p.key && p.pts - start >= CHUNK,
            };
            if rotate {
                let id = self.next_chunk;
                self.next_chunk += 1;
                let prev = self.cur.take();
                let f = Some(BufWriter::with_capacity(256 * 1024, File::create(self.path(id))?));
                if let Some((_, Some(mut w), _, _)) = prev {
                    w.flush()?;
                }
                self.cur = Some((id, f, 0, p.pts));
            }
        }
        if let Some(m) = self.mem.as_mut() {
            if track != VIDEO && self.index.is_empty() {
                return Ok(());
            }
            let off = m.append(&p.data)?;
            self.index.push_back(Entry { track, pts: p.pts, dur: p.dur, key: p.key, chunk: 0, off, len: p.data.len() as u32 });
            self.prune();
            return Ok(());
        }
        let Some((chunk, Some(w), pos, _)) = self.cur.as_mut() else { return Ok(()) };
        w.write_all(&p.data)?;
        self.index.push_back(Entry { track, pts: p.pts, dur: p.dur, key: p.key, chunk: *chunk, off: *pos, len: p.data.len() as u32 });
        *pos += p.data.len() as u64;
        self.prune();
        Ok(())
    }

    fn prune(&mut self) {
        if let Some(m) = self.mem.as_ref() {
            let (end, max) = (m.end, m.max);
            let mut cut = false;
            while self.index.len() > 1 && self.index.front().map(|e| end - e.off > max).unwrap_or(false) {
                self.index.pop_front();
                cut = true;
            }
            if cut {
                self.cut_by_limit = true;
                while self.index.front().map(|e| !(e.track == VIDEO && e.key)).unwrap_or(false) && self.index.len() > 1 {
                    self.index.pop_front();
                }
                let off = self.index.front().map(|e| e.off).unwrap_or(end);
                self.mem.as_mut().unwrap().release_before(off);
            }
        }
        let limit = self.newest_video - self.keep;
        let mut dropped_chunk = None;
        while let Some(e) = self.index.front() {
            if e.pts >= limit {
                break;
            }
            dropped_chunk = Some(e.chunk);
            self.index.pop_front();
        }
        if let (Some(_), Some(front)) = (dropped_chunk, self.index.front()) {
            let first = front.chunk;
            if let Some(m) = self.mem.as_mut() {
                let off = front.off;
                m.release_before(off);
                return;
            }
            for id in self.gc_from..first {
                let _ = std::fs::remove_file(self.path(id));
            }
            self.gc_from = self.gc_from.max(first);
        }
    }

    pub fn cut_by_limit(&self) -> bool {
        self.cut_by_limit
    }

    pub fn buffered_secs(&self) -> u32 {
        let first = self.index.iter().find(|e| e.track == VIDEO).map(|e| e.pts).unwrap_or(self.newest_video);
        ((self.newest_video - first).max(0) / 10_000_000) as u32
    }

    pub fn snapshot(&mut self, secs: u32, end: Option<i64>) -> std::io::Result<(Vec<Entry>, Vec<Vec<Entry>>)> {
        if let Some((_, Some(w), _, _)) = self.cur.as_mut() {
            w.flush()?;
        }
        let end = end.unwrap_or(self.newest_video).min(self.newest_video);
        let from = end - secs as i64 * 10_000_000;
        let start_key = self
            .index
            .iter()
            .filter(|e| e.track == VIDEO && e.key && e.pts <= from)
            .map(|e| e.pts)
            .next_back()
            .or_else(|| self.index.iter().find(|e| e.track == VIDEO && e.key).map(|e| e.pts));
        let Some(start) = start_key else { return Ok((vec![], vec![])) };
        let pos = self.index.iter().position(|e| e.track == VIDEO && e.key && e.pts == start).unwrap_or(0);
        let mut video: Vec<Entry> = self.index.iter().skip(pos).filter(|e| e.track == VIDEO).copied().collect();
        if let Some(cut) = video.iter().position(|e| e.key && e.pts > end) {
            video.truncate(cut);
        }
        video.retain(|e| e.pts <= end);
        let audio: Vec<Vec<Entry>> = (AUDIO..=MAX_AUDIO)
            .map(|t| self.index.iter().filter(|e| e.track == t && e.pts >= start && e.pts <= end).copied().collect::<Vec<_>>())
            .filter(|v| !v.is_empty())
            .collect();
        Ok((video, audio))
    }

    pub fn reader(&self) -> ChunkReader {
        ChunkReader { dir: self.dir.clone(), run: self.run, open: None, mem: self.mem.as_ref().map(|m| MemView { first: m.first, blocks: m.blocks.iter().cloned().collect() }) }
    }
}

pub struct ChunkReader {
    dir: PathBuf,
    run: u64,
    open: Option<(u64, File)>,
    mem: Option<MemView>,
}

impl ChunkReader {
    pub fn read(&mut self, e: &Entry, buf: &mut Vec<u8>) -> std::io::Result<()> {
        if let Some(m) = &self.mem {
            return m.read(e.off, e.len as usize, buf);
        }
        if self.open.as_ref().map(|(c, _)| *c) != Some(e.chunk) {
            self.open = Some((e.chunk, File::open(self.dir.join(format!("n_{}_{:05}.pkt", self.run, e.chunk)))?));
        }
        let f = &mut self.open.as_mut().unwrap().1;
        f.seek(SeekFrom::Start(e.off))?;
        buf.resize(e.len as usize, 0);
        f.read_exact(buf)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pkt(pts: i64, key: bool, fill: u8) -> Packet {
        Packet { data: vec![fill; 1000], pts, dur: 166_666, key }
    }

    fn run(mem: bool) {
        let dir = std::env::temp_dir().join(format!("lc-ring-test-{mem}"));
        let mut r = if mem { Ring::new_mem(&dir, 30, 7, 1 << 30).unwrap() } else { Ring::new(&dir, 30, 7).unwrap() };
        for i in 0..60 * 60 {
            r.push(VIDEO, &pkt(i * 166_666, i % 60 == 0, (i % 251) as u8)).unwrap();
        }
        assert!(r.buffered_secs() >= 29 && r.buffered_secs() <= 31, "{}", r.buffered_secs());
        let (v, _) = r.snapshot(10, None).unwrap();
        assert!(v.len() >= 600);
        let mut rd = r.reader();
        let mut buf = Vec::new();
        for e in &v {
            rd.read(e, &mut buf).unwrap();
            assert_eq!(buf.len(), 1000);
            let i = e.pts / 166_666;
            assert!(buf.iter().all(|&b| b == (i % 251) as u8));
        }
        let files = std::fs::read_dir(&dir).unwrap().count();
        if mem {
            assert_eq!(files, 0);
            assert!(!r.cut_by_limit());
            assert!(r.ram_bytes() > 0 && r.ram_bytes() < 64 << 20);
        } else {
            assert!(files > 0 && files <= 6, "{files}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn disk_ring() {
        run(false);
    }

    #[test]
    fn ram_ring() {
        run(true);
    }

    #[test]
    fn ram_ring_big_packets_while_saving() {
        let dir = std::env::temp_dir().join("lc-ring-test-big");
        let mut r = Ring::new_mem(&dir, 10, 7, 1 << 30).unwrap();
        let big = |i: i64| Packet { data: vec![(i % 251) as u8; 300_000 + (i as usize % 7) * 100_000], pts: i * 166_666, dur: 166_666, key: i % 60 == 0 };
        for i in 0..1200 {
            r.push(VIDEO, &big(i)).unwrap();
        }
        let (v, _) = r.snapshot(5, None).unwrap();
        let mut rd = r.reader();
        for i in 1200..2400 {
            r.push(VIDEO, &big(i)).unwrap();
        }
        let mut buf = Vec::new();
        for e in &v {
            rd.read(e, &mut buf).unwrap();
            let i = e.pts / 166_666;
            assert_eq!(buf.len(), big(i).data.len());
            assert!(buf.iter().all(|&b| b == (i % 251) as u8));
        }
        let per_sec = 60 * 600_000u64;
        assert!(r.ram_bytes() < per_sec * 13, "{} MB", r.ram_bytes() >> 20);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    }

    #[test]
    fn ram_budget_for_five_minutes() {
        let cap = crate::recorder::ram_cap_mbps(300);
        assert_eq!(cap, 20);
        let mb = cap as u64 * (300 + crate::recorder::RAM_MARGIN_SECS) as u64 / 8;
        assert!(mb < 1000, "{mb} MB");
        assert_eq!(crate::recorder::ram_cap_mbps(30), 150);
    }

    #[test]
    fn ram_ring_hard_limit() {
        let dir = std::env::temp_dir().join("lc-ring-test-limit");
        let mut r = Ring::new_mem(&dir, 300, 7, 20 << 20).unwrap();
        for i in 0..3000i64 {
            r.push(VIDEO, &Packet { data: vec![(i % 251) as u8; 50_000], pts: i * 166_666, dur: 166_666, key: i % 60 == 0 }).unwrap();
        }
        assert!(r.ram_bytes() <= 26 << 20, "{} MB", r.ram_bytes() >> 20);
        assert!(r.cut_by_limit());
        let (v, _) = r.snapshot(300, None).unwrap();
        assert!(v[0].key);
        let mut rd = r.reader();
        let mut buf = Vec::new();
        for e in &v {
            rd.read(e, &mut buf).unwrap();
            assert!(buf.iter().all(|&b| b == ((e.pts / 166_666) % 251) as u8));
        }
    }
}
