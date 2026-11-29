use crate::{Rgb, Surface};
use std::f64::consts::TAU;
use std::fs;
use std::path::Path;
use std::time::{Instant, SystemTime};

#[derive(Clone, Debug)]
pub struct PixelConfig {
    pub color: String,
    pub interval_ms: u64,
    pub speed: f64,
    pub scale: usize,
}

impl Default for PixelConfig {
    fn default() -> Self {
        Self {
            color: "cyan".to_string(),
            interval_ms: 33,
            speed: 1.0,
            scale: 20,
        }
    }
}

pub struct Pixel {
    pub cfg: PixelConfig,
    time: f64,
    gw: usize,
    gh: usize,
    grid: Vec<f64>,
    palette: Vec<Rgb>,
    cur_color: String,
    last_live_read: Option<Instant>,
    last_live_mtime: Option<SystemTime>,
}

impl Pixel {
    pub fn new(cfg: PixelConfig) -> Self {
        let mut p = Self {
            time: 0.0,
            gw: 20,
            gh: 14,
            grid: Vec::new(),
            palette: Vec::new(),
            cur_color: String::new(),
            last_live_read: None,
            last_live_mtime: None,
            cfg,
        };
        p.set_color(&p.cfg.color.clone());
        p.rebuild_grid(p.cfg.scale);
        p
    }

    pub fn set_color(&mut self, name: &str) {
        self.cfg.color = name.to_string();
        self.cur_color = name.to_string();
        self.palette = palette_for(name);
    }

    fn rebuild_grid(&mut self, scale: usize) {
        self.gw = scale.clamp(4, 80);
        self.gh = ((self.gw as f64) * 0.7).round().max(3.0) as usize;
        self.grid = vec![0.0; self.gw * self.gh];
    }

    pub fn resize(&mut self, _cols: usize, _rows: usize) {}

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
        let Some(section) = extract_json_object(&raw, "pixel") else {
            return;
        };

        if let Some(c) = extract_json_str(&section, "color") {
            if c != self.cur_color {
                self.set_color(&c);
            }
        }
        if let Some(sc) = extract_json_u64(&section, "scale") {
            let new_scale = (sc as usize).clamp(4, 80);
            if new_scale != self.cfg.scale {
                self.cfg.scale = new_scale;
                self.rebuild_grid(new_scale);
            }
        }
        if let Some(sp) = extract_json_f64(&section, "speed") {
            self.cfg.speed = sp.clamp(0.05, 8.0);
        }
        if let Some(ms) = extract_json_u64(&section, "interval_ms") {
            self.cfg.interval_ms = ms.max(1);
        } else if let Some(fps) = extract_json_u64(&section, "fps") {
            self.cfg.interval_ms = (1000 / fps.max(1)).max(1);
        }
    }

    pub fn tick(&mut self) {
        let ms = self.cfg.interval_ms.max(1) as f64;
        let dt = ms / 1000.0;
        let speed = self.cfg.speed.max(0.05);
        self.time += 0.6 * speed * (dt / 0.033);

        let t = self.time;
        let gw = self.gw.max(1) as f64;
        let gh = self.gh.max(1) as f64;

        // Плазменная сетка по мотивам pixel.py, но с плавным переливом
        for y in 0..self.gh {
            let ny = (y as f64) / gh;
            for x in 0..self.gw {
                let nx = (x as f64) / gw;
                let wave = (nx * TAU + ny * TAU * 0.8 + t * 0.35 + (nx * TAU * 0.5 + t * 0.15).sin() * 0.6).sin();
                let v = (wave * 0.5 + 0.5).clamp(0.0, 1.0);
                self.grid[y * self.gw + x] = v;
            }
        }
    }

    pub fn draw(&self, s: &mut dyn Surface) {
        if self.palette.is_empty() || self.gw == 0 || self.gh == 0 {
            return;
        }
        let cols = s.cols();
        let rows = s.rows();
        if cols == 0 || rows == 0 {
            return;
        }

        // Рисуем крупные пиксели через '██' (или '█'), чтобы ячейки выглядели как квадратные пиксели
        let mut x = 0usize;
        while x < cols {
            let gx = (x * self.gw) / cols.max(1);
            for y in 0..rows {
                let gy = (y * self.gh) / rows.max(1);
                let v = self.grid[gy * self.gw + gx];
                if v < 0.55 {
                    continue;
                }
                let norm = ((v - 0.55) / 0.45).clamp(0.0, 1.0);
                let color = sample_palette(&self.palette, norm);

                if x + 1 < cols {
                    let gx_next = ((x + 1) * self.gw) / cols.max(1);
                    if gx_next == gx {
                        s.put_str(x, y, "██", color);
                        continue;
                    }
                }
                s.put_str(x, y, "█", color);
            }

            let mut next_x = x + 1;
            while next_x < cols && ((next_x * self.gw) / cols.max(1)) == gx {
                next_x += 1;
            }
            x = next_x;
        }
    }
}

fn lerp_u8(a: u8, b: u8, t: f64) -> u8 {
    let af = a as f64;
    let bf = b as f64;
    (af + (bf - af) * t.clamp(0.0, 1.0)).round().clamp(0.0, 255.0) as u8
}

fn lerp_rgb(a: Rgb, b: Rgb, t: f64) -> Rgb {
    Rgb {
        r: lerp_u8(a.r, b.r, t),
        g: lerp_u8(a.g, b.g, t),
        b: lerp_u8(a.b, b.b, t),
    }
}

fn sample_palette(pal: &[Rgb], t: f64) -> Rgb {
    if pal.len() == 1 {
        return pal[0];
    }
    let scaled = t.clamp(0.0, 1.0) * ((pal.len() - 1) as f64);
    let idx = (scaled.floor() as usize).min(pal.len() - 2);
    let frac = scaled - (idx as f64);
    lerp_rgb(pal[idx], pal[idx + 1], frac)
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