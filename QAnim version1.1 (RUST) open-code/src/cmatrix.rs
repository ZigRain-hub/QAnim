// QAnim - CMatrix
// Copyright (c) 2026 [ZigRain-hub]

use crate::{Rgb, Surface};
use std::fs;
use std::path::Path;
use std::time::{Instant, SystemTime};

pub const BASE_SPEED: f64 = 15.0;
pub const MAX_DT: f64 = 0.05;
pub const MAX_LEN: usize = 20;
pub const REFERENCE_ROWS: f64 = 54.0;
pub const LIVE_POLL_INTERVAL_SECS: f64 = 0.2;

/// Строго одноячеечные символы (не ломают сетку в Windows / VT терминалах).
pub const ASCII_GLYPHS: &[u8] =
    b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789@#$%&*+-=<>?/\\|";

/// Опциональный набор катаканы (включается отдельно, если шрифт корректно держит ширину).
pub const KATAKANA_GLYPHS: &[char] = &[
    'ア', 'イ', 'ウ', 'エ', 'オ', 'カ', 'キ', 'ク', 'ケ', 'コ',
    'サ', 'シ', 'ス', 'セ', 'ソ', 'タ', 'チ', 'ツ', 'テ', 'ト',
    'ナ', 'ニ', 'ヌ', 'ネ', 'ノ', 'ハ', 'ヒ', 'フ', 'ヘ', 'ホ',
    'マ', 'ミ', 'ム', 'メ', 'モ', 'ヤ', 'ユ', 'ヨ', 'ラ', 'リ',
    'ル', 'レ', 'ロ', 'ワ', 'ヲ', 'ン',
];

#[derive(Debug, Clone)]
pub struct MatrixConfig {
    pub color: String,
    pub interval_ms: u64,
    pub speed: f64,
    pub density: f64,
    pub katakana: bool,
}

impl Default for MatrixConfig {
    fn default() -> Self {
        Self {
            color: "matrix".to_string(),
            interval_ms: 33,
            speed: 1.0,
            density: 0.85,
            katakana: false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Drop {
    pub col: usize,
    pub pos: f64,
    pub speed: f64,
    pub length: usize,
}

impl Drop {
    pub fn new(col: usize) -> Self {
        Self {
            col,
            pos: 0.0,
            speed: BASE_SPEED,
            length: 10,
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

    fn gen_range_usize(&mut self, start: usize, end_exclusive: usize) -> usize {
        if end_exclusive <= start {
            return start;
        }
        let span = (end_exclusive - start) as u64;
        start + (self.next_u64() % span) as usize
    }

    fn gen_range_f64(&mut self, min_val: f64, max_val: f64) -> f64 {
        let unit = (self.next_u64() >> 11) as f64 / ((1u64 << 53) as f64);
        min_val + (max_val - min_val) * unit
    }

    fn pick_glyph(&mut self, katakana: bool) -> char {
        if katakana && self.gen_range_usize(0, 100) < 55 {
            let idx = self.gen_range_usize(0, KATAKANA_GLYPHS.len());
            KATAKANA_GLYPHS[idx]
        } else {
            let idx = self.gen_range_usize(0, ASCII_GLYPHS.len());
            ASCII_GLYPHS[idx] as char
        }
    }
}

fn lighten(c: Rgb, k: f64) -> Rgb {
    let k = k.clamp(0.0, 1.0);
    let mix = |v: u8| -> u8 {
        let vf = f64::from(v);
        (vf + (255.0 - vf) * k).round().clamp(0.0, 255.0) as u8
    };
    Rgb {
        r: mix(c.r),
        g: mix(c.g),
        b: mix(c.b),
    }
}

fn lerp_rgb(a: Rgb, b: Rgb, t: f64) -> Rgb {
    let t = t.clamp(0.0, 1.0);
    let interp = |x: u8, y: u8| -> u8 {
        let xf = f64::from(x);
        let yf = f64::from(y);
        (xf + (yf - xf) * t).round().clamp(0.0, 255.0) as u8
    };
    Rgb {
        r: interp(a.r, b.r),
        g: interp(a.g, b.g),
        b: interp(a.b, b.b),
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
            Rgb { r: 8, g: 36, b: 12 },
            Rgb { r: 20, g: 110, b: 34 },
            Rgb { r: 42, g: 205, b: 68 },
            Rgb { r: 120, g: 255, b: 140 },
        ],
    }
}

pub struct Matrix {
    pub cfg: MatrixConfig,
    cur_color: String,
    pub colors: Vec<Rgb>,
    pub head_color: Rgb,
    pub trail_color: Rgb,
    pub tail_color: Rgb,
    pub cols: usize,
    pub rows: usize,
    pub grid: Vec<Vec<char>>,
    pub drops: Vec<Drop>,

    rng: Rng,
    last_live_read: Instant,
    last_live_mtime: Option<SystemTime>,
    last_tick: Instant,
}

impl Matrix {
    pub fn new(cfg: MatrixConfig) -> Self {
        let seed = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0xA5A5_5A5A_1234_5678);

        let now = Instant::now();
        let initial_color = cfg.color.clone();
        let mut m = Self {
            cfg,
            cur_color: String::new(),
            colors: Vec::new(),
            head_color: Rgb { r: 255, g: 255, b: 255 },
            trail_color: Rgb { r: 200, g: 255, b: 200 },
            tail_color: Rgb { r: 100, g: 200, b: 100 },
            cols: 0,
            rows: 0,
            grid: Vec::new(),
            drops: Vec::new(),
            rng: Rng::new(seed),
            last_live_read: now - std::time::Duration::from_secs(10),
            last_live_mtime: None,
            last_tick: now,
        };
        m.set_color(&initial_color);
        m
    }

    pub fn set_color(&mut self, name: &str) {
        self.cfg.color = name.to_string();
        self.cur_color = name.to_string();
        self.colors = get_palette(name);
        let n = self.colors.len();
        let last = self.colors[n - 1];
        self.head_color = lighten(last, 0.55);
        self.trail_color = self.colors[n.saturating_sub(2).min(n - 1)];
        self.tail_color = self.colors[(n / 3).min(n - 1)];
    }

    pub fn resize(&mut self, cols: usize, rows: usize) {
        let cols = cols.max(1);
        let rows = rows.max(1);
        if (cols, rows) == (self.cols, self.rows) {
            return;
        }

        let katakana = self.cfg.katakana;
        let mut new_grid = Vec::with_capacity(cols);
        for c in 0..cols {
            let mut col_vec = if c < self.grid.len() {
                let mut existing = std::mem::take(&mut self.grid[c]);
                existing.truncate(rows);
                while existing.len() < rows {
                    existing.push(self.rng.pick_glyph(katakana));
                }
                existing
            } else {
                (0..rows).map(|_| self.rng.pick_glyph(katakana)).collect()
            };
            new_grid.push(col_vec);
        }
        self.grid = new_grid;

        if self.rows > 0 && rows != self.rows {
            let ratio = rows as f64 / self.rows as f64;
            for d in &mut self.drops {
                d.pos *= ratio;
                let scaled = (d.length as f64 * ratio).round() as usize;
                d.length = scaled.clamp(3, MAX_LEN.min(rows).max(3));
            }
        }

        let initial = self.drops.is_empty();
        self.cols = cols;
        self.rows = rows;
        self.sync_drops(initial);
        self.last_tick = Instant::now();
    }

    fn new_length(&mut self) -> usize {
        let scale = if REFERENCE_ROWS > 0.0 {
            self.rows as f64 / REFERENCE_ROWS
        } else {
            1.0
        };
        let scaled_max = (MAX_LEN as f64 * scale).round() as usize;
        let hi = MAX_LEN.min(scaled_max).min(self.rows).max(3);
        let lo = hi.min(5).max(3);
        self.rng.gen_range_usize(lo, hi + 1)
    }

    fn min_spawn_pos_for_col(&self, col: usize) -> f64 {
        let mut min_head = 0.0_f64;
        for d in &self.drops {
            if d.col == col {
                // Держим зазор минимум в длину хвоста + пару строк, чтобы потоки не сливались
                let bottom_limit = d.pos - (d.length as f64) - 4.0;
                if bottom_limit < min_head {
                    min_head = bottom_limit;
                }
            }
        }
        min_head
    }

    fn respawn(&mut self, d: &mut Drop, initial: bool) {
        d.length = self.new_length();
        d.speed = BASE_SPEED * self.rng.gen_range_f64(0.65, 1.35);
        if initial {
            d.pos = self.rng.gen_range_f64(-(self.rows as f64) * 0.5, (self.rows as f64) * 0.85);
        } else {
            let upper = self.min_spawn_pos_for_col(d.col).min(0.0);
            let lower = upper - (self.rows as f64) * 0.5 - 4.0;
            d.pos = self.rng.gen_range_f64(lower, upper);
        }
    }

    fn sync_drops(&mut self, initial: bool) {
        if self.cols == 0 {
            return;
        }
        let target = ((self.cols as f64) * self.cfg.density)
            .round()
            .clamp(1.0, (self.cols * 2) as f64) as usize;
        self.drops.retain(|d| d.col < self.cols);

        if self.drops.len() > target {
            for i in (1..self.drops.len()).rev() {
                let j = self.rng.gen_range_usize(0, i + 1);
                self.drops.swap(i, j);
            }
            self.drops.truncate(target);
        }

        while self.drops.len() < target {
            let mut counts = vec![0usize; self.cols];
            for d in &self.drops {
                counts[d.col] += 1;
            }
            let min_count = *counts.iter().min().unwrap_or(&0);
            let candidates: Vec<usize> = counts
                .iter()
                .enumerate()
                .filter_map(|(idx, &cnt)| if cnt == min_count { Some(idx) } else { None })
                .collect();
            let col = candidates[self.rng.gen_range_usize(0, candidates.len())];
            let mut drop = Drop::new(col);
            self.respawn(&mut drop, initial);
            self.drops.push(drop);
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
        let Some(sec_start) = raw.find("\"cmatrix\"") else { return };
        let after_key = &raw[sec_start + 9..];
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
                "speed" => {
                    if let Ok(spd) = val.parse::<f64>() {
                        self.cfg.speed = spd.max(0.05);
                    }
                }
                "interval_ms" => {
                    if let Ok(ms) = val.parse::<u64>() {
                        self.cfg.interval_ms = ms.max(1);
                    }
                }
                "density" => {
                    if let Ok(dens) = val.parse::<f64>() {
                        let clamped = dens.clamp(0.05, 2.0);
                        if (clamped - self.cfg.density).abs() > 1e-4 {
                            self.cfg.density = clamped;
                            self.sync_drops(false);
                        }
                    }
                }
                "katakana" => {
                    if let Ok(flag) = val.parse::<bool>() {
                        self.cfg.katakana = flag;
                    }
                }
                _ => {}
            }
        }
    }

    pub fn tick(&mut self) {
        if self.cols == 0 || self.rows == 0 {
            return;
        }

        let now = Instant::now();
        let dt = now
            .saturating_duration_since(self.last_tick)
            .as_secs_f64()
            .clamp(0.0, MAX_DT);
        self.last_tick = now;

        let rows = self.rows;
        let katakana = self.cfg.katakana;
        let spd = self.cfg.speed;
        let height_factor = if REFERENCE_ROWS > 0.0 {
            rows as f64 / REFERENCE_ROWS
        } else {
            1.0
        };

        let mut respawns = Vec::new();
        for (idx, d) in self.drops.iter_mut().enumerate() {
            let old_head = d.pos.floor() as i32;
            d.pos += d.speed * spd * dt * height_factor;
            let new_head = d.pos.floor() as i32;

            // Обновляем символ только в ячейках, куда только что дошла голова капли
            if new_head > old_head && d.col < self.grid.len() {
                let start_y = (old_head + 1).max(0) as usize;
                let end_y = new_head.min((rows as i32) - 1);
                if end_y >= 0 {
                    for y in start_y..=(end_y as usize) {
                        self.grid[d.col][y] = self.rng.pick_glyph(katakana);
                    }
                }
            }

            if d.pos - (d.length as f64) > rows as f64 {
                respawns.push(idx);
            }
        }

        for idx in respawns {
            let mut drop = self.drops[idx].clone();
            self.respawn(&mut drop, false);
            self.drops[idx] = drop;
        }
    }

    pub fn draw(&self, surface: &mut impl Surface) {
        if self.colors.is_empty() || self.cols == 0 || self.rows == 0 {
            return;
        }
        let max_rows = self.rows.min(surface.rows());
        let max_cols = self.cols.min(surface.cols());

        let head_c = self.head_color;
        let trail_c = self.trail_color;
        let tail_c = self.tail_color;
        let dim_c = self.colors[0];

        let mut buf = [0u8; 4];

        for d in &self.drops {
            if d.col >= max_cols {
                continue;
            }
            let head = d.pos.floor() as i32;
            let len = d.length.max(1);

            for i in 0..len {
                let y_i32 = head - (i as i32);
                if y_i32 < 0 {
                    break;
                }
                let y = y_i32 as usize;
                if y >= max_rows {
                    continue;
                }

                let ch = self.grid[d.col][y];
                let color = if i == 0 {
                    head_c
                } else if i < 3 {
                    let t = (i - 1) as f64 / 2.0;
                    lerp_rgb(head_c, trail_c, 0.35 + t * 0.65)
                } else {
                    let denom = (len.saturating_sub(3)).max(1) as f64;
                    let t = ((i - 3) as f64) / denom;
                    if t < 0.5 {
                        lerp_rgb(trail_c, tail_c, t * 2.0)
                    } else {
                        lerp_rgb(tail_c, dim_c, (t - 0.5) * 2.0)
                    }
                };

                let glyph_str = ch.encode_utf8(&mut buf);
                surface.put_str(d.col, y, glyph_str, color);
            }
        }
    }
}