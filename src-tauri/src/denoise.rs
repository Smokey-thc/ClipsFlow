use nnnoiseless::DenoiseState;
use std::collections::VecDeque;

const N: usize = DenoiseState::FRAME_SIZE;
const SCALE: f32 = 32768.0;

pub struct MicFilter {
    mode: u32,
    st: Option<Box<DenoiseState<'static>>>,
    hp: Biquad,
    inbuf: Vec<f32>,
    out: VecDeque<f32>,
    tmp_in: Vec<f32>,
    tmp_out: Vec<f32>,
    gain: f32,
    hold: u32,
}

impl MicFilter {
    pub fn new() -> Self {
        Self { mode: 0, st: None, hp: Biquad::highpass(80.0, 48_000.0), inbuf: Vec::with_capacity(N), out: VecDeque::new(), tmp_in: vec![0.0; N], tmp_out: vec![0.0; N], gain: 1.0, hold: 0 }
    }

    fn reset(&mut self, mode: u32) {
        self.mode = mode;
        self.inbuf.clear();
        self.out.clear();
        self.gain = 1.0;
        self.hold = 0;
        self.hp = Biquad::highpass(80.0, 48_000.0);
        if mode == 0 {
            self.st = None;
        } else {
            self.st.get_or_insert_with(DenoiseState::new);
            self.out.extend(std::iter::repeat_n(0.0, N));
        }
    }

    pub fn process(&mut self, stereo: &mut [f32], mode: u32) {
        let mode = mode.min(2);
        if mode != self.mode {
            self.reset(mode);
        }
        if mode == 0 {
            return;
        }
        for fr in stereo.as_chunks::<2>().0 {
            let m = self.hp.run((fr[0] + fr[1]) * 0.5);
            self.inbuf.push(m);
            if self.inbuf.len() == N {
                self.block();
            }
        }
        for fr in stereo.as_chunks_mut::<2>().0 {
            let v = self.out.pop_front().unwrap_or(0.0);
            fr[0] = v;
            fr[1] = v;
        }
    }

    fn block(&mut self) {
        let silent = self.inbuf.iter().all(|&x| x.abs() < 1e-7);
        if silent {
            self.out.extend(std::iter::repeat_n(0.0, N));
            self.inbuf.clear();
            return;
        }
        for (d, s) in self.tmp_in.iter_mut().zip(&self.inbuf) {
            *d = *s * SCALE;
        }
        self.inbuf.clear();
        let st = self.st.get_or_insert_with(DenoiseState::new);
        let vad = st.process_frame(&mut self.tmp_out, &self.tmp_in);
        if self.mode == 2 {
            let target = if vad > 0.55 {
                self.hold = 25;
                1.0
            } else if self.hold > 0 {
                self.hold -= 1;
                1.0
            } else {
                0.03
            };
            let k = if target > self.gain { 0.02 } else { 0.0004 };
            for v in self.tmp_out.iter_mut() {
                self.gain += (target - self.gain) * k;
                *v *= self.gain;
            }
        }
        self.out.extend(self.tmp_out.iter().map(|v| (v / SCALE).clamp(-1.0, 1.0)));
    }
}

struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: f32,
    z2: f32,
}

impl Biquad {
    fn highpass(f: f32, rate: f32) -> Self {
        let w = 2.0 * std::f32::consts::PI * f / rate;
        let (s, c) = w.sin_cos();
        let alpha = s / std::f32::consts::SQRT_2;
        let a0 = 1.0 + alpha;
        Self { b0: (1.0 + c) / 2.0 / a0, b1: -(1.0 + c) / a0, b2: (1.0 + c) / 2.0 / a0, a1: -2.0 * c / a0, a2: (1.0 - alpha) / a0, z1: 0.0, z2: 0.0 }
    }
    #[inline]
    fn run(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }
}

pub fn file_test(input: &str, output: &str, mode: u32) -> Result<String, String> {
    let raw = std::fs::read(input).map_err(|e| e.to_string())?;
    let mut s: Vec<f32> = raw.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
    let mut f = MicFilter::new();
    let t = std::time::Instant::now();
    for c in s.chunks_mut(960 * 2) {
        f.process(c, mode);
    }
    let el = t.elapsed();
    let secs = s.len() as f64 / 2.0 / 48_000.0;
    let bytes: Vec<u8> = s.iter().flat_map(|v| v.to_le_bytes()).collect();
    std::fs::write(output, bytes).map_err(|e| e.to_string())?;
    Ok(format!("{secs:.1} s Ton in {:.1} ms gefiltert = {:.3} % eines Kerns", el.as_secs_f64() * 1000.0, el.as_secs_f64() / secs * 100.0))
}
