// QAnim - Pixel Clock (Hyprland-style)
// Copyright (c) 2026 [ZigRain-hub]

use crate::{Rgb, Surface};
use std::fs;
use std::path::Path;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

pub const LIVE_POLL_INTERVAL_SECS: f64 = 0.2;

#[derive(Debug, Clone)]
pub struct ClockConfig {
    pub color: String,
    pub interval_ms: u64,
    pub tz: String,
    pub fmt: String,
    pub show_date: bool,
    pub date_fmt: String,
    pub offset: i64,
}

impl Default for ClockConfig {
    fn default() -> Self {
        Self {
            color: "snow".to_string(),
            interval_ms: 200, // 5 FPS по умолчанию, как в pclock.py
            tz: "Europe/Moscow".to_string(),
            fmt: "HH:MM:SS".to_string(),
            show_date: true,
            date_fmt: "%a %b %d".to_string(),
            offset: 0,
        }
    }
}

fn glyph_rows(ch: char) -> Option<&'static [&'static str]> {
    match ch {
        '0' => Some(&["111", "101", "101", "101", "111"]),
        '1' => Some(&["001", "001", "001", "001", "001"]),
        '2' => Some(&["111", "001", "111", "100", "111"]),
        '3' => Some(&["111", "001", "111", "001", "111"]),
        '4' => Some(&["101", "101", "111", "001", "001"]),
        '5' => Some(&["111", "100", "111", "001", "111"]),
        '6' => Some(&["111", "100", "111", "101", "111"]),
        '7' => Some(&["111", "001", "001", "001", "001"]),
        '8' => Some(&["111", "101", "111", "101", "111"]),
        '9' => Some(&["111", "101", "111", "001", "111"]),
        '.' => Some(&["0", "0", "0", "0", "1"]),
        ':' => Some(&["0", "1", "0", "1", "0"]),
        '-' => Some(&["000", "000", "111", "000", "000"]),
        '+' => Some(&["010", "111", "010", "000", "000"]),
        _ => None,
    }
}

pub fn get_scheme(name: &str) -> (Rgb, Rgb) {
    let pair = match name.trim().to_ascii_lowercase().as_str() {
        "fire" => ((255, 110, 45), (200, 80, 35)),
        "purple" => ((190, 110, 255), (130, 70, 190)),
        "green" => ((100, 255, 150), (50, 190, 100)),
        "blue" => ((90, 150, 255), (45, 90, 190)),
        "white" | "snow" => ((255, 255, 255), (175, 180, 190)),
        "red" => ((255, 70, 85), (180, 30, 40)),
        "gold" => ((255, 210, 70), (180, 130, 35)),
        "cyan" => ((50, 240, 255), (30, 150, 180)),
        "matrix" => ((70, 255, 100), (30, 160, 60)),
        "gray" => ((210, 215, 225), (110, 115, 125)),
        "orange" => ((255, 155, 55), (190, 90, 25)),
        "yellow" => ((255, 245, 80), (180, 150, 30)),
        "mint" => ((100, 255, 200), (50, 160, 130)),
        "ice" => ((180, 235, 255), (80, 150, 220)),
        "pink" => ((255, 120, 210), (180, 60, 150)),
        "neon" => ((255, 80, 230), (80, 230, 255)),
        "sunset" => ((255, 150, 100), (210, 70, 130)),
        "ocean" => ((80, 210, 240), (30, 90, 170)),
        "rainbow" => ((255, 80, 220), (70, 220, 255)),
        "cyberpunk" => ((255, 60, 220), (40, 220, 255)),
        "toxic" => ((200, 255, 50), (80, 180, 20)),
        "blood" => ((255, 50, 70), (150, 10, 25)),
        _ => ((230, 230, 230), (120, 120, 120)),
    };
    let (a, b) = pair;
    (Rgb { r: a.0, g: a.1, b: a.2 }, Rgb { r: b.0, g: b.1, b: b.2 })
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

fn parse_bool_flag(s: &str) -> bool {
    !matches!(s.trim().to_ascii_lowercase().as_str(), "0" | "false" | "no" | "")
}

/// Базовое смещение часового пояса в секундах (без внешних крейтов).
fn tz_offset_seconds(tz: &str) -> i64 {
    match tz.trim() {
        "UTC" | "GMT" | "Etc/UTC" => 0,
        "Europe/Moscow" => 3 * 3600,
        "Europe/London" => 0,
        "Europe/Berlin" | "Europe/Paris" => 3600,
        "Asia/Dubai" => 4 * 3600,
        "Asia/Tokyo" => 9 * 3600,
        "America/New_York" => -5 * 3600,
        other => {
            if let Some(rest) = other.strip_prefix("UTC").or_else(|| other.strip_prefix("GMT")) {
                if let Ok(h) = rest.parse::<i64>() {
                    return h * 3600;
                }
            }
            0
        }
    }
}

struct DateTimeParts {
    year: i32,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
    second: u32,
    millis: u32,
    weekday: usize, // 0 = Mon .. 6 = Sun
}

fn civil_from_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (y as i32, m as u32, d as u32)
}

fn current_datetime(tz: &str, extra_offset_sec: i64) -> DateTimeParts {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let total_secs = now.as_secs() as i64 + tz_offset_seconds(tz) + extra_offset_sec;
    let secs_per_day: i64 = 86_400;
    let days = total_secs.div_euclid(secs_per_day);
    let rem = total_secs.rem_euclid(secs_per_day) as u32;

    let hour = rem / 3600;
    let minute = (rem % 3600) / 60;
    let second = rem % 60;
    let millis = now.subsec_millis();

    let (year, month, day) = civil_from_days(days);
    // 1970-01-01 был четвергом (индекс 3 при Пн=0)
    let weekday = ((days + 3).rem_euclid(7)) as usize;

    DateTimeParts {
        year,
        month,
        day,
        hour,
        minute,
        second,
        millis,
        weekday,
    }
}

fn format_time_str(fmt: &str, dt: &DateTimeParts) -> String {
    let hour12 = match dt.hour % 12 {
        0 => 12,
        v => v,
    };
    fmt.replace("HH", &format!("{:02}", dt.hour))
        .replace("hh", &format!("{:02}", hour12))
        .replace("MM", &format!("{:02}", dt.minute))
        .replace("SS", &format!("{:02}", dt.second))
        .replace("mmm", &format!("{:03}", dt.millis))
}

fn format_date_str(fmt: &str, dt: &DateTimeParts) -> String {
    const WD_SHORT: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
    const MON_SHORT: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun",
        "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let wd = WD_SHORT[dt.weekday % 7];
    let mon = MON_SHORT[((dt.month).saturating_sub(1) as usize).min(11)];

    fmt.replace("%a", wd)
        .replace("%b", mon)
        .replace("%d", &format!("{:02}", dt.day))
        .replace("%m", &format!("{:02}", dt.month))
        .replace("%Y", &format!("{:04}", dt.year))
        .replace("%H", &format!("{:02}", dt.hour))
        .replace("%M", &format!("{:02}", dt.minute))
        .replace("%S", &format!("{:02}", dt.second))
}

pub struct Clock {
    pub cfg: ClockConfig,
    cur_color: String,
    pub active: Rgb,
    pub date_c: Rgb,
    pub time_s: String,
    pub date_s: String,

    last_live_read: Instant,
    last_live_mtime: Option<SystemTime>,
}

impl Clock {
    pub fn new(cfg: ClockConfig) -> Self {
        let initial_color = cfg.color.clone();
        let (active, date_c) = get_scheme("snow");
        let mut clock = Self {
            cfg,
            cur_color: String::new(),
            active,
            date_c,
            time_s: String::new(),
            date_s: String::new(),
            last_live_read: Instant::now() - std::time::Duration::from_secs(10),
            last_live_mtime: None,
        };
        clock.set_color(&initial_color);
        clock.tick();
        clock
    }

    pub fn set_color(&mut self, name: &str) {
        self.cfg.color = name.to_string();
        self.cur_color = name.to_string();
        let (a, d) = get_scheme(name);
        self.active = a;
        self.date_c = d;
    }

    pub fn resize(&mut self, _cols: usize, _rows: usize) {}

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
        let Some(sec_start) = raw.find("\"pclock\"") else { return };
        let after_key = &raw[sec_start + 8..];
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
                "interval_ms" => {
                    if let Ok(ms) = val.parse::<u64>() {
                        self.cfg.interval_ms = ms.max(1);
                    }
                }
                "tz" if !val.is_empty() => {
                    self.cfg.tz = val.to_string();
                }
                "fmt" if !val.is_empty() => {
                    self.cfg.fmt = val.to_string();
                }
                "date" => {
                    self.cfg.show_date = parse_bool_flag(val);
                }
                "date_fmt" if !val.is_empty() => {
                    self.cfg.date_fmt = val.to_string();
                }
                "offset" => {
                    if let Ok(off) = val.parse::<i64>() {
                        self.cfg.offset = off;
                    }
                }
                _ => {}
            }
        }
    }

    pub fn tick(&mut self) {
        let dt = current_datetime(&self.cfg.tz, self.cfg.offset);
        self.time_s = format_time_str(&self.cfg.fmt, &dt);
        self.date_s = format_date_str(&self.cfg.date_fmt, &dt);
    }

    pub fn draw(&self, surface: &mut impl Surface) {
        let cols = surface.cols();
        let rows = surface.rows();
        if cols == 0 || rows == 0 {
            return;
        }

        let pw = cols;
        let ph = rows * 2;
        let char_len = self.time_s.chars().count().max(1);

        let u = (pw / char_len / 4)
            .min(ph / 8)
            .min(6)
            .max(1);

        let cw = 3 * u;
        let gap = u;
        let total_w = char_len * (cw + gap);
        let x0 = pw.saturating_sub(total_w) / 2;
        let y0 = ph.saturating_sub(5 * u + 3 * gap) / 2;

        // Строим пиксельную маску высотой ph
        let mut pix: Vec<Option<Rgb>> = vec![None; pw * ph];
        let total_glyph_h = (5 * u).max(1) as f64;
        let accent_top = lerp_rgb(self.active, Rgb { r: 255, g: 255, b: 255 }, 0.35);
        let accent_bot = lerp_rgb(self.active, self.date_c, 0.45);

        for (i, ch) in self.time_s.chars().enumerate() {
            let Some(glyph) = glyph_rows(ch) else {
                continue;
            };
            let gx = x0 + i * (cw + gap);
            for (r, row_str) in glyph.iter().enumerate() {
                for (k, bit) in row_str.chars().enumerate() {
                    if bit != '1' {
                        continue;
                    }
                    let py_base = y0 + r * u;
                    let t_grad = ((r * u) as f64) / total_glyph_h;
                    let cell_col = lerp_rgb(accent_top, accent_bot, t_grad);

                    for dy in 0..u {
                        let py = py_base + dy;
                        if py >= ph {
                            continue;
                        }
                        for dx in 0..u {
                            let px = gx + k * u + dx;
                            if px < pw {
                                pix[py * pw + px] = Some(cell_col);
                            }
                        }
                    }
                }
            }
        }

        let mut buf = [0u8; 4];
        for y in 0..rows {
            let top_y = y * 2;
            let bot_y = y * 2 + 1;
            for x in 0..cols {
                let top_c = pix[top_y * pw + x];
                let bot_c = pix[bot_y * pw + x];
                match (top_c, bot_c) {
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

        if self.cfg.show_date {
            let date_row = ((y0 + 5 * u) / 2 + 2).min(rows.saturating_sub(1));
            let date_cols = self.date_s.chars().count();
            let date_x = cols.saturating_sub(date_cols) / 2;
            surface.put_str(date_x, date_row, &self.date_s, self.date_c);
        }
    }
}