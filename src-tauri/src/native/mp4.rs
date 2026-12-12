use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

use super::h264;
use super::ring::{ChunkReader, Entry};

const VTS: u64 = 90_000;
const MOVIE_TS: u64 = 1000;

struct B(Vec<u8>);
impl B {
    fn new() -> Self {
        B(Vec::new())
    }
    fn u8(&mut self, v: u8) -> &mut Self {
        self.0.push(v);
        self
    }
    fn u16(&mut self, v: u16) -> &mut Self {
        self.0.extend_from_slice(&v.to_be_bytes());
        self
    }
    fn u32(&mut self, v: u32) -> &mut Self {
        self.0.extend_from_slice(&v.to_be_bytes());
        self
    }
    fn u64(&mut self, v: u64) -> &mut Self {
        self.0.extend_from_slice(&v.to_be_bytes());
        self
    }
    fn bytes(&mut self, v: &[u8]) -> &mut Self {
        self.0.extend_from_slice(v);
        self
    }
    fn zeros(&mut self, n: usize) -> &mut Self {
        self.0.resize(self.0.len() + n, 0);
        self
    }
}

fn boxed(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(body.len() + 8);
    v.extend_from_slice(&((body.len() + 8) as u32).to_be_bytes());
    v.extend_from_slice(kind);
    v.extend_from_slice(body);
    v
}
fn full(kind: &[u8; 4], version: u8, flags: u32, body: &[u8]) -> Vec<u8> {
    let mut b = vec![version, (flags >> 16) as u8, (flags >> 8) as u8, flags as u8];
    b.extend_from_slice(body);
    boxed(kind, &b)
}
fn cat(parts: &[Vec<u8>]) -> Vec<u8> {
    parts.concat()
}

const MATRIX: [u32; 9] = [0x10000, 0, 0, 0, 0x10000, 0, 0, 0, 0x40000000];

fn tkhd(id: u32, dur: u64, audio: bool, w: u32, h: u32, alt_group: u16, enabled: bool) -> Vec<u8> {
    let mut b = B::new();
    b.u32(0).u32(0).u32(id).u32(0).u32(dur as u32).zeros(8).u16(0).u16(alt_group).u16(if audio { 0x0100 } else { 0 }).u16(0);
    for m in MATRIX {
        b.u32(m);
    }
    b.u32(w << 16).u32(h << 16);
    full(b"tkhd", 0, if enabled { 3 } else { 2 }, &b.0)
}

fn audio_names(n: usize) -> &'static [&'static str] {
    match n {
        3 => &["Spiel + Mikrofon", "Spiel", "Mikrofon"],
        2 => &["Spiel + Mikrofon", "Spur 2"],
        _ => &["Clips Flow Audio"],
    }
}

fn mdhd(ts: u64, dur: u64) -> Vec<u8> {
    let mut b = B::new();
    b.u32(0).u32(0).u32(ts as u32).u32(dur as u32).u16(0x55C4).u16(0);
    full(b"mdhd", 0, 0, &b.0)
}

fn hdlr(kind: &[u8; 4], name: &str) -> Vec<u8> {
    let mut b = B::new();
    b.u32(0).bytes(kind).zeros(12).bytes(name.as_bytes()).u8(0);
    full(b"hdlr", 0, 0, &b.0)
}

fn dinf() -> Vec<u8> {
    let url = full(b"url ", 0, 1, &[]);
    let mut d = B::new();
    d.u32(1).bytes(&url);
    boxed(b"dinf", &full(b"dref", 0, 0, &d.0))
}

fn runs(vals: &[u32]) -> Vec<(u32, u32)> {
    let mut r: Vec<(u32, u32)> = Vec::new();
    for &v in vals {
        match r.last_mut() {
            Some((n, x)) if *x == v => *n += 1,
            _ => r.push((1, v)),
        }
    }
    r
}
fn table(kind: &[u8; 4], rs: &[(u32, u32)]) -> Vec<u8> {
    let mut b = B::new();
    b.u32(rs.len() as u32);
    for (n, v) in rs {
        b.u32(*n).u32(*v);
    }
    full(kind, 0, 0, &b.0)
}
fn stsz(sizes: &[u32]) -> Vec<u8> {
    let mut b = B::new();
    b.u32(0).u32(sizes.len() as u32);
    for s in sizes {
        b.u32(*s);
    }
    full(b"stsz", 0, 0, &b.0)
}
fn stco(offs: &[u64]) -> Vec<u8> {
    let mut b = B::new();
    b.u32(offs.len() as u32);
    if offs.last().copied().unwrap_or(0) > u32::MAX as u64 {
        for o in offs {
            b.u64(*o);
        }
        full(b"co64", 0, 0, &b.0)
    } else {
        for o in offs {
            b.u32(*o as u32);
        }
        full(b"stco", 0, 0, &b.0)
    }
}
fn stsc_one() -> Vec<u8> {
    let mut b = B::new();
    b.u32(1).u32(1).u32(1).u32(1);
    full(b"stsc", 0, 0, &b.0)
}
fn elst(edits: &[(u64, i64)]) -> Vec<u8> {
    let mut b = B::new();
    b.u32(edits.len() as u32);
    for (dur, t) in edits {
        b.u32(*dur as u32).u32(*t as i32 as u32).u16(1).u16(0);
    }
    boxed(b"edts", &full(b"elst", 0, 0, &b.0))
}

fn avc1(w: u32, h: u32, sps: &[u8], pps: &[u8]) -> Vec<u8> {
    let mut c = B::new();
    c.u8(1).u8(sps[1]).u8(sps[2]).u8(sps[3]).u8(0xFF).u8(0xE1).u16(sps.len() as u16).bytes(sps).u8(1).u16(pps.len() as u16).bytes(pps);
    let avcc = boxed(b"avcC", &c.0);
    let mut col = B::new();
    col.bytes(b"nclx").u16(1).u16(1).u16(1).u8(0);
    let colr = boxed(b"colr", &col.0);
    let mut b = B::new();
    b.zeros(6).u16(1).zeros(16).u16(w as u16).u16(h as u16).u32(0x00480000).u32(0x00480000).u32(0).u16(1).zeros(32).u16(0x18).u16(0xFFFF).bytes(&avcc).bytes(&colr);
    boxed(b"avc1", &b.0)
}

fn desc(tag: u8, body: &[u8]) -> Vec<u8> {
    let mut v = vec![tag, 0x80, 0x80, 0x80, body.len() as u8];
    v.extend_from_slice(body);
    v
}
fn mp4a(rate: u32, asc: &[u8]) -> Vec<u8> {
    let dsi = desc(5, asc);
    let mut dc = B::new();
    dc.u8(0x40).u8(0x15).u8(0).u16(0).u32(160_000).u32(160_000).bytes(&dsi);
    let dcd = desc(4, &dc.0);
    let mut es = B::new();
    es.u16(2).u8(0).bytes(&dcd).bytes(&desc(6, &[2]));
    let esds = full(b"esds", 0, 0, &desc(3, &es.0));
    let mut b = B::new();
    b.zeros(6).u16(1).zeros(8).u16(2).u16(16).u16(0).u16(0).u32(rate << 16).bytes(&esds);
    boxed(b"mp4a", &b.0)
}

pub struct ClipInfo {
    pub duration: f64,
    pub frames: usize,
    pub bytes: u64,
}

#[allow(clippy::too_many_arguments)]
pub fn write(out: &Path, video: &[Entry], audio: &[Vec<Entry>], reader: &mut ChunkReader, sps: &[u8], pps: &[u8], w: u32, h: u32, rate: u32) -> std::io::Result<ClipInfo> {
    let err = |m: &str| std::io::Error::other(m.to_string());
    if video.is_empty() {
        return Err(err("keine Bilder im Puffer"));
    }
    if sps.len() < 4 || pps.is_empty() {
        return Err(err("kein SPS/PPS vom Encoder"));
    }
    let start = video[0].pts;
    let video: Vec<Entry> = video.iter().filter(|e| e.pts >= start).copied().collect();

    let mut raw = Vec::new();
    let mut conv = Vec::new();
    let mut vsizes = Vec::with_capacity(video.len());
    for e in &video {
        reader.read(e, &mut raw)?;
        h264::to_avcc(&raw, &mut conv);
        vsizes.push(conv.len() as u32);
    }
    let asizes: Vec<Vec<u32>> = audio.iter().map(|t| t.iter().map(|e| e.len).collect()).collect();

    let tick = |t: i64| ((t - start) as i128 * VTS as i128 / 10_000_000) as i64;
    let p: Vec<i64> = video.iter().map(|e| tick(e.pts)).collect();
    let mut s = p.clone();
    s.sort_unstable();
    let shift = p.iter().zip(&s).map(|(pi, si)| si - pi).max().unwrap_or(0).max(0);
    let dts: Vec<i64> = s.iter().map(|x| x - shift - (s[0] - shift)).collect();
    let frame = (video[0].dur.max(1) as i128 * VTS as i128 / 10_000_000) as u32;
    let mut deltas: Vec<u32> = dts.windows(2).map(|w| (w[1] - w[0]).max(1) as u32).collect();
    deltas.push(frame.max(1));
    let ctts: Vec<u32> = p.iter().zip(&dts).map(|(pi, di)| (pi - (s[0] - shift) - di).max(0) as u32).collect();
    let first_cts = shift;
    let vdur: u64 = deltas.iter().map(|d| *d as u64).sum();
    let keys: Vec<u32> = video.iter().enumerate().filter(|(_, e)| e.key).map(|(i, _)| i as u32 + 1).collect();

    let adur_total: Vec<u64> = audio.iter().map(|t| t.len() as u64 * 1024).collect();
    let a_offset_ms: Vec<u64> = audio.iter().map(|t| t.first().map(|a| ((a.pts - start).max(0) / 10_000) as u64).unwrap_or(0)).collect();
    let names = audio_names(audio.len());

    let build_moov = |vofs: &[u64], aofs: &[Vec<u64>]| -> Vec<u8> {
        let a_movie = (0..audio.len()).map(|k| adur_total[k] * MOVIE_TS / rate as u64 + a_offset_ms[k]).max().unwrap_or(0);
        let movie_dur = (vdur * MOVIE_TS / VTS).max(a_movie);
        let mut mv = B::new();
        mv.u32(0).u32(0).u32(MOVIE_TS as u32).u32(movie_dur as u32).u32(0x00010000).u16(0x0100).zeros(10);
        for m in MATRIX {
            mv.u32(m);
        }
        mv.zeros(24).u32(audio.len() as u32 + 2);
        let mvhd = full(b"mvhd", 0, 0, &mv.0);

        let mut vst = vec![full(b"stsd", 0, 0, &cat(&[1u32.to_be_bytes().to_vec(), avc1(w, h, sps, pps)])), table(b"stts", &runs(&deltas))];
        if ctts.iter().any(|c| *c != 0) {
            vst.push(table(b"ctts", &runs(&ctts)));
        }
        vst.push({
            let mut b = B::new();
            b.u32(keys.len() as u32);
            for k in &keys {
                b.u32(*k);
            }
            full(b"stss", 0, 0, &b.0)
        });
        vst.extend([stsc_one(), stsz(&vsizes), stco(vofs)]);
        let vminf = boxed(b"minf", &cat(&[full(b"vmhd", 0, 1, &[0; 8]), dinf(), boxed(b"stbl", &cat(&vst))]));
        let vtrak = boxed(
            b"trak",
            &cat(&[
                tkhd(1, vdur * MOVIE_TS / VTS, false, w, h, 0, true),
                elst(&[(vdur * MOVIE_TS / VTS, first_cts)]),
                boxed(b"mdia", &cat(&[mdhd(VTS, vdur), hdlr(b"vide", "LightClips Video"), vminf])),
            ]),
        );
        let mut parts = vec![mvhd, vtrak];
        for (k, track) in audio.iter().enumerate() {
            let ast = vec![
                full(b"stsd", 0, 0, &cat(&[1u32.to_be_bytes().to_vec(), mp4a(rate, &super::aac::audio_specific_config(rate))])),
                table(b"stts", &[(track.len() as u32, 1024)]),
                stsc_one(),
                stsz(&asizes[k]),
                stco(&aofs[k]),
            ];
            let aminf = boxed(b"minf", &cat(&[full(b"smhd", 0, 0, &[0; 4]), dinf(), boxed(b"stbl", &cat(&ast))]));
            let adur_movie = adur_total[k] * MOVIE_TS / rate as u64;
            let mut edits = Vec::new();
            if a_offset_ms[k] > 0 {
                edits.push((a_offset_ms[k], -1));
            }
            edits.push((adur_movie, 0));
            let name = names.get(k).copied().unwrap_or("Ton");
            parts.push(boxed(
                b"trak",
                &cat(&[
                    tkhd(2 + k as u32, adur_movie + a_offset_ms[k], true, 0, 0, if audio.len() > 1 { 1 } else { 0 }, k == 0),
                    elst(&edits),
                    boxed(b"mdia", &cat(&[mdhd(rate as u64, adur_total[k]), hdlr(b"soun", name), aminf])),
                ]),
            ));
        }
        boxed(b"moov", &cat(&parts))
    };

    let mut order: Vec<(usize, usize, i64)> = Vec::with_capacity(video.len() + audio.iter().map(|t| t.len()).sum::<usize>());
    for (i, e) in video.iter().enumerate() {
        order.push((0, i, e.pts));
    }
    for (k, t) in audio.iter().enumerate() {
        for (i, e) in t.iter().enumerate() {
            order.push((k + 1, i, e.pts));
        }
    }
    order.sort_by_key(|(tr, i, t)| (*t, *tr, *i));
    let mut vi = 0;
    for o in order.iter_mut() {
        if o.0 == 0 {
            o.1 = vi;
            vi += 1;
        }
    }

    let ftyp = boxed(b"ftyp", &cat(&[b"isom".to_vec(), 512u32.to_be_bytes().to_vec(), b"isomiso2avc1mp41".to_vec()]));
    let total: u64 = vsizes.iter().map(|x| *x as u64).sum::<u64>() + asizes.iter().flatten().map(|x| *x as u64).sum::<u64>();
    let big = total + 1_000_000 > u32::MAX as u64;
    let ph = |n: usize| vec![if big { u64::MAX } else { 1 }; n];
    let ph_a: Vec<Vec<u64>> = audio.iter().map(|t| ph(t.len())).collect();
    let moov_len = build_moov(&ph(video.len()), &ph_a).len() as u64;
    let mdat_hdr: u64 = if big { 16 } else { 8 };
    let mut pos = ftyp.len() as u64 + moov_len + mdat_hdr;
    let mut vofs = vec![0u64; video.len()];
    let mut aofs: Vec<Vec<u64>> = audio.iter().map(|t| vec![0u64; t.len()]).collect();
    for (tr, i, _) in &order {
        if *tr == 0 {
            vofs[*i] = pos;
            pos += vsizes[*i] as u64;
        } else {
            aofs[tr - 1][*i] = pos;
            pos += asizes[tr - 1][*i] as u64;
        }
    }
    let moov = build_moov(&vofs, &aofs);
    debug_assert_eq!(moov.len() as u64, moov_len);

    let mut f = BufWriter::with_capacity(1 << 20, File::create(out)?);
    f.write_all(&ftyp)?;
    f.write_all(&moov)?;
    if big {
        f.write_all(&1u32.to_be_bytes())?;
        f.write_all(b"mdat")?;
        f.write_all(&(total + 16).to_be_bytes())?;
    } else {
        f.write_all(&((total + 8) as u32).to_be_bytes())?;
        f.write_all(b"mdat")?;
    }
    for (tr, i, _) in &order {
        if *tr == 0 {
            reader.read(&video[*i], &mut raw)?;
            h264::to_avcc(&raw, &mut conv);
            f.write_all(&conv)?;
        } else {
            reader.read(&audio[tr - 1][*i], &mut raw)?;
            f.write_all(&raw)?;
        }
    }
    f.flush()?;
    Ok(ClipInfo { duration: vdur as f64 / VTS as f64, frames: video.len(), bytes: ftyp.len() as u64 + moov_len + mdat_hdr + total })
}
