use rustfft::{num_complex::Complex32, FftPlanner};
use serde::{Deserialize, Serialize};
use std::f32::consts::PI;
use std::path::Path;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime};

pub const BLOCKS: [char; 9] = [' ', '▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
pub const GAIN_MIN: f32 = 0.1;
pub const GAIN_MAX: f32 = 10.0;

const FFT_SIZE: usize = 2048;
const RING_SIZE: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    pub fn lerp(self, other: Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        Self {
            r: (self.r as f32 + (other.r as f32 - self.r as f32) * t).round() as u8,
            g: (self.g as f32 + (other.g as f32 - self.g as f32) * t).round() as u8,
            b: (self.b as f32 + (other.b as f32 - self.b as f32) * t).round() as u8,
        }
    }
}

pub trait Surface {
    fn rows(&self) -> usize;
    fn cols(&self) -> usize;
    fn put_str(&mut self, x: usize, y: usize, text: &str, fg: Rgb);
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CavaConfig {
    pub color: String,
    pub gain: f32,
    pub bars: usize,
    pub interval_ms: u64,
    pub source: String,
    pub device: String,
    pub autosens: bool,
    pub smoothing: f32,
    pub mirror: bool,
}

impl Default for CavaConfig {
    fn default() -> Self {
        Self {
            color: "hypr".to_string(),
            gain: 1.0,
            bars: 48,
            interval_ms: 16,
            source: "demo".to_string(),
            device: String::new(),
            autosens: true,
            smoothing: 0.45,
            mirror: true,
        }
    }
}

#[derive(Debug, Deserialize)]
struct LiveConfigFile {
    cava: Option<CavaConfigPatch>,
}

#[derive(Debug, Deserialize)]
struct CavaConfigPatch {
    color: Option<String>,
    gain: Option<f32>,
    bars: Option<usize>,
    interval_ms: Option<u64>,
    source: Option<String>,
    device: Option<String>,
    autosens: Option<u8>,
    smoothing: Option<f32>,
    mirror: Option<bool>,
}

struct SharedAudio {
    ring: Vec<f32>,
    write_pos: usize,
    sample_rate: f32,
}

pub struct Cava {
    pub cfg: CavaConfig,
    shared: Arc<Mutex<SharedAudio>>,
    stop_flag: Arc<AtomicBool>,
    audio_thread: Option<JoinHandle<()>>,
    pub fallback: bool,

    planner: FftPlanner<f32>,
    hann: Vec<f32>,
    frame: Vec<f32>,
    fft_in: Vec<Complex32>,
    fft_out: Vec<Complex32>,
    fft_scratch: Vec<Complex32>,
    mags: Vec<f32>,

    bin_ranges: Vec<(usize, usize)>,
    eq_weights: Vec<f32>,

    smooth: Vec<f32>,
    target: Vec<f32>,
    peaks: Vec<f32>,
    hold: Vec<i8>,
    scratch: Vec<f32>,

    sens: f32,
    sens_slow: f32,
    energy_slow: f32,
    punch: f32,
    punch_t: f32,
    drop: f32,
    drop_t: f32,
    last_tick: Instant,

    gradient_stops: Vec<Rgb>,
    peak_color: Rgb,
    cur_color: String,
    last_live_read: Instant,
    last_live_mtime: Option<SystemTime>,
    rng_state: u64,
}

impl Cava {
    pub fn new(cfg: CavaConfig) -> Self {
        let mut cfg = cfg;
        cfg.bars = cfg.bars.clamp(4, 512);
        cfg.gain = cfg.gain.clamp(GAIN_MIN, GAIN_MAX);
        cfg.interval_ms = cfg.interval_ms.max(1);
        cfg.smoothing = cfg.smoothing.clamp(0.0, 0.9);

        let hann: Vec<f32> = (0..FFT_SIZE)
            .map(|i| {
                let x = 2.0 * PI * (i as f32) / ((FFT_SIZE - 1) as f32);
                0.5 * (1.0 - x.cos())
            })
            .collect();

        let mut planner = FftPlanner::new();
        let fft = planner.plan_fft_forward(FFT_SIZE);
        let scratch_len = fft.get_inplace_scratch_len();

        let shared = Arc::new(Mutex::new(SharedAudio {
            ring: vec![0.0; RING_SIZE],
            write_pos: 0,
            sample_rate: 48_000.0,
        }));
        let stop_flag = Arc::new(AtomicBool::new(false));

        let mut app = Self {
            cfg: cfg.clone(),
            shared,
            stop_flag,
            audio_thread: None,
            fallback: true,
            planner,
            hann,
            frame: vec![0.0; FFT_SIZE],
            fft_in: vec![Complex32::default(); FFT_SIZE],
            fft_out: vec![Complex32::default(); FFT_SIZE],
            fft_scratch: vec![Complex32::default(); scratch_len],
            mags: vec![0.0; FFT_SIZE / 2 + 1],
            bin_ranges: Vec::new(),
            eq_weights: Vec::new(),
            smooth: Vec::new(),
            target: Vec::new(),
            peaks: Vec::new(),
            hold: Vec::new(),
            scratch: Vec::new(),
            sens: 1.0,
            sens_slow: 0.4,
            energy_slow: 0.3,
            punch: 0.0,
            punch_t: 0.0,
            drop: 0.0,
            drop_t: 0.0,
            last_tick: Instant::now(),
            gradient_stops: Vec::new(),
            peak_color: Rgb::new(255, 255, 255),
            cur_color: String::new(),
            last_live_read: Instant::now() - Duration::from_secs(1),
            last_live_mtime: None,
            rng_state: 0x9E37_79B9_7F4A_7C15,
        };

        app.apply_palette(&cfg.color);
        app.realloc_bars(cfg.bars, false);
        app.restart_audio();
        app
    }

    /// Позволяет подавать готовые моно-сэмплы f32 извне (например из своего аудиопотока)
    pub fn push_samples(&self, samples: &[f32], sample_rate: f32) {
        if samples.is_empty() {
            return;
        }
        if let Ok(mut g) = self.shared.lock() {
            g.sample_rate = sample_rate.max(8_000.0);
            for &s in samples {
                let pos = g.write_pos;
                g.ring[pos] = s;
                g.write_pos = (pos + 1) % RING_SIZE;
            }
        }
    }

    fn active_bands(&self) -> usize {
        if self.cfg.mirror {
            (self.cfg.bars / 2).max(1)
        } else {
            self.cfg.bars.max(1)
        }
    }

    fn rebuild_freq_map(&mut self, sample_rate: f32) {
        let bands = self.active_bands();
        let nyquist = (sample_rate * 0.5).max(1000.0);
        let f_min = 24.0_f32;
        let f_max = nyquist.min(16_000.0);
        let hz_per_bin = sample_rate / (FFT_SIZE as f32);
        let max_bin = FFT_SIZE / 2;

        self.bin_ranges.clear();
        self.bin_ranges.reserve(bands);
        self.eq_weights.resize(bands, 1.0);

        for i in 0..bands {
            let t0 = (i as f32) / (bands as f32);
            let t1 = ((i + 1) as f32) / (bands as f32);
            let f0 = f_min * (f_max / f_min).powf(t0);
            let f1 = f_min * (f_max / f_min).powf(t1);

            let lo = ((f0 / hz_per_bin).floor() as usize).min(max_bin.saturating_sub(1));
            let hi = ((f1 / hz_per_bin).ceil() as usize).clamp(lo + 1, max_bin);
            self.bin_ranges.push((lo, hi));

            let bass_boost = 1.0 + 0.45 * (1.0 - t0).powi(2);
            let treble_tilt = 1.0 + 0.15 * t0;
            self.eq_weights[i] = bass_boost * treble_tilt;
        }
    }

    pub fn realloc_bars(&mut self, new_bars: usize, interpolate_old: bool) {
        let n = new_bars.clamp(4, 512);
        let old_smooth = if interpolate_old {
            Some(self.smooth.clone())
        } else {
            None
        };
        let old_peaks = if interpolate_old {
            Some(self.peaks.clone())
        } else {
            None
        };

        self.cfg.bars = n;
        self.smooth = vec![0.0; n];
        self.target = vec![0.0; n];
        self.peaks = vec![0.0; n];
        self.hold = vec![0; n];
        self.scratch = vec![0.0; n];

        let sr = self
            .shared
            .lock()
            .map(|g| g.sample_rate)
            .unwrap_or(48_000.0);
        self.rebuild_freq_map(sr);

        if let (Some(os), Some(op)) = (old_smooth, old_peaks) {
            if !os.is_empty() {
                for i in 0..n {
                    let pos = if n == 1 {
                        0.0
                    } else {
                        (i as f32) * ((os.len() - 1) as f32) / ((n - 1) as f32)
                    };
                    let idx = pos.floor() as usize;
                    let frac = pos - (idx as f32);
                    let next = (idx + 1).min(os.len() - 1);
                    self.smooth[i] = os[idx] * (1.0 - frac) + os[next] * frac;
                    self.peaks[i] = op[idx] * (1.0 - frac) + op[next] * frac;
                }
            }
        }
    }

    pub fn apply_palette(&mut self, name: &str) {
        self.cur_color = name.to_string();
        self.cfg.color = name.to_string();

        self.gradient_stops = match name.trim().to_ascii_lowercase().as_str() {
            "hypr" | "catppuccin" => vec![
                Rgb::new(137, 180, 250), Rgb::new(180, 190, 254), Rgb::new(245, 194, 231),
            ],
            "nord" | "ice" => vec![
                Rgb::new(94, 129, 172), Rgb::new(136, 192, 208), Rgb::new(220, 245, 255),
            ],
            "emerald" | "matrix" => vec![
                Rgb::new(16, 185, 129), Rgb::new(52, 211, 153), Rgb::new(167, 243, 208),
            ],
            "fire" => vec![
                Rgb::new(150, 20, 15), Rgb::new(240, 65, 35), Rgb::new(255, 180, 65),
            ],
            "orange" => vec![Rgb::new(160, 55, 10), Rgb::new(255, 140, 35), Rgb::new(255, 220, 130)],
            "yellow" => vec![Rgb::new(150, 110, 10), Rgb::new(245, 210, 50), Rgb::new(255, 250, 170)],
            "blue" => vec![Rgb::new(20, 45, 130), Rgb::new(60, 130, 255), Rgb::new(180, 220, 255)],
            "cyan" => vec![Rgb::new(10, 100, 130), Rgb::new(40, 210, 235), Rgb::new(180, 250, 255)],
            "red" => vec![Rgb::new(130, 15, 35), Rgb::new(235, 50, 75), Rgb::new(255, 180, 195)],
            "purple" => vec![Rgb::new(70, 20, 150), Rgb::new(150, 70, 230), Rgb::new(230, 180, 255)],
            "lavender" => vec![Rgb::new(95, 65, 155), Rgb::new(170, 140, 230), Rgb::new(235, 220, 255)],
            _ => vec![Rgb::new(239, 68, 68), Rgb::new(249, 115, 22), Rgb::new(250, 204, 21)],
        };
        self.peak_color = *self
            .gradient_stops
            .last()
            .unwrap_or(&Rgb::new(255, 255, 255));
    }

    fn sample_gradient(&self, height_ratio: f32) -> Rgb {
        if self.gradient_stops.is_empty() {
            return Rgb::new(200, 200, 200);
        }
        if self.gradient_stops.len() == 1 {
            return self.gradient_stops[0];
        }
        let t = height_ratio.clamp(0.0, 1.0) * ((self.gradient_stops.len() - 1) as f32);
        let i = (t.floor() as usize).min(self.gradient_stops.len() - 2);
        let frac = t - (i as f32);
        self.gradient_stops[i].lerp(self.gradient_stops[i + 1], frac)
    }

    pub fn restart_audio(&mut self) {
        self.close_audio();
        self.stop_flag.store(false, Ordering::SeqCst);

        // Встроенный генератор синтетического сигнала для проверки спектра и FFT без внешних аудио-крейтов
        let shared = Arc::clone(&self.shared);
        let stop = Arc::clone(&self.stop_flag);
        self.fallback = true;

        let handle = thread::spawn(move || {
            let sr = 48_000.0_f32;
            let mut phase = 0.0_f32;
            let mut t_sec = 0.0_f32;
            let dt = 0.016_f32;
            let step_samples = (sr * dt) as usize;
            let mut block = vec![0.0_f32; step_samples.max(256)];

            while !stop.load(Ordering::Relaxed) {
                t_sec += dt;
                let beat = (0.5 + 0.5 * (t_sec * 4.2).sin()).powi(4);
                let f_bass = 65.0 + 25.0 * (t_sec * 1.1).sin();
                let f_mid = 320.0 + 180.0 * (t_sec * 2.3).cos();
                let f_hi = 2400.0 + 900.0 * (t_sec * 3.7).sin();

                for s in &mut block {
                    phase += 1.0 / sr;
                    let bass = (2.0 * PI * f_bass * phase).sin() * (0.25 + 0.65 * beat);
                    let mid = (2.0 * PI * f_mid * phase).sin() * 0.25;
                    let hi = (2.0 * PI * f_hi * phase).sin() * (0.12 + 0.18 * (t_sec * 5.0).sin().abs());
                    *s = bass + mid + hi;
                }

                if let Ok(mut g) = shared.lock() {
                    g.sample_rate = sr;
                    for &v in &block {
                        let pos = g.write_pos;
                        g.ring[pos] = v;
                        g.write_pos = (pos + 1) % RING_SIZE;
                    }
                }
                thread::sleep(Duration::from_millis(16));
            }
        });

        self.audio_thread = Some(handle);
    }

    pub fn close_audio(&mut self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        if let Some(h) = self.audio_thread.take() {
            let _ = h.join();
        }
    }

    pub fn poll_live_config(&mut self, path: &Path) {
        let now = Instant::now();
        if now.duration_since(self.last_live_read) < Duration::from_millis(200) {
            return;
        }
        self.last_live_read = now;

        let Ok(meta) = std::fs::metadata(path) else {
            return;
        };
        let Ok(mtime) = meta.modified() else {
            return;
        };
        if self.last_live_mtime == Some(mtime) {
            return;
        }
        self.last_live_mtime = Some(mtime);

        let Ok(raw) = std::fs::read_to_string(path) else {
            return;
        };
        let Ok(parsed) = serde_json::from_str::<LiveConfigFile>(&raw) else {
            return;
        };
        let Some(c) = parsed.cava else {
            return;
        };

        if let Some(color) = c.color {
            if color != self.cur_color {
                self.apply_palette(&color);
            }
        }
        if let Some(gain) = c.gain {
            self.cfg.gain = gain.clamp(GAIN_MIN, GAIN_MAX);
        }
        if let Some(interval_ms) = c.interval_ms {
            self.cfg.interval_ms = interval_ms.max(1);
        }
        if let Some(autosens) = c.autosens {
            self.cfg.autosens = autosens != 0;
        }
        if let Some(smoothing) = c.smoothing {
            self.cfg.smoothing = smoothing.clamp(0.0, 0.9);
        }
        if let Some(mirror) = c.mirror {
            if mirror != self.cfg.mirror {
                self.cfg.mirror = mirror;
                self.realloc_bars(self.cfg.bars, true);
            }
        }
        if let Some(bars) = c.bars {
            let clamped = bars.clamp(4, 512);
            if clamped != self.cfg.bars {
                self.realloc_bars(clamped, true);
            }
        }

        let mut need_reopen = false;
        if let Some(src) = c.source {
            if src != self.cfg.source {
                self.cfg.source = src;
                need_reopen = true;
            }
        }
        if let Some(dev) = c.device {
            if dev != self.cfg.device {
                self.cfg.device = dev;
                need_reopen = true;
            }
        }
        if need_reopen {
            self.restart_audio();
        }
    }

    fn read_latest_frame(&mut self) -> (bool, f32) {
        let Ok(guard) = self.shared.lock() else {
            return (false, 48_000.0);
        };
        let sr = guard.sample_rate;
        let mut sum_sq = 0.0_f32;
        let start = (guard.write_pos + RING_SIZE - FFT_SIZE) % RING_SIZE;

        for i in 0..FFT_SIZE {
            let s = guard.ring[(start + i) % RING_SIZE];
            self.frame[i] = s;
            sum_sq += s * s;
        }
        let rms = (sum_sq / (FFT_SIZE as f32)).sqrt();
        (rms > 1e-6, sr)
    }

    fn compute_spectrum(&mut self, dt: f32, sample_rate: f32) {
        self.rebuild_freq_map(sample_rate);

        let mean: f32 = self.frame.iter().copied().sum::<f32>() / (FFT_SIZE as f32);
        let fft = self.planner.plan_fft_forward(FFT_SIZE);

        for i in 0..FFT_SIZE {
            let centered = (self.frame[i] - mean) * self.hann[i];
            self.fft_in[i] = Complex32::new(centered, 0.0);
        }
        fft.process_with_scratch(&mut self.fft_in, &mut self.fft_scratch);
        self.fft_out.copy_from_slice(&self.fft_in);

        for i in 0..=FFT_SIZE / 2 {
            self.mags[i] = self.fft_out[i].norm() / (FFT_SIZE as f32);
        }

        let bands = self.active_bands();
        self.scratch.resize(bands, 0.0);

        let noise_floor = 1e-4_f32;
        for (i, &(lo, hi)) in self.bin_ranges.iter().enumerate() {
            let slice = &self.mags[lo..hi.min(self.mags.len())];
            let avg_mag = if slice.is_empty() {
                noise_floor
            } else {
                (slice.iter().copied().sum::<f32>() / (slice.len() as f32)).max(noise_floor)
            };
            let db = 20.0 * (avg_mag + 1e-10).log10();
            let norm = ((db + 62.0) / 62.0).max(0.0);
            self.scratch[i] = norm * self.cfg.gain * self.eq_weights[i];
        }

        let s = self.cfg.smoothing;
        if s > 0.0 && bands > 1 {
            let mut prev = self.scratch[0];
            for i in 0..bands {
                let cur = self.scratch[i];
                let left = if i > 0 { self.scratch[i - 1] } else { cur };
                let right = if i + 1 < bands {
                    self.scratch[i + 1]
                } else {
                    cur
                };
                let neighbor_avg = 0.5 * (left + right);
                let blended = cur * (1.0 - s * 0.5) + neighbor_avg * (s * 0.5);
                self.scratch[i] = blended * (1.0 - s * 0.25) + prev * (s * 0.25);
                prev = self.scratch[i];
            }
        }

        let avg_band = self.scratch.iter().copied().sum::<f32>() / (bands as f32);
        if self.cfg.autosens {
            let fps = 1.0 / dt.max(0.001);
            let alpha = (0.25 / fps.max(1.0)).clamp(0.001, 0.2);
            self.sens_slow = self.sens_slow * (1.0 - alpha) + avg_band * alpha;
            let target_sens = (0.52 / self.sens_slow.max(1e-5)).clamp(0.25, 4.0);
            self.sens = self.sens * 0.94 + target_sens * 0.06;
            for v in &mut self.scratch {
                *v *= self.sens;
            }
        }

        let energy = self.scratch.iter().copied().sum::<f32>() / (bands as f32);
        self.energy_slow = self.energy_slow * 0.97 + energy * 0.03;
        let ratio = energy / self.energy_slow.max(1e-5);

        if self.punch_t <= 0.0 && self.drop_t <= 0.0 {
            if ratio > 1.65 {
                self.punch = ((ratio - 1.65) * 1.15).min(1.0);
                self.punch_t = 0.55;
            } else if ratio < 0.35 {
                self.drop = ((0.35 - ratio) * 2.2).min(1.0);
                self.drop_t = 0.45;
            }
        }
        if self.punch_t > 0.0 {
            self.punch_t -= dt;
            if self.punch_t <= 0.0 {
                self.punch = 0.0;
            }
        }
        if self.drop_t > 0.0 {
            self.drop_t -= dt;
            if self.drop_t <= 0.0 {
                self.drop = 0.0;
            }
        }

        let mult = (1.0 + self.punch * 0.75 - self.drop * 0.85).max(0.05);
        for v in &mut self.scratch {
            *v = (*v * mult).clamp(0.0, 2.2);
        }

        self.write_bands_to_target(bands);
    }

    fn write_bands_to_target(&mut self, bands: usize) {
        let total = self.cfg.bars;
        if !self.cfg.mirror {
            for i in 0..total.min(bands) {
                self.target[i] = self.scratch[i];
            }
            return;
        }

        let half = total / 2;
        for i in 0..half.min(bands) {
            let v = self.scratch[i];
            self.target[half - 1 - i] = v;
            let right_idx = if total % 2 == 0 {
                half + i
            } else {
                half + 1 + i
            };
            if right_idx < total {
                self.target[right_idx] = v;
            }
        }
        if total % 2 == 1 && half < total {
            self.target[half] = self.scratch[bands - 1];
        }
    }

    fn next_rand_f32(&mut self) -> f32 {
        self.rng_state ^= self.rng_state << 13;
        self.rng_state ^= self.rng_state >> 7;
        self.rng_state ^= self.rng_state << 17;
        ((self.rng_state >> 40) as f32) / ((1u64 << 24) as f32)
    }

    fn compute_demo(&mut self) {
        let bands = self.active_bands();
        self.scratch.resize(bands, 0.0);
        for i in 0..bands {
            let r = self.next_rand_f32();
            self.scratch[i] = 0.05 + r * 0.28;
        }
        if self.next_rand_f32() < 0.16 && bands > 1 {
            let sp = (self.next_rand_f32() * (bands as f32)) as usize % bands;
            self.scratch[sp] = 0.7 + self.next_rand_f32() * 0.3;
            if sp > 0 {
                let left_val = 0.45 + self.next_rand_f32() * 0.3;
                self.scratch[sp - 1] = self.scratch[sp - 1].max(left_val);
            }
            if sp + 1 < bands {
                let right_val = 0.45 + self.next_rand_f32() * 0.3;
                self.scratch[sp + 1] = self.scratch[sp + 1].max(right_val);
            }
        }
        self.write_bands_to_target(bands);
    }

    pub fn tick(&mut self) {
        let now = Instant::now();
        let dt = now
            .duration_since(self.last_tick)
            .as_secs_f32()
            .clamp(0.001, 0.1);
        self.last_tick = now;

        let (has_signal, sr) = self.read_latest_frame();
        if has_signal {
            self.compute_spectrum(dt, sr);
        } else {
            self.compute_demo();
        }

        let frame_scale = (dt * 60.0).clamp(0.25, 2.5);
        let attack = (1.0 - 0.42_f32.powf(frame_scale)).clamp(0.1, 0.95);
        let release = (1.0 - 0.90_f32.powf(frame_scale)).clamp(0.02, 0.6);

        for i in 0..self.cfg.bars {
            let t = self.target[i];
            let s = self.smooth[i];
            let speed = if t > s { attack } else { release };
            let next_s = (s + (t - s) * speed).max(0.0);
            self.smooth[i] = next_s;

            if next_s > self.peaks[i] {
                self.peaks[i] = next_s;
                self.hold[i] = 4;
            } else if self.hold[i] > 0 {
                self.hold[i] -= 1;
            } else {
                self.peaks[i] = (next_s).max(self.peaks[i] * 0.92_f32.powf(frame_scale));
            }
        }
    }

    pub fn draw(&self, surface: &mut dyn Surface) {
        let rows = surface.rows();
        let cols = surface.cols();
        let total = self.cfg.bars;
        if total == 0 || cols == 0 || rows == 0 {
            return;
        }

        let n = total.min(cols);
        let gap = if cols >= n * 3 { 1 } else { 0 };
        let usable = cols.saturating_sub(gap * n.saturating_sub(1)).max(n);
        let base = (usable / n).max(1);
        let mut rem = usable.saturating_sub(base * n);

        let mut widths = vec![base; n];
        let center = n.saturating_sub(1) / 2;
        let mut step = 0usize;
        while rem > 0 && step <= n {
            let candidates: [Option<usize>; 2] = if step == 0 {
                [Some(center), None]
            } else {
                [center.checked_add(step), center.checked_sub(step)]
            };
            for cand in candidates.into_iter().flatten() {
                if cand < n && rem > 0 {
                    widths[cand] += 1;
                    rem -= 1;
                }
            }
            step += 1;
        }

        let max_units = (rows * 8) as f32;
        let mut x = 0usize;

        for i in 0..n {
            let (val, pk) = if n < total {
                let lo = i * total / n;
                let hi = ((i + 1) * total / n).max(lo + 1).min(total);
                let v = self.smooth[lo..hi].iter().copied().fold(0.0_f32, f32::max);
                let p = self.peaks[lo..hi].iter().copied().fold(0.0_f32, f32::max);
                (v, p)
            } else {
                (self.smooth[i], self.peaks[i])
            };

            let bw = widths[i];
            let u = ((val * max_units).round() as usize).min(rows * 8);
            let full = u / 8;
            let part = u % 8;
            let total_rows = full + usize::from(part > 0);

            for r in 0..total_rows {
                let y = rows - 1 - r;
                let ratio = (r as f32) / (rows.max(1) as f32);
                let col = self.sample_gradient(ratio);
                let ch = if r < full { BLOCKS[8] } else { BLOCKS[part] };
                let line: String = std::iter::repeat(ch).take(bw).collect();
                surface.put_str(x, y, &line, col);
            }

            let pk_row = ((pk * max_units) as usize) / 8;
            if pk_row > full && pk_row < rows {
                let y = rows - 1 - pk_row;
                let line: String = std::iter::repeat('▂').take(bw).collect();
                surface.put_str(x, y, &line, self.peak_color);
            }

            x += bw + gap;
        }
    }
}

impl Drop for Cava {
    fn drop(&mut self) {
        self.close_audio();
    }
}