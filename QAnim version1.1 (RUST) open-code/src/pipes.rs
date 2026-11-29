//! pipes — светящиеся «змейки»-трубы с плавным градиентом и затухающим хвостом.
//! Подключается в main.rs через `mod pipes;` (уже есть).

use crate::{Rgb, Surface};
use std::collections::VecDeque;
use std::fs;
use std::path::Path;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const MAX_PIPES: usize = 64;

const TURN_PCT: u32 = 16; // шанс поворота за шаг (%)
const DX: [i32; 4] = [0, 1, 0, -1]; // 0 вверх, 1 вправо, 2 вниз, 3 влево
const DY: [i32; 4] = [-1, 0, 1, 0];

// ---------------------------------------------------------------- config

#[derive(Clone)]
pub struct PipesConfig {
    pub color: String, // neon | rainbow | red | cyan | ... | #rrggbb
    pub interval_ms: u64,
    pub speed: f64,
    pub count: usize,
    pub length: usize,
}

impl Default for PipesConfig {
    fn default() -> Self {
        Self {
            color: "neon".to_string(),
            interval_ms: 40,
            speed: 1.0,
            count: 7,
            length: 70,
        }
    }
}

// ---------------------------------------------------------------- rng

struct Rng(u64);

impl Rng {
    fn new() -> Self {
        let t = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x9E3779B97F4A7C15);
        Rng(t | 1)
    }
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545F4914F6CDD1D)
    }
    fn below(&mut self, n: u32) -> u32 {
        ((self.next() >> 33) as u32) % n.max(1)
    }
    fn unit(&mut self) -> f32 {
        ((self.next() >> 40) as f32) / ((1u64 << 24) as f32)
    }
}

// ---------------------------------------------------------------- colors

#[derive(Clone, Copy)]
enum ColorMode {
    Neon,
    Rainbow,
    Solid(Rgb),
}

fn rgb(r: u8, g: u8, b: u8) -> Rgb {
    Rgb { r, g, b }
}

fn parse_color(s: &str) -> ColorMode {
    let t = s.trim().to_ascii_lowercase();
    match t.as_str() {
        "" | "neon" => ColorMode::Neon,
        "rainbow" | "sunset" | "ocean" | "cyberpunk" => ColorMode::Rainbow,
        "red" | "blood" => ColorMode::Solid(rgb(255, 65, 85)),
        "green" | "matrix" | "toxic" => ColorMode::Solid(rgb(100, 255, 130)),
        "blue" => ColorMode::Solid(rgb(80, 140, 255)),
        "cyan" | "ice" => ColorMode::Solid(rgb(70, 225, 255)),
        "magenta" | "pink" | "neon" => ColorMode::Solid(rgb(255, 100, 220)),
        "purple" => ColorMode::Solid(rgb(180, 110, 255)),
        "yellow" | "gold" => ColorMode::Solid(rgb(255, 220, 75)),
        "orange" | "fire" => ColorMode::Solid(rgb(255, 155, 65)),
        "white" | "snow" => ColorMode::Solid(rgb(245, 245, 255)),
        "gray" => ColorMode::Solid(rgb(175, 185, 200)),
        "mint" => ColorMode::Solid(rgb(100, 255, 190)),
        _ => {
            let h = t.trim_start_matches('#');
            if h.len() == 6 {
                if let (Ok(r), Ok(g), Ok(b)) = (
                    u8::from_str_radix(&h[0..2], 16),
                    u8::from_str_radix(&h[2..4], 16),
                    u8::from_str_radix(&h[4..6], 16),
                ) {
                    return ColorMode::Solid(rgb(r, g, b));
                }
            }
            ColorMode::Neon
        }
    }
}

fn hsv(h: f32, s: f32, v: f32) -> (f32, f32, f32) {
    let h = (h.rem_euclid(360.0)) / 60.0;
    let i = h.floor() as i32;
    let f = h - i as f32;
    let p = v * (1.0 - s);
    let q = v * (1.0 - s * f);
    let t = v * (1.0 - s * (1.0 - f));
    match i {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    }
}

const NEON_STOPS: [(f32, f32, f32); 5] = [
    (255.0, 95.0, 175.0),  // pink
    (180.0, 110.0, 255.0), // violet
    (80.0, 160.0, 255.0),  // blue
    (70.0, 235.0, 235.0),  // cyan
    (130.0, 255.0, 190.0), // mint
];

fn base_color(mode: &ColorMode, phase: f32) -> Rgb {
    match mode {
        ColorMode::Solid(c) => *c,
        ColorMode::Rainbow => {
            let (r, g, b) = hsv(phase * 360.0, 0.65, 1.0);
            rgb((r * 255.0) as u8, (g * 255.0) as u8, (b * 255.0) as u8)
        }
        ColorMode::Neon => {
            // пинг-понг по палитре, чтобы цвет шёл туда и обратно без скачка
            let n = NEON_STOPS.len() as f32 - 1.0;
            let tri = 1.0 - (phase * 2.0 - 1.0).abs(); // 0..1..0
            let x = tri * n;
            let i = (x.floor() as usize).min(NEON_STOPS.len() - 2);
            let f = x - i as f32;
            let f = f * f * (3.0 - 2.0 * f);
            let a = NEON_STOPS[i];
            let b = NEON_STOPS[i + 1];
            rgb(
                (a.0 + (b.0 - a.0) * f) as u8,
                (a.1 + (b.1 - a.1) * f) as u8,
                (a.2 + (b.2 - a.2) * f) as u8,
            )
        }
    }
}

fn scale(c: Rgb, f: f32) -> Rgb {
    rgb(
        (c.r as f32 * f).clamp(0.0, 255.0) as u8,
        (c.g as f32 * f).clamp(0.0, 255.0) as u8,
        (c.b as f32 * f).clamp(0.0, 255.0) as u8,
    )
}

fn mix_white(c: Rgb, k: f32) -> Rgb {
    let m = |v: u8| (v as f32 + (255.0 - v as f32) * k).clamp(0.0, 255.0) as u8;
    rgb(m(c.r), m(c.g), m(c.b))
}

// ---------------------------------------------------------------- pipes

struct Seg {
    gx: i32,
    gy: i32,
    ch: char,
    color: Rgb,
}

struct Pipe {
    gx: i32,
    gy: i32,
    dir: usize,
    run: u32,
    phase: f32,
    phase_step: f32,
    acc: f64,
    speed_mul: f64,
    len_factor: f32,
    trail: VecDeque<Seg>,
}

// скруглённые трубы; old -> new направление
fn glyph(old: usize, new: usize) -> char {
    match (old, new) {
        (0, 0) | (2, 2) => '│',
        (1, 1) | (3, 3) => '─',
        (0, 1) | (3, 2) => '╭',
        (0, 3) | (1, 2) => '╮',
        (2, 1) | (3, 0) => '╰',
        (2, 3) | (1, 0) => '╯',
        _ => '│',
    }
}

fn connects_right(ch: char) -> bool {
    matches!(ch, '─' | '╭' | '╰')
}

fn advance(p: &mut Pipe, rng: &mut Rng, gw: i32, gh: i32, mode: &ColorMode, max_len: usize) {
    let old = p.dir;
    let mut want = old;
    if p.run >= 2 && rng.below(100) < TURN_PCT {
        want = if rng.below(2) == 0 { (old + 1) % 4 } else { (old + 3) % 4 };
    }
    let a = (old + 1) % 4;
    let b = (old + 3) % 4;
    let (first, second) = if rng.below(2) == 0 { (a, b) } else { (b, a) };

    // у стен труба сама поворачивает, без телепорта на другую сторону
    let mut new = old;
    for d in [want, old, first, second] {
        let nx = p.gx + DX[d];
        let ny = p.gy + DY[d];
        if nx >= 0 && nx < gw && ny >= 0 && ny < gh {
            new = d;
            break;
        }
    }

    if new == old {
        p.run += 1;
    } else {
        p.run = 0;
    }

    p.trail.push_back(Seg {
        gx: p.gx,
        gy: p.gy,
        ch: glyph(old, new),
        color: base_color(mode, p.phase),
    });
    while p.trail.len() > max_len {
        p.trail.pop_front();
    }

    p.gx = (p.gx + DX[new]).clamp(0, gw - 1);
    p.gy = (p.gy + DY[new]).clamp(0, gh - 1);
    p.dir = new;
    p.phase = (p.phase + p.phase_step).fract();
}

// ---------------------------------------------------------------- Pipes

pub struct Pipes {
    pub cfg: PipesConfig,
    mode: ColorMode,
    gw: i32,
    gh: i32,
    pipes: Vec<Pipe>,
    rng: Rng,
    last_poll: Instant,
    last_mtime: Option<SystemTime>,
}

impl Pipes {
    pub fn new(cfg: PipesConfig) -> Self {
        let mode = parse_color(&cfg.color);
        Self {
            cfg,
            mode,
            gw: 0,
            gh: 0,
            pipes: Vec::new(),
            rng: Rng::new(),
            last_poll: Instant::now(),
            last_mtime: None,
        }
    }

    fn spawn(&mut self) -> Pipe {
        let gw = self.gw.max(2) as u32;
        let gh = self.gh.max(2) as u32;
        Pipe {
            gx: self.rng.below(gw) as i32,
            gy: self.rng.below(gh) as i32,
            dir: self.rng.below(4) as usize,
            run: 0,
            phase: self.rng.unit(),
            phase_step: 0.004 + self.rng.unit() * 0.008,
            acc: 0.0,
            speed_mul: 0.75 + self.rng.unit() as f64 * 0.5,
            len_factor: 0.7 + self.rng.unit() * 0.6,
            trail: VecDeque::new(),
        }
    }

    pub fn resize(&mut self, cols: usize, rows: usize) {
        // по горизонтали клетка сетки = 2 символа, чтобы трубы выглядели ровными
        let gw = (cols / 2).max(2) as i32;
        let gh = rows.max(2) as i32;
        if gw != self.gw || gh != self.gh || self.pipes.is_empty() {
            self.gw = gw;
            self.gh = gh;
            let mut v = Vec::with_capacity(self.cfg.count);
            for _ in 0..self.cfg.count {
                v.push(self.spawn());
            }
            self.pipes = v;
        }
    }

    pub fn tick(&mut self) {
        while self.pipes.len() < self.cfg.count {
            let p = self.spawn();
            self.pipes.push(p);
        }
        self.pipes.truncate(self.cfg.count);

        let Pipes { cfg, mode, gw, gh, pipes, rng, .. } = self;
        for p in pipes.iter_mut() {
            let max_len = ((cfg.length as f32 * p.len_factor) as usize).max(2);
            p.acc += cfg.speed * p.speed_mul;
            while p.acc >= 1.0 {
                advance(p, rng, *gw, *gh, mode, max_len);
                p.acc -= 1.0;
            }
        }
    }

    pub fn draw(&self, s: &mut impl Surface) {
        let mut buf = [0u8; 4];
        for p in &self.pipes {
            let n = p.trail.len();
            let lf = (self.cfg.length as f32 * p.len_factor).max(2.0);
            for (i, seg) in p.trail.iter().enumerate() {
                let age = (n - 1 - i) as f32;
                let t = (age / lf).min(1.0);
                let f = 0.10 + 0.90 * (1.0 - t).powf(1.7);
                let mut c = scale(seg.color, f);
                // светящаяся голова
                if age < 1.0 {
                    c = mix_white(c, 0.60);
                } else if age < 2.0 {
                    c = mix_white(c, 0.30);
                } else if age < 3.0 {
                    c = mix_white(c, 0.12);
                }

                let x = (seg.gx * 2) as usize;
                let y = seg.gy as usize;
                s.put_str(x, y, seg.ch.encode_utf8(&mut buf), c);
                if connects_right(seg.ch) {
                    s.put_str(x + 1, y, "─", c);
                }
            }
        }
    }

    /// Необязательный live-конфиг (live_config.json). Ключи:
    /// "pipes_color", "pipes_speed", "pipes_count", "pipes_length", "pipes_fps"
    pub fn poll_live_config(&mut self, path: &Path) {
        if self.last_poll.elapsed() < Duration::from_millis(500) {
            return;
        }
        self.last_poll = Instant::now();

        let Ok(meta) = fs::metadata(path) else { return };
        let Ok(modified) = meta.modified() else { return };
        if self.last_mtime == Some(modified) {
            return;
        }
        self.last_mtime = Some(modified);
        let Ok(txt) = fs::read_to_string(path) else { return };

        if let Some(v) = json_value(&txt, "pipes_color") {
            self.mode = parse_color(&v);
            self.cfg.color = v;
        }
        if let Some(v) = json_value(&txt, "pipes_speed").and_then(|s| s.parse::<f64>().ok()) {
            self.cfg.speed = v.clamp(0.05, 8.0);
        }
        if let Some(v) = json_value(&txt, "pipes_count").and_then(|s| s.parse::<usize>().ok()) {
            self.cfg.count = v.clamp(1, MAX_PIPES);
        }
        if let Some(v) = json_value(&txt, "pipes_length").and_then(|s| s.parse::<usize>().ok()) {
            self.cfg.length = v.clamp(5, 250);
        }
        if let Some(v) = json_value(&txt, "pipes_fps").and_then(|s| s.parse::<u64>().ok()) {
            self.cfg.interval_ms = (1000 / v.max(1)).max(1);
        }
    }
}

fn json_value(txt: &str, key: &str) -> Option<String> {
    let pat = format!("\"{}\"", key);
    let start = txt.find(&pat)? + pat.len();
    let rest = txt[start..].trim_start().strip_prefix(':')?.trim_start();
    if let Some(r) = rest.strip_prefix('"') {
        let end = r.find('"')?;
        Some(r[..end].to_string())
    } else {
        let end = rest.find(|c| c == ',' || c == '}' || c == '\n').unwrap_or(rest.len());
        Some(rest[..end].trim().to_string())
    }
}