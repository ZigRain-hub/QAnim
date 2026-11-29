use crate::{Rgb, Surface};
use std::fs;
use std::path::Path;
use std::time::{Instant, SystemTime};

const POOL: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789!@#$%^&*()";

#[derive(Clone, Debug)]
pub struct RainConfig {
    pub color: String,
    pub interval_ms: u64,
    pub speed: f64,
    pub density: f64,
}

impl Default for RainConfig {
    fn default() -> Self {
        Self {
            color: "matrix".to_string(),
            interval_ms: 33,
            speed: 1.0,
            density: 1.0,
        }
    }
}

#[derive(Clone, Debug)]
struct Drop {
    x: usize,
    y: f64,
    base_speed: f64, // строк в секунду при speed = 1.0
    ch: char,
    trail_len: usize,
    glyph_timer: f64,
    splash: f64, // 0.0..1.0 когда капля ударяется о низ
}

pub struct Rain {
    pub cfg: RainConfig,
    cols: usize,
    rows: usize,
    drops: Vec<Drop>,
    palette: Vec<Rgb>,
    cur_color: String,
    rng_state: u64,
    last_live_read: Option<Instant>,
    last_live_mtime: Option<SystemTime>,
}

impl Rain {
    pub fn new(cfg: RainConfig) -> Self {
        let mut r = Self {
            cols: 80,
            rows: 24,
            drops: Vec::new(),
            palette: Vec::new(),
            cur_color: String::new(),
            rng_state: 0x9E37_79B9_7F4A_7C15,
            last_live_read: None,
            last_live_mtime: None,
            cfg,
        };
        r.set_color(&r.cfg.color.clone());
        r.alloc_drops();
        r
    }

    pub fn set_color(&mut self, name: &str) {
        self.cfg.color = name.to_string();
        self.cur_color = name.to_string();
        self.palette = palette_for(name);
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.rng_state;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.rng_state = x;
        x
    }

    fn rand_f64(&mut self, min: f64, max: f64) -> f64 {
        let u = (self.next_u64() as f64) / (u64::MAX as f64);
        min + (max - min) * u
    }

    fn rand_usize(&mut self, max_excl: usize) -> usize {
        if max_excl == 0 {
            0
        } else {
            (self.next_u64() as usize) % max_excl
        }
    }

    fn rand_char(&mut self) -> char {
        let idx = self.rand_usize(POOL.len());
        POOL[idx] as char
    }

    fn rand_base_speed(&mut self) -> f64 {
        // Базовая скорость 6.0 строк/с с разбросом ±50% (как в исходном rain.py)
        self.rand_f64(0.5, 1.5) * 6.0
    }

    fn alloc_drops(&mut self) {
        let cols = self.cols.max(1);
        let rows = self.rows.max(1) as f64;
        let density = self.cfg.density.max(0.05);
        let count = ((cols as f64) * density).round() as usize;
        let count = count.clamp(10, 500);

        let mut next_drops = Vec::with_capacity(count);
        for _ in 0..count {
            let x = self.rand_usize(cols);
            let y = self.rand_f64(-rows, rows);
            let base_speed = self.rand_base_speed();
            let ch = self.rand_char();
            let trail_len = self.rand_usize(5) + 2; // 2..6 символов шлейфа
            let glyph_timer = self.rand_f64(0.05, 0.35);

            next_drops.push(Drop {
                x,
                y,
                base_speed,
                ch,
                trail_len,
                glyph_timer,
                splash: 0.0,
            });
        }
        self.drops = next_drops;
    }

    pub fn resize(&mut self, cols: usize, rows: usize) {
        let cols = cols.max(1);
        let rows = rows.max(1);
        if cols != self.cols || rows != self.rows {
            self.cols = cols;
            self.rows = rows;
            self.alloc_drops();
        }
    }

    pub fn poll_live_config(&mut self, live_cfg: &Path) {
        let now = Instant::now();
        if let Some(last) = self.last_live_read {
            if now.duration_since(last).as_millis() < 200 {
                return;
            }
        }
        self.last_live_read = Some(now);

        let meta = match fs::metadata(live_cfg) {
            Ok(m) => m,
            Err(_) => return,
        };
        let mtime = match meta.modified() {
            Ok(t) => t,
            Err(_) => return,
        };
        if self.last_live_mtime == Some(mtime) {
            return;
        }
        self.last_live_mtime = Some(mtime);

        let raw = match fs::read_to_string(live_cfg) {
            Ok(s) => s,
            Err(_) => return,
        };
        let Some(section) = extract_json_object(&raw, "rain") else {
            return;
        };

        if let Some(c) = extract_json_str(&section, "color") {
            if c != self.cur_color {
                self.set_color(&c);
            }
        }
        if let Some(ms) = extract_json_u64(&section, "interval_ms") {
            self.cfg.interval_ms = ms.max(1);
        } else if let Some(fps) = extract_json_u64(&section, "fps") {
            self.cfg.interval_ms = (1000 / fps.max(1)).max(1);
        }

        let mut changed = false;
        if let Some(sp) = extract_json_f64(&section, "speed") {
            let new_speed = sp.clamp(0.05, 8.0);
            if (new_speed - self.cfg.speed).abs() > 1e-4 {
                self.cfg.speed = new_speed;
                changed = true;
            }
        }
        if let Some(den) = extract_json_f64(&section, "density") {
            let new_den = den.clamp(0.05, 8.0);
            if (new_den - self.cfg.density).abs() > 1e-4 {
                self.cfg.density = new_den;
                changed = true;
            }
        }
        if changed {
            self.alloc_drops();
        }
    }

    pub fn tick(&mut self) {
        let ms = self.cfg.interval_ms.max(1) as f64;
        let dt = ms / 1000.0;
        let speed_mul = self.cfg.speed.max(0.05);
        let cols = self.cols.max(1);
        let rows = self.rows.max(1) as f64;

        for i in 0..self.drops.len() {
            let cur_x = self.drops[i].x;
            let cur_y = self.drops[i].y;
            let base_speed = self.drops[i].base_speed;
            let cur_ch = self.drops[i].ch;
            let cur_trail = self.drops[i].trail_len;
            let cur_timer = self.drops[i].glyph_timer;
            let cur_splash = self.drops[i].splash;

            let next_y = cur_y + base_speed * speed_mul * dt;
            let next_timer = cur_timer - dt;
            let mut next_splash = (cur_splash - dt * 3.5).max(0.0);

            if cur_y < rows - 1.0 && next_y >= rows - 1.0 {
                next_splash = 1.0;
            }

            let respawning = next_y > rows + (cur_trail as f64) + 2.0;

            let new_x = if respawning {
                self.rand_usize(cols)
            } else {
                cur_x
            };
            let new_y = if respawning {
                self.rand_f64(-5.0, -1.0)
            } else {
                next_y
            };
            let new_ch = if respawning || next_timer <= 0.0 {
                self.rand_char()
            } else {
                cur_ch
            };
            let new_timer = if respawning || next_timer <= 0.0 {
                self.rand_f64(0.06, 0.32)
            } else {
                next_timer
            };
            let new_trail = if respawning {
                self.rand_usize(5) + 2
            } else {
                cur_trail
            };

            let d = &mut self.drops[i];
            d.x = new_x;
            d.y = new_y;
            d.ch = new_ch;
            d.trail_len = new_trail;
            d.glyph_timer = new_timer;
            d.splash = next_splash;
        }
    }

    pub fn draw(&self, s: &mut dyn Surface) {
        if self.palette.is_empty() {
            return;
        }
        let cols = s.cols();
        let rows = s.rows();
        if cols == 0 || rows == 0 {
            return;
        }

        let pal_len = self.palette.len();
        let head_color = bright_accent(self.palette[pal_len - 1]);

        for d in &self.drops {
            if d.x >= cols {
                continue;
            }

            // Лёгкий всплеск у нижней строки
            if d.splash > 0.05 && rows >= 2 {
                let splash_y = rows - 1;
                let splash_col = scale_rgb(self.palette[0], d.splash * 0.75);
                if d.x > 0 {
                    s.put_str(d.x - 1, splash_y, "·", splash_col);
                }
                if d.x + 1 < cols {
                    s.put_str(d.x + 1, splash_y, "·", splash_col);
                }
            }

            let head_row = d.y.floor() as isize;
            for step in 0..=d.trail_len {
                let ry = head_row - (step as isize);
                if ry < 0 || ry >= rows as isize {
                    continue;
                }
                let uy = ry as usize;
                let progress = (uy as f64) / ((rows.max(1)) as f64);
                let pal_idx = ((progress * ((pal_len - 1) as f64)).round() as usize).min(pal_len - 1);
                let base_col = self.palette[pal_idx];

                if step == 0 {
                    // Яркая голова капли
                    let buf = [d.ch; 1];
                    let text: String = buf.iter().collect();
                    s.put_str(d.x, uy, &text, head_color);
                } else {
                    // Затухающий шлейф
                    let fade = 1.0 - ((step as f64) / ((d.trail_len + 1) as f64));
                    let fade_curved = fade * fade;
                    if fade_curved < 0.08 {
                        continue;
                    }
                    let col = scale_rgb(base_col, fade_curved);
                    let glyph = if step == 1 {
                        let buf = [d.ch; 1];
                        buf.iter().collect::<String>()
                    } else if step <= 3 {
                        "│".to_string()
                    } else {
                        "·".to_string()
                    };
                    s.put_str(d.x, uy, &glyph, col);
                }
            }
        }
    }
}

fn bright_accent(c: Rgb) -> Rgb {
    Rgb {
        r: c.r.saturating_add(45),
        g: c.g.saturating_add(45),
        b: c.b.saturating_add(45),
    }
}

fn scale_rgb(c: Rgb, k: f64) -> Rgb {
    let f = k.clamp(0.0, 1.0);
    Rgb {
        r: ((c.r as f64) * f).round().clamp(0.0, 255.0) as u8,
        g: ((c.g as f64) * f).round().clamp(0.0, 255.0) as u8,
        b: ((c.b as f64) * f).round().clamp(0.0, 255.0) as u8,
    }
}

fn palette_for(name: &str) -> Vec<Rgb> {
    match name.trim().to_ascii_lowercase().as_str() {
        "matrix" | "green" => vec![
            Rgb { r: 20, g: 110, b: 34 },
            Rgb { r: 42, g: 205, b: 68 },
            Rgb { r: 120, g: 255, b: 140 },
        ],
        "mint" => vec![
            Rgb { r: 30, g: 130, b: 95 },
            Rgb { r: 75, g: 220, b: 165 },
            Rgb { r: 170, g: 255, b: 220 },
        ],
        "cyan" | "cyber" => vec![
            Rgb { r: 14, g: 95, b: 122 },
            Rgb { r: 28, g: 175, b: 210 },
            Rgb { r: 90, g: 235, b: 255 },
        ],
        "ice" => vec![
            Rgb { r: 40, g: 100, b: 180 },
            Rgb { r: 110, g: 190, b: 255 },
            Rgb { r: 220, g: 245, b: 255 },
        ],
        "blue" => vec![
            Rgb { r: 30, g: 65, b: 150 },
            Rgb { r: 70, g: 130, b: 235 },
            Rgb { r: 170, g: 215, b: 255 },
        ],
        "purple" | "hypr" | "hyprland" | "violet" | "catppuccin" => vec![
            Rgb { r: 92, g: 44, b: 175 },
            Rgb { r: 155, g: 88, b: 250 },
            Rgb { r: 208, g: 162, b: 255 },
        ],
        "pink" | "rose" | "magenta" | "sakura" => vec![
            Rgb { r: 145, g: 40, b: 95 },
            Rgb { r: 230, g: 95, b: 165 },
            Rgb { r: 255, g: 190, b: 225 },
        ],
        "red" | "crimson" => vec![
            Rgb { r: 145, g: 25, b: 30 },
            Rgb { r: 235, g: 65, b: 65 },
            Rgb { r: 255, g: 170, b: 170 },
        ],
        "orange" => vec![
            Rgb { r: 155, g: 65, b: 12 },
            Rgb { r: 245, g: 135, b: 35 },
            Rgb { r: 255, g: 210, b: 125 },
        ],
        "gold" | "amber" => vec![
            Rgb { r: 128, g: 64, b: 10 },
            Rgb { r: 220, g: 124, b: 18 },
            Rgb { r: 255, g: 196, b: 80 },
        ],
        "yellow" => vec![
            Rgb { r: 150, g: 120, b: 15 },
            Rgb { r: 235, g: 205, b: 45 },
            Rgb { r: 255, g: 250, b: 160 },
        ],
        "white" | "snow" => vec![
            Rgb { r: 125, g: 130, b: 145 },
            Rgb { r: 220, g: 225, b: 235 },
            Rgb { r: 255, g: 255, b: 255 },
        ],
        "gray" => vec![
            Rgb { r: 80, g: 85, b: 95 },
            Rgb { r: 150, g: 155, b: 165 },
            Rgb { r: 225, g: 230, b: 235 },
        ],
        "fire" => vec![
            Rgb { r: 155, g: 28, b: 8 },
            Rgb { r: 240, g: 92, b: 16 },
            Rgb { r: 255, g: 210, b: 72 },
        ],
        "sunset" => vec![
            Rgb { r: 155, g: 35, b: 90 },
            Rgb { r: 245, g: 100, b: 90 },
            Rgb { r: 255, g: 205, b: 120 },
        ],
        "ocean" => vec![
            Rgb { r: 10, g: 80, b: 135 },
            Rgb { r: 25, g: 160, b: 190 },
            Rgb { r: 130, g: 240, b: 230 },
        ],
        "toxic" => vec![
            Rgb { r: 65, g: 130, b: 10 },
            Rgb { r: 150, g: 230, b: 25 },
            Rgb { r: 220, g: 255, b: 100 },
        ],
        "blood" => vec![
            Rgb { r: 110, g: 8, b: 18 },
            Rgb { r: 200, g: 25, b: 40 },
            Rgb { r: 255, g: 100, b: 115 },
        ],
        "cyberpunk" => vec![
            Rgb { r: 100, g: 20, b: 130 },
            Rgb { r: 220, g: 40, b: 190 },
            Rgb { r: 80, g: 240, b: 255 },
        ],
        "neon" => vec![
            Rgb { r: 130, g: 30, b: 160 },
            Rgb { r: 240, g: 70, b: 220 },
            Rgb { r: 100, g: 240, b: 255 },
        ],
        "rainbow" => vec![
            Rgb { r: 20, g: 90, b: 220 },
            Rgb { r: 20, g: 220, b: 150 },
            Rgb { r: 250, g: 220, b: 50 },
        ],
        _ => vec![
            Rgb { r: 21, g: 128, b: 61 },
            Rgb { r: 34, g: 197, b: 94 },
            Rgb { r: 134, g: 239, b: 172 },
        ],
    }
}

fn extract_json_object(json: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let key_pos = json.find(&needle)?;
    let after_key = &json[key_pos + needle.len()..];
    let colon_pos = after_key.find(':')?;
    let after_colon = after_key[colon_pos + 1..].trim_start();
    if !after_colon.starts_with('{') {
        return None;
    }

    let mut depth = 0usize;
    let mut in_str = false;
    let mut escape = false;
    for (idx, ch) in after_colon.char_indices() {
        if escape {
            escape = false;
            continue;
        }
        if ch == '\\' && in_str {
            escape = true;
            continue;
        }
        if ch == '"' {
            in_str = !in_str;
            continue;
        }
        if !in_str {
            if ch == '{' {
                depth += 1;
            } else if ch == '}' {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(after_colon[..=idx].to_string());
                }
            }
        }
    }
    None
}

fn extract_json_str(obj: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let pos = obj.find(&needle)?;
    let rest = &obj[pos + needle.len()..];
    let colon = rest.find(':')?;
    let after = rest[colon + 1..].trim_start();
    let after_q = after.strip_prefix('"')?;
    let mut out = String::new();
    let mut esc = false;
    for ch in after_q.chars() {
        if esc {
            out.push(ch);
            esc = false;
        } else if ch == '\\' {
            esc = true;
        } else if ch == '"' {
            return Some(out);
        } else {
            out.push(ch);
        }
    }
    None
}

fn extract_json_u64(obj: &str, key: &str) -> Option<u64> {
    extract_json_number_token(obj, key)?.parse::<u64>().ok()
}

fn extract_json_f64(obj: &str, key: &str) -> Option<f64> {
    extract_json_number_token(obj, key)?.parse::<f64>().ok()
}

fn extract_json_number_token(obj: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let pos = obj.find(&needle)?;
    let rest = &obj[pos + needle.len()..];
    let colon = rest.find(':')?;
    let after = rest[colon + 1..].trim_start();
    let num: String = after
        .chars()
        .take_while(|c| c.is_ascii_digit() || matches!(c, '.' | '-' | '+' | 'e' | 'E'))
        .collect();
    if num.is_empty() {
        None
    } else {
        Some(num)
    }
}