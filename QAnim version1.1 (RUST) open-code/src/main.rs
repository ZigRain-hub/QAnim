mod cava;
mod cmatrix;
mod installer;
mod lava;
mod pclock;
mod pipes;
mod pixel;
mod rain;
mod tree;

pub use cava::{Rgb, Surface};
use cava::{Cava, CavaConfig, GAIN_MAX, GAIN_MIN};
use cmatrix::{Matrix, MatrixConfig};
use lava::{Lava, LavaConfig};
use pclock::{Clock, ClockConfig};
use pipes::{Pipes, PipesConfig};
use pixel::{Pixel, PixelConfig};
use rain::{Rain, RainConfig};
use std::env;
use std::io::{self, Write};
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};
use tree::{AsciiCell, TreeAnim, TreeConfig};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Cell {
    Glyph(char, Option<Rgb>, Option<Rgb>),
    WideCont,
}

fn char_display_width(ch: char) -> usize {
    let cp = ch as u32;
    let is_wide = matches!(
        cp,
        0x1100..=0x115F
            | 0x2E80..=0x303E
            | 0x3040..=0x33FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xAC00..=0xD7AF
            | 0xF900..=0xFAFF
            | 0xFE10..=0xFE19
            | 0xFE30..=0xFE6F
            | 0xFF01..=0xFF60
            | 0xFFE0..=0xFFE6
            | 0x20000..=0x2FFFF
    );
    if is_wide { 2 } else { 1 }
}

struct TermSurface {
    rows: usize,
    cols: usize,
    cells: Vec<Cell>,
    force_black_bg: bool,
}

impl TermSurface {
    fn new(cols: usize, rows: usize) -> Self {
        let cols = cols.max(1);
        let rows = rows.max(1);
        Self {
            rows,
            cols,
            cells: vec![Cell::Glyph(' ', None, None); cols * rows],
            force_black_bg: false,
        }
    }

    fn resize(&mut self, cols: usize, rows: usize) {
        let cols = cols.max(1);
        let rows = rows.max(1);
        if cols != self.cols || rows != self.rows {
            self.cols = cols;
            self.rows = rows;
            self.cells = vec![Cell::Glyph(' ', None, None); cols * rows];
        }
    }

    fn clear(&mut self) {
        self.cells.fill(Cell::Glyph(' ', None, None));
    }

    fn put_styled(&mut self, x: usize, y: usize, ch: char, fg: Option<Rgb>, bg: Option<Rgb>) {
        if y >= self.rows || x >= self.cols {
            return;
        }
        self.cells[y * self.cols + x] = Cell::Glyph(ch, fg, bg);
    }

    fn render_ansi(&self, out: &mut impl Write) -> io::Result<()> {
        if self.force_black_bg {
            write!(out, "\x1b[?25l\x1b[48;2;0;0;0m\x1b[H")?;
        } else {
            write!(out, "\x1b[?25l\x1b[H")?;
        }

        let mut last_fg: Option<Rgb> = None;
        let mut last_bg: Option<Rgb> = if self.force_black_bg {
            Some(Rgb::new(0, 0, 0))
        } else {
            None
        };

        for y in 0..self.rows {
            for x in 0..self.cols {
                match self.cells[y * self.cols + x] {
                    Cell::WideCont => {}
                    Cell::Glyph(ch, fg, bg) => {
                        if fg != last_fg {
                            match fg {
                                Some(c) => write!(out, "\x1b[38;2;{};{};{}m", c.r, c.g, c.b)?,
                                None => write!(out, "\x1b[39m")?,
                            }
                            last_fg = fg;
                        }
                        let effective_bg = bg.or(if self.force_black_bg {
                            Some(Rgb::new(0, 0, 0))
                        } else {
                            None
                        });
                        if effective_bg != last_bg {
                            match effective_bg {
                                Some(c) => write!(out, "\x1b[48;2;{};{};{}m", c.r, c.g, c.b)?,
                                None => write!(out, "\x1b[49m")?,
                            }
                            last_bg = effective_bg;
                        }
                        write!(out, "{ch}")?;
                    }
                }
            }
            if y + 1 < self.rows {
                write!(out, "\r\n")?;
            }
        }
        write!(out, "\x1b[0m")?;
        out.flush()
    }
}

impl Surface for TermSurface {
    fn rows(&self) -> usize {
        self.rows
    }

    fn cols(&self) -> usize {
        self.cols
    }

    fn put_str(&mut self, x: usize, y: usize, text: &str, fg: Rgb) {
        if y >= self.rows || x >= self.cols {
            return;
        }
        let row_offset = y * self.cols;
        let mut cx = x;

        for ch in text.chars() {
            let w = char_display_width(ch);
            if cx + w > self.cols {
                break;
            }
            if cx > 0 && self.cells[row_offset + cx] == Cell::WideCont {
                self.cells[row_offset + cx - 1] = Cell::Glyph(' ', None, None);
            }
            if cx + 1 < self.cols && self.cells[row_offset + cx + 1] == Cell::WideCont {
                self.cells[row_offset + cx + 1] = Cell::Glyph(' ', None, None);
            }

            self.cells[row_offset + cx] = Cell::Glyph(ch, Some(fg), None);
            if w == 2 {
                if cx + 2 < self.cols && self.cells[row_offset + cx + 2] == Cell::WideCont {
                    self.cells[row_offset + cx + 2] = Cell::Glyph(' ', None, None);
                }
                self.cells[row_offset + cx + 1] = Cell::WideCont;
            }
            cx += w;
        }
    }
}

#[cfg(windows)]
fn get_term_size() -> (usize, usize) {
    use std::mem::zeroed;
    #[repr(C)]
    struct Coord {
        x: i16,
        y: i16,
    }
    #[repr(C)]
    struct SmallRect {
        left: i16,
        top: i16,
        right: i16,
        bottom: i16,
    }
    #[repr(C)]
    struct ConsoleScreenBufferInfo {
        dw_size: Coord,
        dw_cursor_position: Coord,
        w_attributes: u16,
        sr_window: SmallRect,
        dw_maximum_window_size: Coord,
    }
    extern "system" {
        fn GetStdHandle(n_std_handle: u32) -> isize;
        fn GetConsoleScreenBufferInfo(
            h_console_output: isize,
            lp_console_screen_buffer_info: *mut ConsoleScreenBufferInfo,
        ) -> i32;
    }

    const STD_OUTPUT_HANDLE: u32 = (-11_i32) as u32;
    unsafe {
        let handle = GetStdHandle(STD_OUTPUT_HANDLE);
        let mut info: ConsoleScreenBufferInfo = zeroed();
        if GetConsoleScreenBufferInfo(handle, &mut info) != 0 {
            let cols = (info.sr_window.right - info.sr_window.left + 1).max(20) as usize;
            let rows = (info.sr_window.bottom - info.sr_window.top + 1).max(6) as usize;
            return (cols, rows);
        }
    }
    (100, 30)
}

#[cfg(not(windows))]
fn get_term_size() -> (usize, usize) {
    (100, 30)
}

struct TreeTerm {
    anim: TreeAnim,
    grid: Vec<AsciiCell>,
    last: Instant,
}

impl TreeTerm {
    fn new(cfg: TreeConfig) -> Self {
        Self {
            anim: TreeAnim::new(cfg),
            grid: Vec::new(),
            last: Instant::now(),
        }
    }

    fn interval_ms(&self) -> u64 {
        self.anim.interval_ms()
    }

    fn step_and_draw(&mut self, surface: &mut TermSurface) {
        let now = Instant::now();
        let dt = (now - self.last).as_secs_f64();
        self.last = now;

        self.anim.tick_dt(dt);

        let cols = surface.cols();
        let rows = surface.rows();
        let total = cols * rows;
        if self.grid.len() != total {
            self.grid.resize(
                total,
                AsciiCell {
                    ch: ' ',
                    fg: None,
                    bg: Some((0, 0, 0)),
                },
            );
        }

        self.anim.render_for_term(cols, rows, &mut self.grid);

        for y in 0..rows {
            for x in 0..cols {
                let cell = self.grid[y * cols + x];
                surface.put_styled(
                    x,
                    y,
                    cell.ch,
                    cell.fg.map(|c| Rgb::new(c.0, c.1, c.2)),
                    cell.bg.map(|c| Rgb::new(c.0, c.1, c.2)),
                );
            }
        }
    }
}

enum AppMode {
    Cava(Cava),
    CMatrix(Matrix),
    Lava(Lava),
    PClock(Clock),
    Pipes(Pipes),
    Pixel(Pixel),
    Rain(Rain),
    Tree(TreeTerm),
}

impl AppMode {
    fn interval_ms(&self) -> u64 {
        match self {
            AppMode::Cava(c) => c.cfg.interval_ms,
            AppMode::CMatrix(m) => m.cfg.interval_ms,
            AppMode::Lava(l) => l.cfg.interval_ms,
            AppMode::PClock(p) => p.cfg.interval_ms,
            AppMode::Pipes(pi) => pi.cfg.interval_ms,
            AppMode::Pixel(px) => px.cfg.interval_ms,
            AppMode::Rain(rn) => rn.cfg.interval_ms,
            AppMode::Tree(tr) => tr.interval_ms(),
        }
    }

    fn frame(&mut self, surface: &mut TermSurface, live_cfg: &PathBuf) {
        surface.force_black_bg = matches!(self, AppMode::Tree(_));
        match self {
            AppMode::Cava(c) => {
                c.poll_live_config(live_cfg);
                c.tick();
                c.draw(surface);
            }
            AppMode::CMatrix(m) => {
                m.resize(surface.cols(), surface.rows());
                m.poll_live_config(live_cfg);
                m.tick();
                m.draw(surface);
            }
            AppMode::Lava(l) => {
                l.poll_live_config(live_cfg);
                l.tick();
                l.draw(surface);
            }
            AppMode::PClock(p) => {
                p.resize(surface.cols(), surface.rows());
                p.poll_live_config(live_cfg);
                p.tick();
                p.draw(surface);
            }
            AppMode::Pipes(pi) => {
                pi.resize(surface.cols(), surface.rows());
                pi.poll_live_config(live_cfg);
                pi.tick();
                pi.draw(surface);
            }
            AppMode::Pixel(px) => {
                px.resize(surface.cols(), surface.rows());
                px.poll_live_config(live_cfg);
                px.tick();
                px.draw(surface);
            }
            AppMode::Rain(rn) => {
                rn.resize(surface.cols(), surface.rows());
                rn.poll_live_config(live_cfg);
                rn.tick();
                rn.draw(surface);
            }
            AppMode::Tree(tr) => {
                tr.step_and_draw(surface);
            }
        }
    }
}

fn match_mode_name(v: &str) -> Option<&'static str> {
    if v.eq_ignore_ascii_case("cmatrix") {
        Some("cmatrix")
    } else if v.eq_ignore_ascii_case("lava") {
        Some("lava")
    } else if v.eq_ignore_ascii_case("pclock") {
        Some("pclock")
    } else if v.eq_ignore_ascii_case("pipes") {
        Some("pipes")
    } else if v.eq_ignore_ascii_case("pixel") {
        Some("pixel")
    } else if v.eq_ignore_ascii_case("rain") {
        Some("rain")
    } else if v.eq_ignore_ascii_case("tree") {
        Some("tree")
    } else {
        None
    }
}

fn detect_mode(raw_args: &[String]) -> &'static str {
    for (i, a) in raw_args.iter().enumerate() {
        if let Some(m) = match_mode_name(a) {
            return m;
        }
        if a == "--mode" {
            if let Some(v) = raw_args.get(i + 1) {
                if let Some(m) = match_mode_name(v) {
                    return m;
                }
            }
        }
    }
    "cava"
}

fn parse_bool_arg(val: &str) -> bool {
    !matches!(val.trim().to_ascii_lowercase().as_str(), "0" | "false" | "no" | "")
}

fn parse_args() -> AppMode {
    let raw_args: Vec<String> = env::args().skip(1).collect();
    match detect_mode(&raw_args) {
        "tree" => {
            let mut cfg = TreeConfig::default();
            let mut args = raw_args.into_iter();
            while let Some(arg) = args.next() {
                match arg.as_str() {
                    "--mode" => {
                        let _ = args.next();
                    }
                    "--fps" => {
                        if let Some(v) = args.next().and_then(|s| s.parse::<u32>().ok()) {
                            cfg.fps = v.clamp(1, 240);
                        }
                    }
                    "--speed" | "-s" => {
                        if let Some(v) = args.next().and_then(|s| s.parse::<f64>().ok()) {
                            cfg.speed = v.clamp(0.05, 8.0);
                        }
                    }
                    "--snow" => {
                        if let Some(v) = args.next().and_then(|s| s.parse::<usize>().ok()) {
                            cfg.snow_count = v.clamp(0, 3000);
                        }
                    }
                    _ => {}
                }
            }
            AppMode::Tree(TreeTerm::new(cfg))
        }
        "cmatrix" => {
            let mut cfg = MatrixConfig::default();
            let mut args = raw_args.into_iter();
            while let Some(arg) = args.next() {
                match arg.as_str() {
                    "--mode" => {
                        let _ = args.next();
                    }
                    "--color" | "-c" => {
                        if let Some(v) = args.next() {
                            cfg.color = v;
                        }
                    }
                    "--fps" => {
                        if let Some(v) = args.next().and_then(|s| s.parse::<u64>().ok()) {
                            cfg.interval_ms = (1000 / v.max(1)).max(1);
                        }
                    }
                    "--speed" | "-s" => {
                        if let Some(v) = args.next().and_then(|s| s.parse::<f64>().ok()) {
                            cfg.speed = v.max(0.05);
                        }
                    }
                    "--density" | "-d" => {
                        if let Some(v) = args.next().and_then(|s| s.parse::<f64>().ok()) {
                            cfg.density = v.max(0.05);
                        }
                    }
                    other if !other.starts_with('-') && !other.eq_ignore_ascii_case("cmatrix") => {
                        cfg.color = other.to_string();
                    }
                    _ => {}
                }
            }
            AppMode::CMatrix(Matrix::new(cfg))
        }
        "lava" => {
            let mut cfg = LavaConfig::default();
            let mut args = raw_args.into_iter();
            while let Some(arg) = args.next() {
                match arg.as_str() {
                    "--mode" => {
                        let _ = args.next();
                    }
                    "--color" | "-c" => {
                        if let Some(v) = args.next() {
                            cfg.color = v;
                        }
                    }
                    "--fps" => {
                        if let Some(v) = args.next().and_then(|s| s.parse::<u64>().ok()) {
                            cfg.interval_ms = (1000 / v.max(1)).max(1);
                        }
                    }
                    "--speed" | "-s" => {
                        if let Some(v) = args.next().and_then(|s| s.parse::<f64>().ok()) {
                            cfg.speed = v;
                        }
                    }
                    "--blobs" | "-b" => {
                        if let Some(v) = args.next().and_then(|s| s.parse::<usize>().ok()) {
                            cfg.blobs = v.clamp(1, lava::MAX_CONFIG_BLOBS);
                        }
                    }
                    "--heat" => {
                        if let Some(v) = args.next().and_then(|s| s.parse::<f64>().ok()) {
                            cfg.heat = v;
                        }
                    }
                    other if !other.starts_with('-') && !other.eq_ignore_ascii_case("lava") => {
                        cfg.color = other.to_string();
                    }
                    _ => {}
                }
            }
            AppMode::Lava(Lava::new(cfg))
        }
        "pclock" => {
            let mut cfg = ClockConfig::default();
            let mut args = raw_args.into_iter();
            while let Some(arg) = args.next() {
                match arg.as_str() {
                    "--mode" => {
                        let _ = args.next();
                    }
                    "--color" | "-c" => {
                        if let Some(v) = args.next() {
                            cfg.color = v;
                        }
                    }
                    "--fps" => {
                        if let Some(v) = args.next().and_then(|s| s.parse::<u64>().ok()) {
                            cfg.interval_ms = (1000 / v.max(1)).max(1);
                        }
                    }
                    "--tz" => {
                        if let Some(v) = args.next() {
                            cfg.tz = v;
                        }
                    }
                    "--fmt" => {
                        if let Some(v) = args.next() {
                            cfg.fmt = v;
                        }
                    }
                    "--date" => {
                        if let Some(v) = args.next() {
                            cfg.show_date = parse_bool_arg(&v);
                        }
                    }
                    "--offset" => {
                        if let Some(v) = args.next().and_then(|s| s.parse::<i64>().ok()) {
                            cfg.offset = v;
                        }
                    }
                    other if !other.starts_with('-') && !other.eq_ignore_ascii_case("pclock") => {
                        cfg.color = other.to_string();
                    }
                    _ => {}
                }
            }
            AppMode::PClock(Clock::new(cfg))
        }
        "pipes" => {
            let mut cfg = PipesConfig::default();
            let mut args = raw_args.into_iter();
            while let Some(arg) = args.next() {
                match arg.as_str() {
                    "--mode" => {
                        let _ = args.next();
                    }
                    "--color" | "-c" => {
                        if let Some(v) = args.next() {
                            cfg.color = v;
                        }
                    }
                    "--fps" => {
                        if let Some(v) = args.next().and_then(|s| s.parse::<u64>().ok()) {
                            cfg.interval_ms = (1000 / v.max(1)).max(1);
                        }
                    }
                    "--speed" | "-s" => {
                        if let Some(v) = args.next().and_then(|s| s.parse::<f64>().ok()) {
                            cfg.speed = v.clamp(0.05, 8.0);
                        }
                    }
                    "--count" => {
                        if let Some(v) = args.next().and_then(|s| s.parse::<usize>().ok()) {
                            cfg.count = v.clamp(1, pipes::MAX_PIPES);
                        }
                    }
                    "--length" => {
                        if let Some(v) = args.next().and_then(|s| s.parse::<usize>().ok()) {
                            cfg.length = v.clamp(5, 250);
                        }
                    }
                    other if !other.starts_with('-') && !other.eq_ignore_ascii_case("pipes") => {
                        cfg.color = other.to_string();
                    }
                    _ => {}
                }
            }
            AppMode::Pipes(Pipes::new(cfg))
        }
        "pixel" => {
            let mut cfg = PixelConfig::default();
            let mut args = raw_args.into_iter();
            while let Some(arg) = args.next() {
                match arg.as_str() {
                    "--mode" => {
                        let _ = args.next();
                    }
                    "--color" | "-c" => {
                        if let Some(v) = args.next() {
                            cfg.color = v;
                        }
                    }
                    "--fps" => {
                        if let Some(v) = args.next().and_then(|s| s.parse::<u64>().ok()) {
                            cfg.interval_ms = (1000 / v.max(1)).max(1);
                        }
                    }
                    "--speed" | "-s" => {
                        if let Some(v) = args.next().and_then(|s| s.parse::<f64>().ok()) {
                            cfg.speed = v.clamp(0.05, 8.0);
                        }
                    }
                    "--scale" => {
                        if let Some(v) = args.next().and_then(|s| s.parse::<usize>().ok()) {
                            cfg.scale = v.clamp(4, 80);
                        }
                    }
                    other if !other.starts_with('-') && !other.eq_ignore_ascii_case("pixel") => {
                        cfg.color = other.to_string();
                    }
                    _ => {}
                }
            }
            AppMode::Pixel(Pixel::new(cfg))
        }
        "rain" => {
            let mut cfg = RainConfig::default();
            let mut args = raw_args.into_iter();
            while let Some(arg) = args.next() {
                match arg.as_str() {
                    "--mode" => {
                        let _ = args.next();
                    }
                    "--color" | "-c" => {
                        if let Some(v) = args.next() {
                            cfg.color = v;
                        }
                    }
                    "--fps" => {
                        if let Some(v) = args.next().and_then(|s| s.parse::<u64>().ok()) {
                            cfg.interval_ms = (1000 / v.max(1)).max(1);
                        }
                    }
                    "--speed" | "-s" => {
                        if let Some(v) = args.next().and_then(|s| s.parse::<f64>().ok()) {
                            cfg.speed = v.clamp(0.05, 8.0);
                        }
                    }
                    "--density" | "-d" => {
                        if let Some(v) = args.next().and_then(|s| s.parse::<f64>().ok()) {
                            cfg.density = v.clamp(0.05, 8.0);
                        }
                    }
                    other if !other.starts_with('-') && !other.eq_ignore_ascii_case("rain") => {
                        cfg.color = other.to_string();
                    }
                    _ => {}
                }
            }
            AppMode::Rain(Rain::new(cfg))
        }
        _ => {
            let mut cfg = CavaConfig::default();
            let mut args = raw_args.into_iter();
            while let Some(arg) = args.next() {
                match arg.as_str() {
                    "--mode" => {
                        let _ = args.next();
                    }
                    "--color" | "-c" => {
                        if let Some(v) = args.next() {
                            cfg.color = v;
                        }
                    }
                    "--bars" | "-b" => {
                        if let Some(v) = args.next().and_then(|s| s.parse::<usize>().ok()) {
                            cfg.bars = v.clamp(4, 512);
                        }
                    }
                    "--gain" | "-g" => {
                        if let Some(v) = args.next().and_then(|s| s.parse::<f32>().ok()) {
                            cfg.gain = v.clamp(GAIN_MIN, GAIN_MAX);
                        }
                    }
                    "--fps" => {
                        if let Some(v) = args.next().and_then(|s| s.parse::<u64>().ok()) {
                            cfg.interval_ms = (1000 / v.max(1)).max(1);
                        }
                    }
                    "--source" => {
                        if let Some(v) = args.next() {
                            cfg.source = v;
                        }
                    }
                    "--no-mirror" => cfg.mirror = false,
                    "--no-autosens" => cfg.autosens = false,
                    other if !other.starts_with('-') && !other.eq_ignore_ascii_case("cava") => {
                        cfg.color = other.to_string();
                    }
                    _ => {}
                }
            }
            AppMode::Cava(Cava::new(cfg))
        }
    }
}

fn live_config_path() -> PathBuf {
    if let Some(appdata) = env::var_os("APPDATA") {
        let dir = PathBuf::from(appdata).join("QAnim");
        let _ = std::fs::create_dir_all(&dir);
        return dir.join("live_config.json");
    }
    PathBuf::from("live_config.json")
}

fn main() -> io::Result<()> {
    if env::args().any(|a| a.eq_ignore_ascii_case("--install") || a.eq_ignore_ascii_case("install")) {
        return installer::run_installer();
    }

    let mut app = parse_args();
    let live_cfg_path = live_config_path();

    let (cols, rows) = get_term_size();
    let mut surface = TermSurface::new(cols, rows);

    let stdout = io::stdout();
    let mut out = io::BufWriter::new(stdout.lock());
    write!(out, "\x1b[2J\x1b[H")?;
    out.flush()?;

    loop {
        let start = Instant::now();
        let (cols, rows) = get_term_size();
        surface.resize(cols, rows);
        surface.clear();

        app.frame(&mut surface, &live_cfg_path);
        surface.render_ansi(&mut out)?;

        let frame_delay = Duration::from_millis(app.interval_ms());
        let elapsed = start.elapsed();
        if elapsed < frame_delay {
            thread::sleep(frame_delay - elapsed);
        }
    }
}