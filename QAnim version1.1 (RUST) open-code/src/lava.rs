// QAnim - Lava (Metaballs, Hyprland-style)
// Copyright (c) 2026 [ZigRain-hub]

use crate::{Rgb, Surface};
use std::fs;
use std::path::Path;
use std::time::{Instant, SystemTime};

pub const LAVA_H: f64 = 32.0;
pub const MAX_BLOBS: usize = 40;
pub const MAX_CONFIG_BLOBS: usize = 30;
pub const FIELD_THRESHOLD: f64 = 0.75;
pub const LIVE_POLL_INTERVAL_SECS: f64 = 0.2;

#[derive(Debug, Clone)]
pub struct LavaConfig {
    pub color: String,
    pub interval_ms: u64,
    pub speed: f64,
    pub blobs: usize,
    pub heat: f64,
}

impl Default for LavaConfig {
    fn default() -> Self {
        Self {
            color: "fire".to_string(),
            interval_ms: 17, // ~60 FPS по умолчанию, как в lava.py
            speed: 1.0,
            blobs: 6,
            heat: 1.0,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Blob {
    pub x: f64,
    pub y: f64,
    pub vx: f64,
    pub vy: f64,
    pub r: f64,
    pub phase: f64,
    pub freq: f64,
    pub heat: f64,
    pub personality: f64,
    pub wander_phase: f64,
    pub wander_freq: f64,
    pub age: f64,
    pub cool: f64,
    pub gen: u8,
}

impl Blob {
    pub fn new(w: f64, h: f64, rng: &mut Rng) -> Self {
        let min_x = 6.0_f64.min((w - 6.0).max(2.0));
        let max_x = (w - 6.0).max(min_x + 1.0);
        Self {
            x: rng.gen_range_f64(min_x, max_x),
            y: rng.gen_range_f64(h * 0.2, h * 0.8),
            vx: rng.gen_range_f64(-0.02, 0.02),
            vy: 0.0,
            r: rng.gen_range_f64(4.0, 6.5),
            phase: rng.gen_range_f64(0.0, std::f64::consts::TAU),
            freq: rng.gen_range_f64(0.06, 0.14),
            heat: rng.gen_range_f64(0.3, 0.7),
            personality: rng.gen_range_f64(0.7, 1.3),
            wander_phase: rng.gen_range_f64(0.0, std::f64::consts::TAU),
            wander_freq: rng.gen_range_f64(0.03, 0.09),
            age: 0.0,
            cool: rng.gen_range_f64(3.0, 8.0),
            gen: 0,
        }
    }
}

#[derive(Debug, Clone)]
struct Rng {
    state: u64,
}

impl Rng {
    fn new(seed: u64) -> Self {
        Self {
            state: if seed == 0 { 0x9E37_79B9_7F4A_7C15 } else { seed },
        }
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.state;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.state = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn gen_range_f64(&mut self, min_val: f64, max_val: f64) -> f64 {
        let unit = (self.next_u64() >> 11) as f64 / ((1u64 << 53) as f64);
        min_val + (max_val - min_val) * unit
    }
}

fn lerp_rgb(a: Rgb, b: Rgb, t: f64) -> Rgb {
    let t = t.clamp(0.0, 1.0);
    let mix = |x: u8, y: u8| -> u8 {
        let xf = f64::from(x);
        let yf = f64::from(y);
        (xf + (yf - xf) * t).round().clamp(0.0, 255.0) as u8
    };
    Rgb {
        r: mix(a.r, b.r),
        g: mix(a.g, b.g),
        b: mix(a.b, b.b),
    }
}

pub fn get_palette(name: &str) -> Vec<Rgb> {
    match name.trim().to_ascii_lowercase().as_str() {
        "matrix" | "green" => vec![
            Rgb { r: 8, g: 36, b: 12 },
            Rgb { r: 20, g: 110, b: 34 },
            Rgb { r: 42, g: 205, b: 68 },
            Rgb { r: 120, g: 255, b: 140 },
        ],
        "mint" => vec![
            Rgb { r: 8, g: 45, b: 35 },
            Rgb { r: 30, g: 130, b: 95 },
            Rgb { r: 75, g: 220, b: 165 },
            Rgb { r: 170, g: 255, b: 220 },
        ],
        "cyan" | "cyber" => vec![
            Rgb { r: 6, g: 34, b: 46 },
            Rgb { r: 14, g: 95, b: 122 },
            Rgb { r: 28, g: 175, b: 210 },
            Rgb { r: 90, g: 235, b: 255 },
        ],
        "ice" => vec![
            Rgb { r: 12, g: 30, b: 60 },
            Rgb { r: 40, g: 100, b: 180 },
            Rgb { r: 110, g: 190, b: 255 },
            Rgb { r: 220, g: 245, b: 255 },
        ],
        "blue" => vec![
            Rgb { r: 8, g: 20, b: 55 },
            Rgb { r: 30, g: 65, b: 150 },
            Rgb { r: 70, g: 130, b: 235 },
            Rgb { r: 170, g: 215, b: 255 },
        ],
        "purple" | "hypr" | "violet" => vec![
            Rgb { r: 28, g: 14, b: 58 },
            Rgb { r: 92, g: 44, b: 175 },
            Rgb { r: 155, g: 88, b: 250 },
            Rgb { r: 208, g: 162, b: 255 },
        ],
        "pink" | "rose" | "sakura" => vec![
            Rgb { r: 50, g: 12, b: 35 },
            Rgb { r: 145, g: 40, b: 95 },
            Rgb { r: 230, g: 95, b: 165 },
            Rgb { r: 255, g: 190, b: 225 },
        ],
        "red" => vec![
            Rgb { r: 50, g: 8, b: 8 },
            Rgb { r: 145, g: 25, b: 30 },
            Rgb { r: 235, g: 65, b: 65 },
            Rgb { r: 255, g: 170, b: 170 },
        ],
        "orange" => vec![
            Rgb { r: 55, g: 20, b: 4 },
            Rgb { r: 155, g: 65, b: 12 },
            Rgb { r: 245, g: 135, b: 35 },
            Rgb { r: 255, g: 210, b: 125 },
        ],
        "gold" | "amber" => vec![
            Rgb { r: 42, g: 20, b: 4 },
            Rgb { r: 128, g: 64, b: 10 },
            Rgb { r: 220, g: 124, b: 18 },
            Rgb { r: 255, g: 196, b: 80 },
        ],
        "yellow" => vec![
            Rgb { r: 50, g: 40, b: 5 },
            Rgb { r: 150, g: 120, b: 15 },
            Rgb { r: 235, g: 205, b: 45 },
            Rgb { r: 255, g: 250, b: 160 },
        ],
        "white" | "snow" => vec![
            Rgb { r: 50, g: 50, b: 60 },
            Rgb { r: 125, g: 130, b: 145 },
            Rgb { r: 220, g: 225, b: 235 },
            Rgb { r: 255, g: 255, b: 255 },
        ],
        "gray" => vec![
            Rgb { r: 25, g: 25, b: 30 },
            Rgb { r: 80, g: 85, b: 95 },
            Rgb { r: 150, g: 155, b: 165 },
            Rgb { r: 225, g: 230, b: 235 },
        ],
        "fire" => vec![
            Rgb { r: 48, g: 8, b: 4 },
            Rgb { r: 155, g: 28, b: 8 },
            Rgb { r: 240, g: 92, b: 16 },
            Rgb { r: 255, g: 210, b: 72 },
        ],
        "sunset" => vec![
            Rgb { r: 55, g: 10, b: 45 },
            Rgb { r: 155, g: 35, b: 90 },
            Rgb { r: 245, g: 100, b: 90 },
            Rgb { r: 255, g: 205, b: 120 },
        ],
        "ocean" => vec![
            Rgb { r: 5, g: 25, b: 55 },
            Rgb { r: 10, g: 80, b: 135 },
            Rgb { r: 25, g: 160, b: 190 },
            Rgb { r: 130, g: 240, b: 230 },
        ],
        "toxic" => vec![
            Rgb { r: 20, g: 40, b: 4 },
            Rgb { r: 65, g: 130, b: 10 },
            Rgb { r: 150, g: 230, b: 25 },
            Rgb { r: 220, g: 255, b: 100 },
        ],
        "blood" => vec![
            Rgb { r: 35, g: 4, b: 8 },
            Rgb { r: 110, g: 8, b: 18 },
            Rgb { r: 200, g: 25, b: 40 },
            Rgb { r: 255, g: 100, b: 115 },
        ],
        "cyberpunk" => vec![
            Rgb { r: 25, g: 5, b: 50 },
            Rgb { r: 100, g: 20, b: 130 },
            Rgb { r: 220, g: 40, b: 190 },
            Rgb { r: 80, g: 240, b: 255 },
        ],
        "neon" => vec![
            Rgb { r: 40, g: 5, b: 40 },
            Rgb { r: 130, g: 30, b: 160 },
            Rgb { r: 240, g: 70, b: 220 },
            Rgb { r: 100, g: 240, b: 255 },
        ],
        "rainbow" => vec![
            Rgb { r: 80, g: 20, b: 120 },
            Rgb { r: 20, g: 90, b: 220 },
            Rgb { r: 20, g: 220, b: 150 },
            Rgb { r: 250, g: 220, b: 50 },
        ],
        _ => vec![
            Rgb { r: 48, g: 8, b: 4 },
            Rgb { r: 155, g: 28, b: 8 },
            Rgb { r: 240, g: 92, b: 16 },
            Rgb { r: 255, g: 210, b: 72 },
        ],
    }
}

pub struct Lava {
    pub cfg: LavaConfig,
    cur_color: String,
    pub palette: Vec<Rgb>,
    pub solid: Rgb,
    pub w: f64,
    pub h: f64,
    pub t: f64,
    pub blobs: Vec<Blob>,
    pub max_blobs: usize,

    cols: usize,
    rows: usize,
    x_coords: Vec<f64>,
    y_coords: Vec<f64>,
    field: Vec<f64>,

    rng: Rng,
    last_live_read: Instant,
    last_live_mtime: Option<SystemTime>,
}

impl Lava {
    pub fn new(cfg: LavaConfig) -> Self {
        let seed = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x9E37_79B9_7F4A_7C15);

        let initial_color = cfg.color.clone();
        let initial_blobs = cfg.blobs;
        let mut rng = Rng::new(seed);
        let h = LAVA_H;
        let w = 32.0;

        let mut app = Self {
            cfg,
            cur_color: String::new(),
            palette: Vec::new(),
            solid: Rgb { r: 240, g: 92, b: 16 },
            w,
            h,
            t: 0.0,
            blobs: Vec::new(),
            max_blobs: MAX_BLOBS,
            cols: 0,
            rows: 0,
            x_coords: Vec::new(),
            y_coords: Vec::new(),
            field: Vec::new(),
            rng: Rng::new(seed ^ 0x517C_C1B7_2722_0A95),
            last_live_read: Instant::now() - std::time::Duration::from_secs(10),
            last_live_mtime: None,
        };
        app.rng = rng.clone();
        app.set_color(&initial_color);
        let want = initial_blobs.clamp(1, MAX_CONFIG_BLOBS);
        for _ in 0..want {
            app.blobs.push(Blob::new(app.w, app.h, &mut rng));
        }
        app.rng = rng;
        app.resize(80, 24);
        app
    }

    pub fn set_color(&mut self, name: &str) {
        self.cfg.color = name.to_string();
        self.cur_color = name.to_string();
        self.palette = get_palette(name);
        let idx = ((self.palette.len() as f64) * 0.7) as usize;
        self.solid = self.palette[idx.min(self.palette.len() - 1)];
    }

    pub fn resize(&mut self, cols: usize, rows: usize) {
        let cols = cols.max(1);
        let rows = rows.max(1);
        let pw = cols;
        let ph = rows * 2;
        self.w = self.h * (pw as f64) / (ph as f64);

        if (cols, rows) != (self.cols, self.rows) {
            self.cols = cols;
            self.rows = rows;
            self.field = vec![0.0; pw * ph];
        }

        self.x_coords = (0..pw)
            .map(|i| ((i as f64 + 0.5) / (pw as f64)) * self.w)
            .collect();
        self.y_coords = (0..ph)
            .map(|j| ((j as f64 + 0.5) / (ph as f64)) * self.h)
            .collect();

        let want = self.cfg.blobs.clamp(1, MAX_CONFIG_BLOBS);
        self.blobs.truncate(want);
        while self.blobs.len() < want {
            let b = Blob::new(self.w, self.h, &mut self.rng);
            self.blobs.push(b);
        }
        let max_x = (self.w - 1.0).max(1.0);
        for b in &mut self.blobs {
            if b.x > max_x {
                b.x = max_x;
            }
        }
    }

    fn apply_blobs_count(&mut self, n: usize) {
        let target = n.clamp(1, MAX_CONFIG_BLOBS);
        self.cfg.blobs = target;
        if target == self.blobs.len() {
            return;
        }
        if target < self.blobs.len() {
            self.blobs.truncate(target);
        } else {
            while self.blobs.len() < target {
                let b = Blob::new(self.w, self.h, &mut self.rng);
                self.blobs.push(b);
            }
        }
    }

    pub fn poll_live_config(&mut self, path: &Path) {
        let now = Instant::now();
        if now.duration_since(self.last_live_read).as_secs_f64() < LIVE_POLL_INTERVAL_SECS {
            return;
        }
        self.last_live_read = now;

        let Ok(meta) = fs::metadata(path) else { return };
        let Ok(mtime) = meta.modified() else { return };
        if Some(mtime) == self.last_live_mtime {
            return;
        }
        self.last_live_mtime = Some(mtime);

        let Ok(raw) = fs::read_to_string(path) else { return };
        let Some(sec_start) = raw.find("\"lava\"") else { return };
        let after_key = &raw[sec_start + 6..];
        let Some(brace_open) = after_key.find('{') else { return };
        let Some(brace_close) = after_key[brace_open..].find('}') else { return };
        let block = &after_key[brace_open + 1..brace_open + brace_close];

        for pair in block.split(',') {
            let Some((k, v)) = pair.split_once(':') else { continue };
            let key = k.trim().trim_matches('"');
            let val = v.trim().trim_matches('"');
            match key {
                "color" if !val.is_empty() && val != self.cur_color => {
                    self.set_color(val);
                }
                "blobs" => {
                    if let Ok(n) = val.parse::<usize>() {
                        self.apply_blobs_count(n);
                    }
                }
                "speed" => {
                    if let Ok(spd) = val.parse::<f64>() {
                        self.cfg.speed = spd;
                    }
                }
                "heat" => {
                    if let Ok(h) = val.parse::<f64>() {
                        self.cfg.heat = h;
                    }
                }
                "interval_ms" => {
                    if let Ok(ms) = val.parse::<u64>() {
                        self.cfg.interval_ms = ms.max(1);
                    }
                }
                _ => {}
            }
        }
    }

    pub fn tick(&mut self) {
        let ms = self.cfg.interval_ms.max(1) as f64;
        let dt = ms / 1000.0;
        let k = dt / 0.0166;
        let speed = self.cfg.speed;
        let heat_mult = self.cfg.heat;

        self.t += 0.03 * k * speed;
        let h = self.h;
        let w = self.w;
        let t = self.t;

        // Тепловая конвекция и плавное блуждание в стиле Hyprland
        for b in &mut self.blobs {
            if b.y < h * 0.5 {
                b.heat -= 0.006 * k * heat_mult;
            } else {
                b.heat += 0.006 * k * heat_mult;
            }
            b.heat = b.heat.clamp(0.0, 1.0);
            b.vy += -(b.heat - 0.5) * 0.09 * b.personality * k;

            let mut wx = (t * b.wander_freq * 6.0 + b.wander_phase).sin() * 0.010;
            let mut wy = (t * b.wander_freq * 7.0 + b.wander_phase).cos() * 0.010;
            wx += self.rng.gen_range_f64(-0.006, 0.006);
            wy += self.rng.gen_range_f64(-0.006, 0.006);

            b.vx += (wx + self.rng.gen_range_f64(-0.006, 0.006)) * k * speed;
            b.vy += (wy + self.rng.gen_range_f64(-0.006, 0.006)) * k * speed;
            b.vy *= 0.965;
            b.vx *= 0.97;
        }

        // Интеграция координат и отражение от границ
        for b in &mut self.blobs {
            b.x += b.vx * k * speed;
            b.y += b.vy * k * speed;
            let r = b.r + 1.2 * (t * b.freq + b.phase).sin();
            if b.x < r {
                b.x = r;
                b.vx = b.vx.abs() * 0.4;
            } else if b.x > w - r {
                b.x = w - r;
                b.vx = -b.vx.abs() * 0.4;
            }
            if b.y < r {
                b.y = r;
                b.vy = b.vy.abs() * 0.3;
            } else if b.y > h - r {
                b.y = h - r;
                b.vy = -b.vy.abs() * 0.3;
            }
        }

        // Деление капель при достижении порога охлаждения/возраста
        let mut new_blobs = Vec::new();
        let cur_len = self.blobs.len();
        for b in &mut self.blobs {
            b.age += dt * speed;
            if b.age >= b.cool
                && b.r > 3.0
                && cur_len + new_blobs.len() < self.max_blobs
                && b.gen < 3
            {
                let ang = self.rng.gen_range_f64(0.0, std::f64::consts::TAU);
                let off = b.r * 0.6;
                let mut child = Blob::new(w, h, &mut self.rng);
                child.x = (b.x + ang.cos() * off).clamp(2.0, (w - 2.0).max(2.0));
                child.y = (b.y + ang.sin() * off).clamp(2.0, (h - 2.0).max(2.0));
                child.vx = b.vx + ang.cos() * 0.05;
                child.vy = b.vy + ang.sin() * 0.05;
                child.r = (b.r * self.rng.gen_range_f64(0.55, 0.75)).max(2.5);
                child.heat = b.heat;
                child.age = 0.0;
                child.cool = self.rng.gen_range_f64(4.0, 9.0);
                child.gen = b.gen + 1;

                b.r = (b.r * 0.85).max(3.0);
                b.age = 0.0;
                b.cool = self.rng.gen_range_f64(4.0, 9.0);
                new_blobs.push(child);
            }
        }
        if !new_blobs.is_empty() {
            self.blobs.extend(new_blobs);
        }
    }

    fn shade_field(&self, val: f64) -> Option<Rgb> {
        if val <= FIELD_THRESHOLD || self.palette.is_empty() {
            return None;
        }
        // Нормируем интенсивность над порогом (0.75 -> 2.1+) для плавного градиента ядра
        let norm = ((val - FIELD_THRESHOLD) / 1.35).clamp(0.0, 1.0);
        let p0 = self.palette[0];
        let p1 = self.palette[1.min(self.palette.len() - 1)];
        let p2 = self.palette[2.min(self.palette.len() - 1)];
        let p3 = self.palette[self.palette.len() - 1];

        let col = if norm < 0.35 {
            lerp_rgb(p0, p1, norm / 0.35)
        } else if norm < 0.75 {
            lerp_rgb(p1, p2, (norm - 0.35) / 0.40)
        } else {
            lerp_rgb(p2, p3, (norm - 0.75) / 0.25)
        };
        Some(col)
    }

    pub fn draw(&mut self, surface: &mut impl Surface) {
        let cols = surface.cols().max(1);
        let rows = surface.rows().max(1);
        self.resize(cols, rows);

        if self.blobs.is_empty() {
            return;
        }

        let pw = cols;
        let ph = rows * 2;
        self.field.fill(0.0);

        for b in &self.blobs {
            let br = b.r + 1.2 * (self.t * b.freq + b.phase).sin();
            let br2 = br * br;
            let denom_offset = br2 * 0.6;
            for (j, &yc) in self.y_coords.iter().enumerate() {
                let dy = yc - b.y;
                let dy2 = dy * dy;
                let row_off = j * pw;
                for (i, &xc) in self.x_coords.iter().enumerate() {
                    let dx = xc - b.x;
                    self.field[row_off + i] += br2 / (dx * dx + dy2 + denom_offset);
                }
            }
        }

        let mut buf = [0u8; 4];
        for y in 0..rows {
            let top_row = y * 2;
            let bot_row = y * 2 + 1;
            for x in 0..cols {
                let top_col = self.shade_field(self.field[top_row * pw + x]);
                let bot_col = self.shade_field(self.field[bot_row * pw + x]);

                match (top_col, bot_col) {
                    (None, None) => {}
                    (Some(tc), None) => {
                        let s = '▀'.encode_utf8(&mut buf);
                        surface.put_str(x, y, s, tc);
                    }
                    (None, Some(bc)) => {
                        let s = '▄'.encode_utf8(&mut buf);
                        surface.put_str(x, y, s, bc);
                    }
                    (Some(tc), Some(bc)) => {
                        let mix = lerp_rgb(tc, bc, 0.5);
                        let s = '█'.encode_utf8(&mut buf);
                        surface.put_str(x, y, s, mix);
                    }
                }
            }
        }
    }
}