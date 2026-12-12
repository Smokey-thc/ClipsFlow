use std::collections::VecDeque;
use std::fs::File;
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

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
    cur: Option<(u64, BufWriter<File>, u64, i64)>,
    next_chunk: u64,
    index: VecDeque<Entry>,
    newest_video: i64,
    pub sps: Vec<u8>,
    pub pps: Vec<u8>,
}

const CHUNK: i64 = 10 * 10_000_000;

impl Ring {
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
            next_chunk: 0,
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
            let rotate = match &self.cur {
                None => true,
                Some((_, _, _, start)) => p.key && p.pts - start >= CHUNK,
            };
            if rotate {
                let id = self.next_chunk;
                self.next_chunk += 1;
                let f = BufWriter::with_capacity(256 * 1024, File::create(self.path(id))?);
                if let Some((_, mut w, _, _)) = self.cur.take() {
                    w.flush()?;
                }
                self.cur = Some((id, f, 0, p.pts));
            }
        }
        let Some((chunk, w, pos, _)) = self.cur.as_mut() else { return Ok(()) };
        w.write_all(&p.data)?;
        self.index.push_back(Entry { track, pts: p.pts, dur: p.dur, key: p.key, chunk: *chunk, off: *pos, len: p.data.len() as u32 });
        *pos += p.data.len() as u64;
        self.prune();
        Ok(())
    }

    fn prune(&mut self) {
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
            for id in first.saturating_sub(50)..first {
                let p = self.path(id);
                if p.exists() {
                    let _ = std::fs::remove_file(p);
                }
            }
        }
    }

    pub fn buffered_secs(&self) -> u32 {
        let first = self.index.iter().find(|e| e.track == VIDEO).map(|e| e.pts).unwrap_or(self.newest_video);
        ((self.newest_video - first).max(0) / 10_000_000) as u32
    }

    pub fn snapshot(&mut self, secs: u32, end: Option<i64>) -> std::io::Result<(Vec<Entry>, Vec<Vec<Entry>>)> {
        if let Some((_, w, _, _)) = self.cur.as_mut() {
            w.flush()?;
        }
        let end = end.unwrap_or(self.newest_video).min(self.newest_video);
        let from = end - secs as i64 * 10_000_000;
        let start_key = self
            .index
            .iter()
            .filter(|e| e.track == VIDEO && e.key && e.pts <= from)
            .map(|e| e.pts)
            .last()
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
        ChunkReader { dir: self.dir.clone(), run: self.run, open: None }
    }
}

pub struct ChunkReader {
    dir: PathBuf,
    run: u64,
    open: Option<(u64, File)>,
}

impl ChunkReader {
    pub fn read(&mut self, e: &Entry, buf: &mut Vec<u8>) -> std::io::Result<()> {
        if self.open.as_ref().map(|(c, _)| *c) != Some(e.chunk) {
            self.open = Some((e.chunk, File::open(self.dir.join(format!("n_{}_{:05}.pkt", self.run, e.chunk)))?));
        }
        let f = &mut self.open.as_mut().unwrap().1;
        f.seek(SeekFrom::Start(e.off))?;
        buf.resize(e.len as usize, 0);
        f.read_exact(buf)
    }
}
