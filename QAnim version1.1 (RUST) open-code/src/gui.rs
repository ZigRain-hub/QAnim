#![windows_subsystem = "windows"]
#![allow(dead_code)]

// QAnim — панель управления.
// Интерфейс целиком рисуется программно (сглаженные фигуры в DIB-буфере),
// анимации идут от одного таймера, который работает только пока что-то движется.
// Нативным остаётся только поле часового пояса (EDIT), перекрашенное под тему.

use std::collections::VecDeque;
use std::env;
use std::fs;
use std::mem::{size_of, zeroed};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

// ───────────────────────── FFI, которых нет в включённых features ─────────────────────────

#[repr(C)]
struct TrackMouse {
    cb_size: u32,
    flags: u32,
    hwnd: HWND,
    hover_time: u32,
}

#[repr(C)]
struct SysTime {
    year: u16,
    month: u16,
    dow: u16,
    day: u16,
    hour: u16,
    min: u16,
    sec: u16,
    ms: u16,
}

#[link(name = "user32")]
extern "system" {
    fn SetCapture(hwnd: HWND) -> HWND;
    fn ReleaseCapture() -> i32;
    fn SetFocus(hwnd: HWND) -> HWND;
    fn TrackMouseEvent(t: *mut TrackMouse) -> i32;
    fn SetProcessDPIAware() -> i32;
}

#[link(name = "dwmapi")]
extern "system" {
    fn DwmSetWindowAttribute(
        hwnd: HWND,
        attr: u32,
        value: *const core::ffi::c_void,
        size: u32,
    ) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetLocalTime(t: *mut SysTime);
}

// ───────────────────────── данные режимов и шрифтов ─────────────────────────

const VISUALS: &[&str] = &["cava", "rain", "cmatrix", "lava", "pipes", "pixel", "pclock", "tree"];

const COLORS: &[&str] = &[
    "white", "gray", "red", "orange", "gold", "yellow", "green", "mint", "cyan", "ice", "blue",
    "purple", "neon", "pink", "matrix", "fire", "sunset", "ocean", "rainbow", "cyberpunk",
    "toxic", "blood",
];

const CAVA_COLORS: &[&str] = &[
    "fire", "hypr", "catppuccin", "lavender", "nord", "ice", "emerald", "matrix", "red", "orange",
    "yellow",
];

const CLOCK_COLORS: &[&str] = &[
    "snow", "fire", "purple", "green", "blue", "white", "red", "gold", "cyan", "matrix",
];

/// (значение для конфига, подпись)
const SOURCES: &[(&str, &str)] = &[("loopback", "Loopback"), ("mic", "Микрофон")];

struct FontPreset {
    label: &'static str,
    ui: &'static str,
    mono: &'static str,
}

const FONT_PRESETS: &[FontPreset] = &[
    FontPreset { label: "Tahoma", ui: "Tahoma", mono: "Consolas" },
    FontPreset { label: "Trebuchet", ui: "Trebuchet MS", mono: "Consolas" },
    FontPreset { label: "Segoe UI", ui: "Segoe UI", mono: "Consolas" },
    FontPreset { label: "Consolas", ui: "Consolas", mono: "Lucida Console" },
];

const DEFAULT_FONT: usize = 0;

fn palette(mode: &str) -> &'static [&'static str] {
    match mode {
        "pclock" => CLOCK_COLORS,
        "cava" => CAVA_COLORS,
        "tree" => &[],
        _ => COLORS,
    }
}

fn title_of(mode: &str) -> &'static str {
    match mode {
        "cava" => "Cava",
        "rain" => "Rain",
        "cmatrix" => "CMatrix",
        "lava" => "Lava",
        "pipes" => "Pipes",
        "pixel" => "Pixel",
        "pclock" => "PClock",
        "tree" => "NewYear",
        _ => "QAnim",
    }
}


#[derive(Clone, Copy, PartialEq)]
enum Param {
    Fps,
    Bars,
    Gain,
    Speed,
    Density,
    Blobs,
    Heat,
    Count,
    Length,
    Scale,
}

#[derive(Clone, Copy)]
struct Def {
    p: Param,
    label: &'static str,
    min: f64,
    max: f64,
    step: f64,
    dec: usize,
}

const fn def(p: Param, label: &'static str, min: f64, max: f64, step: f64, dec: usize) -> Def {
    Def { p, label, min, max, step, dec }
}

fn defs_for(mode: &str) -> Vec<Def> {
    let mut v = vec![def(Param::Fps, "Кадров в секунду", 5.0, 120.0, 1.0, 0)];
    match mode {
        "cava" => {
            v.push(def(Param::Bars, "Столбики", 4.0, 128.0, 1.0, 0));
            v.push(def(Param::Gain, "Усиление", 0.1, 5.0, 0.1, 1));
        }
        "rain" | "cmatrix" => {
            v.push(def(Param::Speed, "Скорость", 0.1, 5.0, 0.1, 1));
            v.push(def(Param::Density, "Плотность", 0.1, 4.0, 0.1, 1));
        }
        "tree" => {
            v.push(def(Param::Speed, "Скорость", 0.1, 5.0, 0.1, 1));
        }
        "lava" => {
            v.push(def(Param::Speed, "Скорость", 0.1, 5.0, 0.1, 1));
            v.push(def(Param::Blobs, "Капли", 1.0, 20.0, 1.0, 0));
            v.push(def(Param::Heat, "Нагрев", 0.1, 3.0, 0.1, 1));
        }
        "pipes" => {
            v.push(def(Param::Speed, "Скорость", 0.1, 5.0, 0.1, 1));
            v.push(def(Param::Count, "Трубы", 1.0, 15.0, 1.0, 0));
            v.push(def(Param::Length, "Длина", 5.0, 250.0, 1.0, 0));
        }
        "pixel" => {
            v.push(def(Param::Speed, "Скорость", 0.1, 5.0, 0.1, 1));
            v.push(def(Param::Scale, "Масштаб", 4.0, 80.0, 1.0, 0));
        }
        _ => {}
    }
    v
}

#[derive(Clone, Debug, PartialEq)]
struct ModeCfg {
    color: String,
    fps: u32,
    speed: f64,
    density: f64,
    gain: f64,
    bars: usize,
    source: String,
    blobs: usize,
    heat: f64,
    count: usize,
    length: usize,
    scale: usize,
    tz: String,
    fmt: String,
}

impl ModeCfg {
    fn for_mode(mode: &str) -> Self {
        let (color, fps) = match mode {
            "cava" => ("fire", 60),
            "cmatrix" => ("matrix", 30),
            "pclock" => ("snow", 10),
            _ => ("cyan", 30),
        };
        Self {
            color: color.into(),
            fps,
            speed: 1.0,
            density: 1.0,
            gain: 1.0,
            bars: 32,
            source: "loopback".into(),
            blobs: 6,
            heat: 1.0,
            count: 3,
            length: 40,
            scale: 20,
            tz: "Europe/Moscow".into(),
            fmt: "HH:MM:SS".into(),
        }
    }

    fn get(&self, p: Param) -> f64 {
        match p {
            Param::Fps => self.fps as f64,
            Param::Bars => self.bars as f64,
            Param::Gain => self.gain,
            Param::Speed => self.speed,
            Param::Density => self.density,
            Param::Blobs => self.blobs as f64,
            Param::Heat => self.heat,
            Param::Count => self.count as f64,
            Param::Length => self.length as f64,
            Param::Scale => self.scale as f64,
        }
    }

    fn set(&mut self, p: Param, v: f64) {
        match p {
            Param::Fps => self.fps = v.round().clamp(1.0, 1000.0) as u32,
            Param::Bars => self.bars = v.round().max(1.0) as usize,
            Param::Gain => self.gain = v,
            Param::Speed => self.speed = v,
            Param::Density => self.density = v,
            Param::Blobs => self.blobs = v.round().max(1.0) as usize,
            Param::Heat => self.heat = v,
            Param::Count => self.count = v.round().max(1.0) as usize,
            Param::Length => self.length = v.round().max(1.0) as usize,
            Param::Scale => self.scale = v.round().max(1.0) as usize,
        }
    }
}

struct ModeSlot {
    name: String,
    cfg: ModeCfg,
    child: Option<Child>,
    logs: VecDeque<String>,
}

impl ModeSlot {
    fn new(name: &str) -> Self {
        Self {
            name: name.to_string(),
            cfg: ModeCfg::for_mode(name),
            child: None,
            logs: VecDeque::with_capacity(50),
        }
    }

    fn log(&mut self, text: impl Into<String>) {
        let msg = text.into();
        if self.logs.back().is_some_and(|prev| prev.get(11..) == Some(msg.as_str())) {
            return;
        }
        let t = unsafe {
            let mut t: SysTime = zeroed();
            GetLocalTime(&mut t);
            t
        };
        let line = format!("[{:02}:{:02}:{:02}] {}", t.hour, t.min, t.sec, msg);
        if self.logs.len() >= 50 {
            self.logs.pop_front();
        }
        self.logs.push_back(line);
    }

    fn poll_running(&mut self) -> bool {
        if let Some(ch) = self.child.as_mut() {
            match ch.try_wait() {
                Ok(Some(st)) => {
                    self.child = None;
                    match st.code() {
                        Some(c) => self.log(format!("Процесс завершился (код {c})")),
                        None => self.log("Процесс завершился"),
                    }
                    false
                }
                Ok(None) => true,
                Err(_) => {
                    self.child = None;
                    false
                }
            }
        } else {
            false
        }
    }

    fn stop_proc(&mut self) {
        if let Some(mut ch) = self.child.take() {
            let _ = ch.kill();
            let _ = ch.wait();
            self.log("Остановлено");
        }
    }
}

// ───────────────────────── цвета и темы ─────────────────────────

type Col = (u8, u8, u8);

/// Закатный градиент: малиново-розовый -> оранжевый -> янтарь
const SUN: [Col; 3] = [(222, 58, 116), (244, 100, 64), (252, 158, 50)];
const SUN_MID: Col = (244, 100, 64);
const WHITE: Col = (255, 255, 255);

#[derive(Clone, Copy)]
struct Theme {
    bg: Col,
    rail: Col,
    line: Col,
    surface: Col,
    surface_hi: Col,
    text: Col,
    muted: Col,
    dim: Col,
    tick_off: Col,
}

const THEME_NAMES: [&str; 4] = ["Светлая", "Серая", "Тёмная", "Чёрная"];

const THEMES: [Theme; 4] = [
    Theme {
        bg: (246, 246, 248),
        rail: (236, 237, 240),
        line: (221, 222, 228),
        surface: (255, 255, 255),
        surface_hi: (238, 239, 243),
        text: (24, 24, 28),
        muted: (98, 100, 110),
        dim: (150, 152, 162),
        tick_off: (212, 213, 220),
    },
    Theme {
        bg: (49, 51, 56),
        rail: (43, 45, 49),
        line: (66, 68, 75),
        surface: (56, 58, 64),
        surface_hi: (68, 70, 77),
        text: (242, 243, 245),
        muted: (181, 186, 193),
        dim: (128, 133, 141),
        tick_off: (80, 82, 90),
    },
    Theme {
        bg: (30, 31, 35),
        rail: (22, 23, 26),
        line: (46, 47, 53),
        surface: (38, 39, 44),
        surface_hi: (50, 51, 57),
        text: (236, 237, 240),
        muted: (148, 150, 160),
        dim: (96, 98, 108),
        tick_off: (58, 59, 66),
    },
    Theme {
        bg: (8, 8, 9),
        rail: (0, 0, 0),
        line: (30, 30, 33),
        surface: (18, 18, 20),
        surface_hi: (31, 31, 35),
        text: (240, 240, 242),
        muted: (140, 140, 148),
        dim: (88, 88, 96),
        tick_off: (42, 42, 46),
    },
];

const DEFAULT_THEME: usize = 2;

fn lerp_f(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn lerp_col(a: Col, b: Col, t: f32) -> Col {
    let t = t.clamp(0.0, 1.0);
    let f = |x: u8, y: u8| (lerp_f(x as f32, y as f32, t) + 0.5).clamp(0.0, 255.0) as u8;
    (f(a.0, b.0), f(a.1, b.1), f(a.2, b.2))
}

fn lerp_theme(a: &Theme, b: &Theme, t: f32) -> Theme {
    Theme {
        bg: lerp_col(a.bg, b.bg, t),
        rail: lerp_col(a.rail, b.rail, t),
        line: lerp_col(a.line, b.line, t),
        surface: lerp_col(a.surface, b.surface, t),
        surface_hi: lerp_col(a.surface_hi, b.surface_hi, t),
        text: lerp_col(a.text, b.text, t),
        muted: lerp_col(a.muted, b.muted, t),
        dim: lerp_col(a.dim, b.dim, t),
        tick_off: lerp_col(a.tick_off, b.tick_off, t),
    }
}

fn grad(c: &[Col; 3], t: f32) -> Col {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 {
        lerp_col(c[0], c[1], t * 2.0)
    } else {
        lerp_col(c[1], c[2], (t - 0.5) * 2.0)
    }
}

fn sunset(t: f32) -> Col {
    grad(&SUN, t)
}

fn ease(t: f32) -> f32 {
    let u = 1.0 - t.clamp(0.0, 1.0);
    1.0 - u * u * u
}

fn is_dark(c: Col) -> bool {
    (c.0 as u32 * 3 + c.1 as u32 * 6 + c.2 as u32) / 10 < 128
}

fn swatch(name: &str) -> [Col; 3] {
    let s = |c: Col| [c, c, c];
    match name {
        "white" => s((238, 238, 240)),
        "gray" => s((140, 142, 150)),
        "red" => s((226, 60, 60)),
        "orange" => s((244, 140, 40)),
        "gold" => s((230, 182, 46)),
        "yellow" => s((248, 224, 70)),
        "green" => s((64, 186, 92)),
        "mint" => s((120, 228, 190)),
        "cyan" => s((56, 208, 230)),
        "ice" => s((170, 224, 250)),
        "blue" => s((66, 118, 240)),
        "purple" => s((148, 88, 228)),
        "pink" => s((244, 120, 180)),
        "neon" => [(255, 60, 200), (150, 80, 255), (40, 240, 230)],
        "matrix" => s((30, 210, 80)),
        "fire" => [(255, 60, 20), (255, 140, 30), (255, 214, 70)],
        "sunset" => SUN,
        "ocean" => [(20, 80, 196), (30, 160, 220), (120, 228, 230)],
        "rainbow" => [(236, 64, 64), (80, 200, 100), (70, 120, 240)],
        "cyberpunk" => [(255, 40, 160), (130, 70, 255), (0, 220, 255)],
        "toxic" => s((150, 240, 20)),
        "blood" => s((150, 14, 24)),
        "hypr" => [(51, 204, 255), (40, 230, 200), (0, 255, 153)],
        "catppuccin" => [(203, 166, 247), (245, 194, 231), (137, 180, 250)],
        "lavender" => s((180, 190, 254)),
        "nord" => [(136, 192, 208), (110, 160, 190), (94, 129, 172)],
        "emerald" => s((16, 185, 129)),
        "snow" => s((236, 244, 252)),
        _ => s((128, 128, 136)),
    }
}

#[inline]
fn cref(c: Col) -> u32 {
    (c.0 as u32) | ((c.1 as u32) << 8) | ((c.2 as u32) << 16)
}

#[inline]
fn pack(c: Col) -> u32 {
    ((c.0 as u32) << 16) | ((c.1 as u32) << 8) | (c.2 as u32)
}

// ───────────────────────── геометрия ─────────────────────────

const W: i32 = 800;
const H: i32 = 560;
const SIDE: i32 = 208;
const PAD: i32 = 36;

const F_UI: usize = 0;
const F_SMALL: usize = 1;
const F_BOLD: usize = 2;
const F_TITLE: usize = 3;
const F_MONO: usize = 4;
const F_ICON: usize = 5;
const F_BIG: usize = 6;
const F_CAP: usize = 7;

const AL_L: u32 = 0;
const AL_C: u32 = 1;
const AL_R: u32 = 2;

const ICON_PLAY: &str = "\u{E768}";
const ICON_STOP: &str = "\u{E71A}";
const ICON_REFRESH: &str = "\u{E72C}";

const IDC_EDIT_TZ: isize = 1012;
const TIMER_POLL: usize = 1;
const TIMER_TZ: usize = 2;
const TIMER_ANIM: usize = 3;

const WM_CTLCOLOREDIT_: u32 = 0x0133;
const WM_MOUSELEAVE_: u32 = 0x02A3;
const EN_SETFOCUS_: u32 = 0x0100;
const EN_KILLFOCUS_: u32 = 0x0200;
const EN_CHANGE_: u32 = 0x0300;

static EDIT_FOCUS: AtomicBool = AtomicBool::new(false);
static FIELD_BRUSH: AtomicIsize = AtomicIsize::new(0);
static FIELD_BG: AtomicU32 = AtomicU32::new(0);
static FIELD_FG: AtomicU32 = AtomicU32::new(0xFFFFFF);

#[derive(Clone, Copy)]
struct Area {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

impl Area {
    fn contains(&self, px: i32, py: i32) -> bool {
        px >= self.x && px < self.x + self.w && py >= self.y && py < self.y + self.h
    }

    fn center(&self) -> (f32, f32) {
        (self.x as f32 + self.w as f32 / 2.0, self.y as f32 + self.h as f32 / 2.0)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Target {
    Tab(usize),
    Play,
    Restart,
    Swatch(usize),
    Source(usize),
    Slider(usize),
    Theme(usize),
    FontCycle,
}

#[derive(Clone, Copy)]
struct Item {
    t: Target,
    a: Area,
}

#[derive(Clone, Copy)]
enum TileKind {
    Slider(usize),
    Source,
    Tz,
}

#[derive(Clone, Copy)]
struct Tile {
    kind: TileKind,
    a: Area,
}

fn pxs(sc: f32, v: i32) -> i32 {
    (v as f32 * sc).round() as i32
}

// ───────────────────────── рисование: сглаженные фигуры + текст ─────────────────────────

enum Shape {
    Fill(Area, Col, f32),
    Round(Area, f32, Col, f32),
    RoundG(Area, f32, [Col; 3], f32),
    Disc(f32, f32, f32, Col, f32),
    DiscG(f32, f32, f32, [Col; 3], f32),
    Ring(f32, f32, f32, f32, Col, f32),
}

struct TextCmd {
    s: String,
    a: Area,
    font: usize,
    c: Col,
    align: u32,
}

struct Painter {
    shapes: Vec<Shape>,
    texts: Vec<TextCmd>,
    alpha: f32,
    dy: i32,
    fade_bg: Col,
}

impl Painter {
    fn new(fade_bg: Col) -> Self {
        Self {
            shapes: Vec::with_capacity(256),
            texts: Vec::with_capacity(96),
            alpha: 1.0,
            dy: 0,
            fade_bg,
        }
    }

    fn shifted(&self, mut a: Area) -> Area {
        a.y += self.dy;
        a
    }

    fn fill(&mut self, a: Area, c: Col) {
        let a = self.shifted(a);
        self.shapes.push(Shape::Fill(a, c, self.alpha));
    }

    fn round(&mut self, a: Area, r: f32, c: Col) {
        let a = self.shifted(a);
        self.shapes.push(Shape::Round(a, r, c, self.alpha));
    }

    fn roundg(&mut self, a: Area, r: f32, cols: [Col; 3]) {
        let a = self.shifted(a);
        self.shapes.push(Shape::RoundG(a, r, cols, self.alpha));
    }

    fn outline(&mut self, a: Area, r: f32, fill: Col, border: Col) {
        self.round(a, r, border);
        self.round(
            Area { x: a.x + 1, y: a.y + 1, w: (a.w - 2).max(0), h: (a.h - 2).max(0) },
            (r - 1.0).max(0.0),
            fill,
        );
    }

    fn disc(&mut self, cx: f32, cy: f32, r: f32, c: Col) {
        self.shapes.push(Shape::Disc(cx, cy + self.dy as f32, r, c, self.alpha));
    }

    fn discg(&mut self, cx: f32, cy: f32, r: f32, cols: [Col; 3]) {
        self.shapes.push(Shape::DiscG(cx, cy + self.dy as f32, r, cols, self.alpha));
    }

    fn ring(&mut self, cx: f32, cy: f32, r: f32, thick: f32, c: Col, al: f32) {
        self.shapes.push(Shape::Ring(cx, cy + self.dy as f32, r, thick, c, al * self.alpha));
    }

    fn text(&mut self, s: &str, a: Area, font: usize, c: Col, align: u32) {
        if self.alpha <= 0.02 {
            return;
        }
        let a = self.shifted(a);
        let c = lerp_col(self.fade_bg, c, self.alpha);
        self.texts.push(TextCmd { s: s.to_string(), a, font, c, align });
    }
}

#[inline]
fn blend(dst: u32, c: Col, a: f32) -> u32 {
    let dr = ((dst >> 16) & 255) as f32;
    let dg = ((dst >> 8) & 255) as f32;
    let db = (dst & 255) as f32;
    let r = dr + (c.0 as f32 - dr) * a;
    let g = dg + (c.1 as f32 - dg) * a;
    let b = db + (c.2 as f32 - db) * a;
    (((r + 0.5) as u32) << 16) | (((g + 0.5) as u32) << 8) | ((b + 0.5) as u32)
}

fn draw_round<F: Fn(f32, f32) -> Col>(
    px: &mut [u32],
    w: i32,
    h: i32,
    a: Area,
    r: f32,
    al: f32,
    col: F,
) {
    if a.w <= 0 || a.h <= 0 || al <= 0.0 {
        return;
    }
    let x0 = (a.x - 1).max(0);
    let y0 = (a.y - 1).max(0);
    let x1 = (a.x + a.w + 1).min(w);
    let y1 = (a.y + a.h + 1).min(h);
    let hw = a.w as f32 / 2.0;
    let hh = a.h as f32 / 2.0;
    let cx = a.x as f32 + hw;
    let cy = a.y as f32 + hh;
    let r = r.min(hw).min(hh).max(0.0);
    for y in y0..y1 {
        let row = (y * w) as usize;
        for x in x0..x1 {
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;
            let qx = (fx - cx).abs() - (hw - r);
            let qy = (fy - cy).abs() - (hh - r);
            let d = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r;
            let cov = (0.5 - d).clamp(0.0, 1.0) * al;
            if cov > 0.002 {
                let i = row + x as usize;
                px[i] = blend(px[i], col(fx, fy), cov);
            }
        }
    }
}

fn draw_disc<F: Fn(f32, f32) -> Col>(
    px: &mut [u32],
    w: i32,
    h: i32,
    cx: f32,
    cy: f32,
    r: f32,
    al: f32,
    col: F,
) {
    if r <= 0.0 || al <= 0.0 {
        return;
    }
    let x0 = ((cx - r - 1.0).floor() as i32).max(0);
    let y0 = ((cy - r - 1.0).floor() as i32).max(0);
    let x1 = ((cx + r + 1.0).ceil() as i32).min(w);
    let y1 = ((cy + r + 1.0).ceil() as i32).min(h);
    for y in y0..y1 {
        let row = (y * w) as usize;
        for x in x0..x1 {
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;
            let d = (fx - cx).hypot(fy - cy) - r;
            let cov = (0.5 - d).clamp(0.0, 1.0) * al;
            if cov > 0.002 {
                let i = row + x as usize;
                px[i] = blend(px[i], col(fx, fy), cov);
            }
        }
    }
}

impl Shape {
    fn render(&self, px: &mut [u32], w: i32, h: i32) {
        match *self {
            Shape::Fill(a, c, al) => {
                let y0 = a.y.max(0);
                let y1 = (a.y + a.h).min(h);
                let x0 = a.x.max(0);
                let x1 = (a.x + a.w).min(w);
                let v = pack(c);
                for y in y0..y1 {
                    let row = (y * w) as usize;
                    for x in x0..x1 {
                        let i = row + x as usize;
                        px[i] = if al >= 0.999 { v } else { blend(px[i], c, al) };
                    }
                }
            }
            Shape::Round(a, r, c, al) => draw_round(px, w, h, a, r, al, |_, _| c),
            Shape::RoundG(a, r, cols, al) => {
                let ax = a.x as f32;
                let aw = (a.w as f32).max(1.0);
                draw_round(px, w, h, a, r, al, |x, _| grad(&cols, (x - ax) / aw));
            }
            Shape::Disc(cx, cy, r, c, al) => draw_disc(px, w, h, cx, cy, r, al, |_, _| c),
            Shape::DiscG(cx, cy, r, cols, al) => {
                let d = (4.0 * r).max(1.0);
                draw_disc(px, w, h, cx, cy, r, al, |x, y| {
                    grad(&cols, ((x - (cx - r)) + (y - (cy - r))) / d)
                });
            }
            Shape::Ring(cx, cy, r, thick, c, al) => {
                if al <= 0.0 {
                    return;
                }
                let x0 = ((cx - r - thick - 1.0).floor() as i32).max(0);
                let y0 = ((cy - r - thick - 1.0).floor() as i32).max(0);
                let x1 = ((cx + r + thick + 1.0).ceil() as i32).min(w);
                let y1 = ((cy + r + thick + 1.0).ceil() as i32).min(h);
                for y in y0..y1 {
                    let row = (y * w) as usize;
                    for x in x0..x1 {
                        let fx = x as f32 + 0.5;
                        let fy = y as f32 + 0.5;
                        let d = ((fx - cx).hypot(fy - cy) - r).abs() - thick / 2.0;
                        let cov = (0.5 - d).clamp(0.0, 1.0) * al;
                        if cov > 0.002 {
                            let i = row + x as usize;
                            px[i] = blend(px[i], c, cov);
                        }
                    }
                }
            }
        }
    }
}

// ───────────────────────── состояние окна ─────────────────────────

struct GuiState {
    hwnd: HWND,
    base_dir: PathBuf,
    appdata_dir: PathBuf,
    live_cfg_path: PathBuf,
    theme_path: PathBuf,
    font_path: PathBuf,
    active_tab: usize,
    slots: Vec<ModeSlot>,

    sc: f32,
    cw: i32,
    ch: i32,
    font_idx: usize,
    fonts: [HFONT; 8],
    mem_dc: HDC,
    dib: HBITMAP,
    old_bmp: HGDIOBJ,
    bits: *mut u32,
    field_brush: HBRUSH,
    edit: HWND,

    // раскладка
    items: Vec<Item>,
    tiles: Vec<Tile>,
    defs: Vec<Def>,
    pal_head: Area,
    field_rc: Option<Area>,
    edit_rc: Option<Area>,

    // ввод
    hover: Option<Target>,
    pressed: Option<Target>,
    drag: Option<usize>,
    tracking: bool,
    mx: i32,

    // тема
    theme_idx: usize,
    theme_from: Theme,
    theme_to: Theme,
    theme_k: f32,

    // анимации
    anim_on: bool,
    hov: Vec<(Target, f32)>,
    press_amt: f32,
    restart_amt: f32,
    ind_y: f32,
    content_t: f32,
    seg_pos: f32,
    ripple: Option<f32>,
}

unsafe fn build_fonts(sc: f32, preset: &FontPreset) -> [HFONT; 8] {
    let fh = |h: i32| -pxs(sc, h);
    [
        make_font(fh(13), FW_NORMAL as i32, preset.ui, false),
        make_font(fh(12), FW_NORMAL as i32, preset.ui, false),
        make_font(fh(13), FW_SEMIBOLD as i32, preset.ui, false),
        make_font(fh(28), FW_SEMIBOLD as i32, preset.ui, false),
        make_font(fh(12), FW_NORMAL as i32, preset.mono, true),
        make_font(fh(20), FW_NORMAL as i32, "Segoe MDL2 Assets", false),
        make_font(fh(22), FW_SEMIBOLD as i32, preset.ui, false),
        make_font(fh(11), FW_SEMIBOLD as i32, preset.ui, false),
    ]
}

impl GuiState {
    fn new(hwnd: HWND, sc: f32) -> Self {
        let exe = env::current_exe().unwrap_or_else(|_| PathBuf::from("QAnim.exe"));
        let base_dir = exe.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));

        let appdata_dir = env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| base_dir.clone())
            .join("QAnim");
        let _ = fs::create_dir_all(&appdata_dir);
        let live_cfg_path = appdata_dir.join("live_config.json");
        let theme_path = appdata_dir.join("gui_theme.txt");
        let font_path = appdata_dir.join("gui_font.txt");

        let mut slots: Vec<ModeSlot> = VISUALS.iter().map(|&m| ModeSlot::new(m)).collect();
        load_cfg(&live_cfg_path, &mut slots);
        for s in slots.iter_mut() {
            for d in defs_for(&s.name) {
                let v = s.cfg.get(d.p).clamp(d.min, d.max);
                s.cfg.set(d.p, v);
            }
        }
        if !live_cfg_path.exists() {
            save_cfg(&live_cfg_path, &slots);
        }

        let theme_idx = fs::read_to_string(&theme_path)
            .ok()
            .and_then(|s| s.trim().parse::<usize>().ok())
            .filter(|&i| i < THEMES.len())
            .unwrap_or(DEFAULT_THEME);

        let font_idx = fs::read_to_string(&font_path)
            .ok()
            .and_then(|s| s.trim().parse::<usize>().ok())
            .filter(|&i| i < FONT_PRESETS.len())
            .unwrap_or(DEFAULT_FONT);

        unsafe {
            let fonts = build_fonts(sc, &FONT_PRESETS[font_idx]);

            let mut rc: RECT = zeroed();
            GetClientRect(hwnd, &mut rc);
            let cw = (rc.right - rc.left).max(1);
            let ch = (rc.bottom - rc.top).max(1);

            let screen = GetDC(null_mut());
            let mem_dc = CreateCompatibleDC(screen);
            let mut bi: BITMAPINFO = zeroed();
            bi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
            bi.bmiHeader.biWidth = cw;
            bi.bmiHeader.biHeight = -ch;
            bi.bmiHeader.biPlanes = 1;
            bi.bmiHeader.biBitCount = 32;
            bi.bmiHeader.biCompression = 0;
            let mut bits: *mut core::ffi::c_void = null_mut();
            let dib = CreateDIBSection(mem_dc, &bi, 0, &mut bits, null_mut(), 0);
            ReleaseDC(null_mut(), screen);
            let old_bmp = if dib.is_null() { null_mut() } else { SelectObject(mem_dc, dib) };

            let th = THEMES[theme_idx];
            let field_brush = CreateSolidBrush(cref(th.surface_hi));
            FIELD_BRUSH.store(field_brush as isize, Ordering::Relaxed);
            FIELD_BG.store(cref(th.surface_hi), Ordering::Relaxed);
            FIELD_FG.store(cref(th.text), Ordering::Relaxed);

            let hinst = GetModuleHandleW(null());
            let edit = CreateWindowExW(
                0,
                wide("EDIT").as_ptr(),
                wide("").as_ptr(),
                WS_CHILD | ES_AUTOHSCROLL as u32,
                0,
                0,
                10,
                10,
                hwnd,
                IDC_EDIT_TZ as HMENU,
                hinst,
                null(),
            );
            SendMessageW(edit, WM_SETFONT, fonts[F_UI] as WPARAM, 1);
            SendMessageW(edit, 0x00C5, 64, 0);

            let seg_pos = if slots[0].cfg.source.eq_ignore_ascii_case("mic") { 1.0 } else { 0.0 };

            let mut st = Self {
                hwnd,
                base_dir,
                appdata_dir,
                live_cfg_path,
                theme_path,
                font_path,
                active_tab: 0,
                slots,
                sc,
                cw,
                ch,
                font_idx,
                fonts,
                mem_dc,
                dib,
                old_bmp,
                bits: if dib.is_null() { null_mut() } else { bits as *mut u32 },
                field_brush,
                edit,
                items: Vec::new(),
                tiles: Vec::new(),
                defs: Vec::new(),
                pal_head: Area { x: 0, y: 0, w: 0, h: 0 },
                field_rc: None,
                edit_rc: None,
                hover: None,
                pressed: None,
                drag: None,
                tracking: false,
                mx: 0,
                theme_idx,
                theme_from: th,
                theme_to: th,
                theme_k: 1.0,
                anim_on: false,
                hov: Vec::new(),
                press_amt: 0.0,
                restart_amt: 0.0,
                ind_y: 0.0,
                content_t: 1.0,
                seg_pos,
                ripple: None,
            };
            st.sync_edit_text();
            st.relayout();
            st.ind_y = st.ind_target();
            st.apply_frame_theme(&th);
            st
        }
    }

    fn px(&self, v: i32) -> i32 {
        pxs(self.sc, v)
    }

    fn pf(&self, v: f32) -> f32 {
        v * self.sc
    }

    fn invalidate(&self) {
        unsafe {
            let _ = InvalidateRect(self.hwnd, null(), 0);
        }
    }

    fn kick(&mut self) {
        if !self.anim_on {
            self.anim_on = true;
            unsafe {
                SetTimer(self.hwnd, TIMER_ANIM, 16, None);
            }
        }
    }

    fn refresh(&mut self) {
        self.relayout();
        self.invalidate();
        self.kick();
    }

    fn theme_now(&self) -> Theme {
        lerp_theme(&self.theme_from, &self.theme_to, ease(self.theme_k))
    }

    fn hv(&self, t: Target) -> f32 {
        self.hov.iter().find(|(k, _)| *k == t).map(|(_, v)| *v).unwrap_or(0.0)
    }

    // ── раскладка ──

    fn relayout(&mut self) {
        let mode = VISUALS[self.active_tab];
        let sc = self.sc;
        let p = |v: i32| pxs(sc, v);

        let mut items: Vec<Item> = Vec::new();
        let mut tiles: Vec<Tile> = Vec::new();

        for i in 0..VISUALS.len() {
            items.push(Item {
                t: Target::Tab(i),
                a: Area { x: p(12), y: p(80 + i as i32 * 38), w: p(SIDE - 24), h: p(34) },
            });
        }

        items.push(Item {
            t: Target::FontCycle,
            a: Area { x: p(20), y: p(H - 116), w: p(SIDE - 40), h: p(26) },
        });

        for i in 0..THEMES.len() {
            items.push(Item {
                t: Target::Theme(i),
                a: Area { x: p(24 + i as i32 * 34), y: p(H - 52), w: p(30), h: p(30) },
            });
        }

        let x0 = p(SIDE + PAD);
        let right = p(W - PAD);
        let cw = right - x0;

        let running = self.slots[self.active_tab].child.is_some();
        items.push(Item {
            t: Target::Play,
            a: Area { x: right - p(52), y: p(26), w: p(52), h: p(52) },
        });
        if running {
            items.push(Item {
                t: Target::Restart,
                a: Area { x: right - p(52) - p(12) - p(40), y: p(32), w: p(40), h: p(40) },
            });
        }

        let pal = palette(mode);
        let pitch = p(38);
        let cell = p(34);
        self.pal_head = Area { x: x0, y: p(112), w: cw, h: p(18) };
        let sy = p(140);
        let per_row = ((cw + p(4)) / pitch).max(1);
        for i in 0..pal.len() as i32 {
            let (col, row) = (i % per_row, i / per_row);
            items.push(Item {
                t: Target::Swatch(i as usize),
                a: Area { x: x0 - p(4) + col * pitch, y: sy + row * pitch, w: cell, h: cell },
            });
        }
        let rows = ((pal.len() as i32) + per_row - 1) / per_row;
        let pal_end = sy + (rows - 1) * pitch + cell;

        let defs = defs_for(mode);
        let mut kinds: Vec<TileKind> = Vec::new();
        if mode == "cava" {
            kinds.push(TileKind::Source);
        }
        if mode == "pclock" {
            kinds.push(TileKind::Tz);
        }
        for i in 0..defs.len() {
            kinds.push(TileKind::Slider(i));
        }

        let gap = p(12);
        let tw = (cw - gap) / 2;
        let th = p(92);
        let ty0 = pal_end + p(26);
        let mut field_rc = None;
        let mut edit_rc = None;
        for (k, kind) in kinds.iter().enumerate() {
            let (col, row) = ((k % 2) as i32, (k / 2) as i32);
            let a = Area { x: x0 + col * (tw + gap), y: ty0 + row * (th + gap), w: tw, h: th };
            tiles.push(Tile { kind: *kind, a });
            match *kind {
                TileKind::Slider(i) => items.push(Item { t: Target::Slider(i), a }),
                TileKind::Source => {
                    let seg = Area { x: a.x + p(16), y: a.y + p(44), w: a.w - p(32), h: p(34) };
                    let half = seg.w / 2;
                    for i in 0..SOURCES.len() as i32 {
                        items.push(Item {
                            t: Target::Source(i as usize),
                            a: Area { x: seg.x + i * half, y: seg.y, w: half, h: seg.h },
                        });
                    }
                }
                TileKind::Tz => {
                    let f = Area { x: a.x + p(16), y: a.y + p(44), w: a.w - p(32), h: p(34) };
                    let eh = p(18);
                    edit_rc = Some(Area { x: f.x + p(12), y: f.y + (f.h - eh) / 2, w: f.w - p(24), h: eh });
                    field_rc = Some(f);
                }
            }
        }

        let old = std::mem::take(&mut self.hov);
        self.hov = items
            .iter()
            .map(|it| (it.t, old.iter().find(|(k, _)| *k == it.t).map(|(_, v)| *v).unwrap_or(0.0)))
            .collect();

        self.items = items;
        self.tiles = tiles;
        self.defs = defs;
        self.field_rc = field_rc;
        self.edit_rc = edit_rc;
        self.place_edit();
    }

    fn place_edit(&self) {
        unsafe {
            match self.edit_rc {
                Some(a) if self.content_t >= 1.0 => {
                    MoveWindow(self.edit, a.x, a.y, a.w, a.h, 1);
                    ShowWindow(self.edit, SW_SHOW);
                }
                _ => {
                    ShowWindow(self.edit, SW_HIDE);
                }
            }
        }
    }

    fn area_of(&self, t: Target) -> Option<Area> {
        self.items.iter().find(|it| it.t == t).map(|it| it.a)
    }

    fn hit(&self, x: i32, y: i32) -> Option<Target> {
        self.items.iter().rev().find(|it| it.a.contains(x, y)).map(|it| it.t)
    }

    fn ind_target(&self) -> f32 {
        match self.area_of(Target::Tab(self.active_tab)) {
            Some(a) => a.y as f32 + a.h as f32 / 2.0,
            None => 0.0,
        }
    }

    fn ticks(&self, a: Area) -> (i32, i32, i32) {
        let tx0 = a.x + self.px(16);
        let avail = a.w - self.px(32);
        let pitch = self.px(7).max(2);
        let n = ((avail + self.px(4)) / pitch).max(2);
        (tx0, pitch, n)
    }

    // ── тема и шрифты ──

    fn apply_frame_theme(&self, th: &Theme) {
        unsafe {
            let dark: i32 = if is_dark(th.bg) { 1 } else { 0 };
            DwmSetWindowAttribute(self.hwnd, 20, &dark as *const i32 as *const core::ffi::c_void, 4);
            let bg = cref(th.rail);
            let line = cref(th.line);
            let txt = cref(th.text);
            DwmSetWindowAttribute(self.hwnd, 35, &bg as *const u32 as *const core::ffi::c_void, 4);
            DwmSetWindowAttribute(self.hwnd, 34, &line as *const u32 as *const core::ffi::c_void, 4);
            DwmSetWindowAttribute(self.hwnd, 36, &txt as *const u32 as *const core::ffi::c_void, 4);
        }
    }

    fn update_field_brush(&mut self) {
        let th = self.theme_now();
        unsafe {
            let nb = CreateSolidBrush(cref(th.surface_hi));
            FIELD_BRUSH.store(nb as isize, Ordering::Relaxed);
            FIELD_BG.store(cref(th.surface_hi), Ordering::Relaxed);
            FIELD_FG.store(cref(th.text), Ordering::Relaxed);
            let old = self.field_brush;
            self.field_brush = nb;
            if !old.is_null() {
                DeleteObject(old);
            }
            if self.edit_rc.is_some() {
                let _ = InvalidateRect(self.edit, null(), 1);
            }
        }
    }

    fn set_theme(&mut self, i: usize) {
        if i == self.theme_idx || i >= THEMES.len() {
            return;
        }
        self.theme_from = self.theme_now();
        self.theme_to = THEMES[i];
        self.theme_k = 0.0;
        self.theme_idx = i;
        let _ = fs::write(&self.theme_path, i.to_string());
        let target = THEMES[i];
        self.apply_frame_theme(&target);
        self.kick();
    }

    fn cycle_font(&mut self) {
        let next = (self.font_idx + 1) % FONT_PRESETS.len();
        self.font_idx = next;
        let _ = fs::write(&self.font_path, next.to_string());
        unsafe {
            let new_fonts = build_fonts(self.sc, &FONT_PRESETS[next]);
            let old_fonts = std::mem::replace(&mut self.fonts, new_fonts);
            SendMessageW(self.edit, WM_SETFONT, self.fonts[F_UI] as WPARAM, 1);
            for f in old_fonts {
                if !f.is_null() {
                    DeleteObject(f);
                }
            }
        }
        self.slots[self.active_tab].log(format!("Шрифт: {}", FONT_PRESETS[next].label));
        self.refresh();
    }

    // ── поле часового пояса ──

    fn pclock_idx(&self) -> Option<usize> {
        VISUALS.iter().position(|&m| m == "pclock")
    }

    fn sync_edit_text(&self) {
        if let Some(i) = self.pclock_idx() {
            unsafe {
                SetWindowTextW(self.edit, wide(&self.slots[i].cfg.tz).as_ptr());
            }
        }
    }

    fn commit_tz(&mut self) {
        unsafe {
            let _ = KillTimer(self.hwnd, TIMER_TZ);
        }
        let Some(i) = self.pclock_idx() else { return };
        if self.active_tab != i {
            return;
        }
        let t = unsafe { read_text(self.edit) }.trim().to_string();
        if t.is_empty() || t == self.slots[i].cfg.tz {
            return;
        }
        self.slots[i].cfg.tz = t.clone();
        self.apply_change(format!("Часовой пояс: {t}"));
    }

    // ── действия ──

    fn apply_change(&mut self, msg: String) {
        save_cfg(&self.live_cfg_path, &self.slots);
        let idx = self.active_tab;
        self.slots[idx].log(msg);
        if self.slots[idx].poll_running() {
            self.restart_mode();
        } else {
            self.refresh();
        }
    }

    fn resolve_core_exe(&self) -> PathBuf {
        let near = self.base_dir.join("qanim-core.exe");
        if near.exists() {
            return near;
        }
        let in_appdata = self.appdata_dir.join("qanim-core.exe");
        if in_appdata.exists() {
            return in_appdata;
        }
        PathBuf::from("qanim-core.exe")
    }

    fn start_mode(&mut self) {
        let idx = self.active_tab;
        if self.slots[idx].poll_running() {
            self.slots[idx].log("Уже запущено");
            self.refresh();
            return;
        }
        save_cfg(&self.live_cfg_path, &self.slots);
        let core = self.resolve_core_exe();
        let args = core_args(&self.slots[idx]);

        let spawned = Command::new(&core)
            .args(&args)
            .current_dir(&self.appdata_dir)
            .stdin(Stdio::null())
            .creation_flags(0x0000_0010)
            .spawn();

        let mut ok = false;
        let slot = &mut self.slots[idx];
        match spawned {
            Ok(ch) => {
                let pid = ch.id();
                slot.child = Some(ch);
                slot.log(format!("Запущено (PID {pid})"));
                ok = true;
            }
            Err(e) => {
                slot.log(format!("Не удалось запустить {}: {e}", core.display()));
            }
        }
        if ok {
            self.ripple = Some(0.0);
        }
        self.refresh();
    }

    fn stop_mode(&mut self) {
        self.slots[self.active_tab].stop_proc();
        self.refresh();
    }

    fn restart_mode(&mut self) {
        self.slots[self.active_tab].stop_proc();
        self.start_mode();
    }

    fn on_poll(&mut self) {
        let mut changed = false;
        for s in &mut self.slots {
            let before = s.child.is_some();
            let after = s.poll_running();
            if before != after {
                changed = true;
            }
        }
        if changed {
            self.refresh();
        }
    }

    fn set_slider(&mut self, i: usize, x: i32) {
        let Some(d) = self.defs.get(i).copied() else { return };
        let Some(a) = self.area_of(Target::Slider(i)) else { return };
        let (tx0, pitch, n) = self.ticks(a);
        let half = self.px(3) / 2;
        let span = ((n - 1) * pitch).max(1) as f64;
        let t = ((x - (tx0 + half)) as f64 / span).clamp(0.0, 1.0);
        let k = ((t * (d.max - d.min)) / d.step).round();
        let v = (d.min + k * d.step).clamp(d.min, d.max);
        let v = (v * 1000.0).round() / 1000.0;

        let idx = self.active_tab;
        if (self.slots[idx].cfg.get(d.p) - v).abs() > 1e-9 {
            self.slots[idx].cfg.set(d.p, v);
            save_cfg(&self.live_cfg_path, &self.slots);
        }
        self.invalidate();
    }

    fn activate(&mut self, t: Target) {
        let idx = self.active_tab;
        match t {
            Target::Tab(i) => {
                if i != idx {
                    self.commit_tz();
                    self.active_tab = i;
                    self.content_t = 0.0;
                    self.hover = None;
                    self.seg_pos = if self.slots[i].cfg.source.eq_ignore_ascii_case("mic") { 1.0 } else { 0.0 };
                    self.refresh();
                }
            }
            Target::Play => {
                if self.slots[idx].poll_running() {
                    self.stop_mode();
                } else {
                    self.start_mode();
                }
            }
            Target::Restart => self.restart_mode(),
            Target::Swatch(i) => {
                let name = palette(VISUALS[idx])[i];
                if !self.slots[idx].cfg.color.eq_ignore_ascii_case(name) {
                    self.slots[idx].cfg.color = name.to_string();
                    self.apply_change(format!("Цвет: {name}"));
                }
            }
            Target::Source(i) => {
                let (val, label) = SOURCES[i];
                if !self.slots[idx].cfg.source.eq_ignore_ascii_case(val) {
                    self.slots[idx].cfg.source = val.to_string();
                    self.apply_change(format!("Источник: {label}"));
                }
            }
            Target::Theme(i) => self.set_theme(i),
            Target::FontCycle => self.cycle_font(),
            Target::Slider(_) => {}
        }
        self.kick();
    }

    // ── мышь ──

    fn on_down(&mut self, x: i32, y: i32) -> bool {
        self.mx = x;
        match self.hit(x, y) {
            Some(Target::Slider(i)) => {
                self.drag = Some(i);
                self.set_slider(i, x);
                self.kick();
                true
            }
            Some(t) => {
                self.pressed = Some(t);
                self.kick();
                true
            }
            None => false,
        }
    }

    fn on_move(&mut self, x: i32, y: i32) {
        self.mx = x;
        if let Some(i) = self.drag {
            self.set_slider(i, x);
            return;
        }
        let h = self.hit(x, y);
        if h != self.hover {
            self.hover = h;
            self.kick();
        }
        if matches!(h, Some(Target::Slider(_))) {
            self.invalidate();
        }
    }

    fn on_leave(&mut self) {
        self.tracking = false;
        if self.drag.is_none() && self.hover.is_some() {
            self.hover = None;
            self.kick();
        }
    }

    fn on_up(&mut self, x: i32, y: i32) -> bool {
        let was_drag = self.drag.take().is_some();
        let pr = self.pressed.take();
        if let Some(t) = pr {
            if self.hit(x, y) == Some(t) {
                self.activate(t);
            }
        }
        self.kick();
        self.invalidate();
        was_drag || pr.is_some()
    }

    fn cancel(&mut self) {
        self.drag = None;
        self.pressed = None;
        self.kick();
    }

    // ── анимации ──

    fn tick(&mut self) {
        let mut busy = false;
        let hover = self.hover;

        for (t, v) in self.hov.iter_mut() {
            let tgt = if hover == Some(*t) { 1.0 } else { 0.0 };
            if (*v - tgt).abs() > 0.01 {
                *v += (tgt - *v) * 0.32;
                busy = true;
            } else {
                *v = tgt;
            }
        }

        let tgt = if self.pressed.is_some() && self.pressed == self.hover { 1.0 } else { 0.0 };
        if (self.press_amt - tgt).abs() > 0.01 {
            self.press_amt += (tgt - self.press_amt) * 0.4;
            busy = true;
        } else {
            self.press_amt = tgt;
        }

        let running = self.slots[self.active_tab].child.is_some();
        let tgt = if running { 1.0 } else { 0.0 };
        if (self.restart_amt - tgt).abs() > 0.01 {
            self.restart_amt += (tgt - self.restart_amt) * 0.28;
            busy = true;
        } else {
            self.restart_amt = tgt;
        }

        let it = self.ind_target();
        if (self.ind_y - it).abs() > 0.5 {
            self.ind_y += (it - self.ind_y) * 0.26;
            busy = true;
        } else {
            self.ind_y = it;
        }

        let seg_t = if self.slots[self.active_tab].cfg.source.eq_ignore_ascii_case("mic") { 1.0 } else { 0.0 };
        if (self.seg_pos - seg_t).abs() > 0.01 {
            self.seg_pos += (seg_t - self.seg_pos) * 0.3;
            busy = true;
        } else {
            self.seg_pos = seg_t;
        }

        if self.content_t < 1.0 {
            self.content_t = (self.content_t + 0.075).min(1.0);
            busy = true;
            if self.content_t >= 1.0 {
                self.place_edit();
            }
        }

        if self.theme_k < 1.0 {
            self.theme_k = (self.theme_k + 0.08).min(1.0);
            self.update_field_brush();
            busy = true;
        }

        if let Some(r) = self.ripple {
            let nr = r + 0.045;
            if nr >= 1.0 {
                self.ripple = None;
            } else {
                self.ripple = Some(nr);
                busy = true;
            }
        }

        self.invalidate();
        if !busy {
            self.anim_on = false;
            unsafe {
                let _ = KillTimer(self.hwnd, TIMER_ANIM);
            }
        }
    }

    // ── отрисовка ──

    fn scene(&self, pt: &mut Painter, th: &Theme) {
        let p = |v: i32| self.px(v);
        let idx = self.active_tab;
        let mode = VISUALS[idx];
        let slot = &self.slots[idx];
        let running = slot.child.is_some();
        let x0 = p(SIDE + PAD);
        let right = p(W - PAD);
        let cw = right - x0;

        pt.fill(Area { x: 0, y: 0, w: self.cw, h: self.ch }, th.bg);
        pt.fill(Area { x: 0, y: 0, w: p(SIDE), h: self.ch }, th.rail);

        pt.roundg(
            Area { x: p(24), y: p(26), w: p(16), h: p(16) },
            self.pf(3.0),
            SUN,
        );
        pt.text("QAnim", Area { x: p(48), y: p(20), w: p(180), h: p(36) }, F_BOLD, th.text, AL_L);

        pt.roundg(
            Area { x: 0, y: (self.ind_y - p(10) as f32).round() as i32, w: p(3), h: p(20) },
            self.pf(1.5),
            SUN,
        );

        for it in &self.items {
            let a = it.a;
            let hv = self.hv(it.t);
            match it.t {
                Target::Tab(i) => {
                    let selected = i == idx;
                    let amt = if selected { 1.0 } else { hv * 0.6 };
                    if amt > 0.01 {
                        pt.round(a, self.pf(6.0), lerp_col(th.rail, th.surface, amt));
                    }
                    pt.text(
                        &format!("{:02}", i + 1),
                        Area { x: a.x + p(14), y: a.y, w: p(24), h: a.h },
                        F_MONO,
                        th.dim,
                        AL_L,
                    );
                    let fg = if selected { th.text } else { lerp_col(th.muted, th.text, hv) };
                    pt.text(
                        title_of(VISUALS[i]),
                        Area { x: a.x + p(44), y: a.y, w: a.w - p(70), h: a.h },
                        F_UI,
                        fg,
                        AL_L,
                    );
                    if self.slots[i].child.is_some() {
                        pt.disc((a.x + a.w - p(14)) as f32, (a.y + a.h / 2) as f32, self.pf(3.5), SUN_MID);
                    }
                }
                Target::FontCycle => {
                    pt.outline(
                        a,
                        self.pf(6.0),
                        lerp_col(th.surface, th.surface_hi, hv),
                        lerp_col(th.line, th.dim, hv),
                    );
                    pt.text(
                        &format!("Шрифт: {}", FONT_PRESETS[self.font_idx].label),
                        Area { x: a.x + p(10), y: a.y, w: a.w - p(20), h: a.h },
                        F_SMALL,
                        th.text,
                        AL_C,
                    );
                }
                Target::Theme(i) => {
                    let (cx, cy) = a.center();
                    let r = self.pf(10.0) * (1.0 + 0.12 * hv);
                    pt.disc(cx, cy, r, th.dim);
                    pt.disc(cx, cy, r - self.pf(1.5), THEMES[i].bg);
                    if i == self.theme_idx {
                        pt.ring(cx, cy, self.pf(10.0) + self.pf(4.5), self.pf(2.0), SUN_MID, 1.0);
                    }
                }
                _ => {}
            }
        }
        pt.text(
            &format!("Тема · {}", THEME_NAMES[self.theme_idx]),
            Area { x: p(24), y: p(H - 84), w: p(SIDE - 40), h: p(18) },
            F_SMALL,
            th.dim,
            AL_L,
        );

        let e = ease(self.content_t);
        pt.alpha = e;
        pt.dy = ((1.0 - e) * p(12) as f32).round() as i32;

        pt.text(title_of(mode), Area { x: x0, y: p(22), w: p(300), h: p(40) }, F_TITLE, th.text, AL_L);


        pt.text("ПАЛИТРА", self.pal_head, F_CAP, th.muted, AL_L);
        pt.text(&slot.cfg.color, self.pal_head, F_SMALL, th.text, AL_R);
        let pal = palette(mode);
        for it in &self.items {
            if let Target::Swatch(i) = it.t {
                let (cx, cy) = it.a.center();
                let hv = self.hv(it.t);
                let pr = if self.pressed == Some(it.t) { self.press_amt } else { 0.0 };
                let r = self.pf(13.0) * (1.0 + 0.16 * hv - 0.1 * pr);
                pt.discg(cx, cy, r, swatch(pal[i]));
                pt.ring(cx, cy, r, 1.0, th.line, 0.9);
                if pal[i].eq_ignore_ascii_case(&slot.cfg.color) {
                    pt.ring(cx, cy, self.pf(13.0) + self.pf(5.0), self.pf(2.0), th.text, 1.0);
                }
            }
        }

        for tl in &self.tiles {
            let a = tl.a;
            let tid = match tl.kind {
                TileKind::Slider(i) => Some(Target::Slider(i)),
                _ => None,
            };
            let hv = tid.map(|t| self.hv(t)).unwrap_or(0.0);
            pt.outline(a, self.pf(8.0), th.surface, lerp_col(th.line, th.dim, hv));

            match tl.kind {
                TileKind::Slider(i) => {
                    let d = self.defs[i];
                    let v = slot.cfg.get(d.p);
                    pt.text(
                        &d.label.to_uppercase(),
                        Area { x: a.x + p(16), y: a.y + p(12), w: a.w - p(110), h: p(18) },
                        F_CAP,
                        lerp_col(th.muted, th.text, hv),
                        AL_L,
                    );
                    pt.text(
                        &format!("{:.*}", d.dec, v),
                        Area { x: a.x + a.w - p(16) - p(90), y: a.y + p(8), w: p(90), h: p(28) },
                        F_BIG,
                        th.text,
                        AL_R,
                    );

                    let (tx0, pitch, n) = self.ticks(a);
                    let tw = p(3);
                    let cyt = a.y + p(64);
                    let t = ((v - d.min) / (d.max - d.min)).clamp(0.0, 1.0);
                    let act = (t * (n - 1) as f64).round() as i32;
                    let hamt = if self.drag == Some(i) { 1.0 } else { hv };
                    for k in 0..n {
                        let xc = tx0 + tw / 2 + k * pitch;
                        let frac = k as f32 / (n - 1) as f32;
                        let dist = (xc - self.mx).abs() as f32;
                        let near = (1.0 - dist / (pitch as f32 * 5.0)).max(0.0);
                        let bump = near * near * hamt * p(10) as f32;
                        let (col, hh) = if k == act {
                            (th.text, p(28) as f32)
                        } else if k < act {
                            (sunset(frac), p(12) as f32 + bump)
                        } else {
                            (th.tick_off, p(12) as f32 + bump)
                        };
                        let hi = hh.round() as i32;
                        pt.round(
                            Area { x: xc - tw / 2, y: cyt - hi / 2, w: tw, h: hi },
                            tw as f32 / 2.0,
                            col,
                        );
                    }
                }
                TileKind::Source => {
                    pt.text(
                        "ИСТОЧНИК",
                        Area { x: a.x + p(16), y: a.y + p(12), w: a.w - p(32), h: p(18) },
                        F_CAP,
                        th.muted,
                        AL_L,
                    );
                    let seg = Area { x: a.x + p(16), y: a.y + p(44), w: a.w - p(32), h: p(34) };
                    let half = seg.w / 2;
                    pt.round(seg, self.pf(6.0), th.surface_hi);
                    let pill_x = seg.x as f32 + self.seg_pos * half as f32;
                    pt.roundg(
                        Area {
                            x: pill_x.round() as i32 + p(2),
                            y: seg.y + p(2),
                            w: half - p(4),
                            h: seg.h - p(4),
                        },
                        self.pf(5.0),
                        SUN,
                    );
                    for (k, &(_, label)) in SOURCES.iter().enumerate() {
                        let near = (self.seg_pos - k as f32).abs().min(1.0);
                        pt.text(
                            label,
                            Area { x: seg.x + k as i32 * half, y: seg.y, w: half, h: seg.h },
                            F_UI,
                            lerp_col(WHITE, th.muted, near),
                            AL_C,
                        );
                    }
                }
                TileKind::Tz => {
                    pt.text(
                        "ЧАСОВОЙ ПОЯС",
                        Area { x: a.x + p(16), y: a.y + p(12), w: a.w - p(32), h: p(18) },
                        F_CAP,
                        th.muted,
                        AL_L,
                    );
                    if let Some(f) = self.field_rc {
                        let border = if EDIT_FOCUS.load(Ordering::Relaxed) { SUN_MID } else { th.line };
                        pt.outline(f, self.pf(6.0), th.surface_hi, border);
                    }
                }
            }
        }

        pt.alpha = 1.0;
        pt.dy = 0;

        if let Some(pa) = self.area_of(Target::Play) {
            let (cx, cy) = pa.center();
            let hv = self.hv(Target::Play);
            let pr = if self.pressed == Some(Target::Play) { self.press_amt } else { 0.0 };
            let base = self.pf(26.0);
            let r = base * (1.0 + 0.05 * hv - 0.08 * pr);
            if running {
                pt.ring(cx, cy, base + self.pf(6.0), self.pf(2.0), SUN_MID, 0.55);
            }
            if let Some(rp) = self.ripple {
                let k = ease(rp);
                pt.ring(cx, cy, base + self.pf(6.0) + k * self.pf(24.0), self.pf(2.0), SUN_MID, (1.0 - rp) * 0.7);
            }
            pt.discg(cx, cy, r, SUN);
            let icon = if running { ICON_STOP } else { ICON_PLAY };
            pt.text(
                icon,
                Area {
                    x: (cx - r) as i32,
                    y: (cy - r) as i32,
                    w: (2.0 * r) as i32,
                    h: (2.0 * r) as i32,
                },
                F_ICON,
                WHITE,
                AL_C,
            );
        }

        if self.restart_amt > 0.02 {
            let right_edge = right - p(52) - p(12);
            let (cx, cy) = (right_edge as f32 - self.pf(20.0), p(52) as f32);
            let hv = self.hv(Target::Restart);
            let pr = if self.pressed == Some(Target::Restart) { self.press_amt } else { 0.0 };
            let r = self.pf(20.0) * (1.0 + 0.06 * hv - 0.08 * pr);
            pt.alpha = self.restart_amt;
            pt.disc(cx, cy, r, lerp_col(th.surface, th.surface_hi, hv));
            pt.ring(cx, cy, r, 1.0, th.line, 1.0);
            pt.text(
                ICON_REFRESH,
                Area {
                    x: (cx - r) as i32,
                    y: (cy - r) as i32,
                    w: (2.0 * r) as i32,
                    h: (2.0 * r) as i32,
                },
                F_ICON,
                lerp_col(th.muted, th.text, hv),
                AL_C,
            );
            pt.alpha = 1.0;
        }

        let fy = self.ch - p(84);
        pt.fill(Area { x: x0, y: fy, w: cw, h: 1 }, th.line);
        let lines: Vec<&String> = slot.logs.iter().rev().take(3).collect();
        let n = lines.len();
        let lh = p(16);
        for (k, line) in lines.iter().rev().enumerate() {
            let ly = fy + p(14) + (3 - n + k) as i32 * lh;
            let fg = if k + 1 == n { th.muted } else { th.dim };
            pt.text(line, Area { x: x0, y: ly, w: cw, h: lh }, F_MONO, fg, AL_L);
        }
    }

    fn paint(&self) {
        unsafe {
            let mut ps: PAINTSTRUCT = zeroed();
            let hdc = BeginPaint(self.hwnd, &mut ps);
            if hdc.is_null() {
                return;
            }
            if !self.bits.is_null() {
                let th = self.theme_now();
                let mut pt = Painter::new(th.bg);
                self.scene(&mut pt, &th);

                let px = std::slice::from_raw_parts_mut(self.bits, (self.cw * self.ch) as usize);
                for s in &pt.shapes {
                    s.render(px, self.cw, self.ch);
                }

                SetBkMode(self.mem_dc, TRANSPARENT as i32);
                for t in &pt.texts {
                    SelectObject(self.mem_dc, self.fonts[t.font]);
                    SetTextColor(self.mem_dc, cref(t.c));
                    let mut rc = RECT {
                        left: t.a.x,
                        top: t.a.y,
                        right: t.a.x + t.a.w,
                        bottom: t.a.y + t.a.h,
                    };
                    let mut w = wide(&t.s);
                    DrawTextW(
                        self.mem_dc,
                        w.as_mut_ptr(),
                        -1,
                        &mut rc,
                        t.align | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
                    );
                }

                let _ = BitBlt(hdc, 0, 0, self.cw, self.ch, self.mem_dc, 0, 0, SRCCOPY);
            }
            let _ = EndPaint(self.hwnd, &ps);
        }
    }
}

impl Drop for GuiState {
    fn drop(&mut self) {
        for s in &mut self.slots {
            s.stop_proc();
        }
        FIELD_BRUSH.store(0, Ordering::Relaxed);
        unsafe {
            for f in self.fonts {
                if !f.is_null() {
                    DeleteObject(f);
                }
            }
            if !self.mem_dc.is_null() {
                if !self.old_bmp.is_null() {
                    SelectObject(self.mem_dc, self.old_bmp);
                }
                DeleteDC(self.mem_dc);
            }
            if !self.dib.is_null() {
                DeleteObject(self.dib);
            }
            if !self.field_brush.is_null() {
                DeleteObject(self.field_brush);
            }
        }
    }
}

// ───────────────────────── запуск ─────────────────────────

fn core_args(slot: &ModeSlot) -> Vec<String> {
    let c = &slot.cfg;
    let mut args: Vec<String> = vec![
        "--mode".into(),
        slot.name.clone(),
        "--color".into(),
        c.color.clone(),
        "--fps".into(),
        c.fps.to_string(),
    ];
    match slot.name.as_str() {
        "cava" => args.extend([
            "--bars".into(),
            c.bars.to_string(),
            "--gain".into(),
            format!("{:.2}", c.gain),
            "--source".into(),
            c.source.clone(),
        ]),
        "rain" | "cmatrix" => args.extend([
            "--speed".into(),
            format!("{:.2}", c.speed),
            "--density".into(),
            format!("{:.2}", c.density),
        ]),
        "tree" => args.extend(["--speed".into(), format!("{:.2}", c.speed)]),
        "lava" => args.extend([
            "--speed".into(),
            format!("{:.2}", c.speed),
            "--blobs".into(),
            c.blobs.to_string(),
            "--heat".into(),
            format!("{:.2}", c.heat),
        ]),
        "pipes" => args.extend([
            "--speed".into(),
            format!("{:.2}", c.speed),
            "--count".into(),
            c.count.to_string(),
            "--length".into(),
            c.length.to_string(),
        ]),
        "pixel" => args.extend([
            "--speed".into(),
            format!("{:.2}", c.speed),
            "--scale".into(),
            c.scale.to_string(),
        ]),
        "pclock" => args.extend([
            "--tz".into(),
            c.tz.clone(),
            "--fmt".into(),
            c.fmt.clone(),
        ]),
        _ => {}
    }
    args
}

pub fn run_gui() -> std::io::Result<()> {
    unsafe {
        SetProcessDPIAware();

        let sc = {
            let dc = GetDC(null_mut());
            let dpi = GetDeviceCaps(dc, 88);
            ReleaseDC(null_mut(), dc);
            (dpi.max(96) as f32) / 96.0
        };

        let hinst = GetModuleHandleW(null());
        let cls = wide("QAnimWindow");
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: size_of::<isize>() as i32,
            hInstance: hinst,
            hIcon: null_mut(),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: null_mut(),
            lpszMenuName: null(),
            lpszClassName: cls.as_ptr(),
        };
        RegisterClassW(&wc);

        let style = WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN;
        let mut rc = RECT { left: 0, top: 0, right: pxs(sc, W), bottom: pxs(sc, H) };
        AdjustWindowRect(&mut rc, style, 0);
        let ww = rc.right - rc.left;
        let wh = rc.bottom - rc.top;
        let sx = ((GetSystemMetrics(SM_CXSCREEN) - ww) / 2).max(0);
        let sy = ((GetSystemMetrics(SM_CYSCREEN) - wh) / 2).max(0);

        let hwnd = CreateWindowExW(
            WS_EX_APPWINDOW,
            cls.as_ptr(),
            wide("QAnim").as_ptr(),
            style,
            sx,
            sy,
            ww,
            wh,
            null_mut(),
            null_mut(),
            hinst,
            null(),
        );
        if hwnd.is_null() {
            return Err(std::io::Error::last_os_error());
        }

        let state = Box::new(GuiState::new(hwnd, sc));
        let ptr = Box::into_raw(state);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr as isize);
        SetTimer(hwnd, TIMER_POLL, 300, None);
        ShowWindow(hwnd, SW_SHOW);
        let _ = InvalidateRect(hwnd, null(), 0);

        let mut msg: MSG = zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        let _ = KillTimer(hwnd, TIMER_POLL);
        let _ = KillTimer(hwnd, TIMER_ANIM);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        let _ = Box::from_raw(ptr);
    }
    Ok(())
}

#[inline]
fn lo(l: LPARAM) -> i32 {
    (l & 0xFFFF) as u16 as i16 as i32
}

#[inline]
fn hi(l: LPARAM) -> i32 {
    ((l >> 16) & 0xFFFF) as u16 as i16 as i32
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut GuiState;

    match msg {
        WM_ERASEBKGND => return 1,

        WM_PAINT => {
            if !ptr.is_null() {
                (&*ptr).paint();
                return 0;
            }
        }

        WM_CTLCOLOREDIT_ => {
            let brush = FIELD_BRUSH.load(Ordering::Relaxed);
            if brush != 0 {
                let hdc = wparam as HDC;
                SetTextColor(hdc, FIELD_FG.load(Ordering::Relaxed));
                SetBkColor(hdc, FIELD_BG.load(Ordering::Relaxed));
                return brush as LRESULT;
            }
        }

        WM_COMMAND => {
            let id = (wparam & 0xFFFF) as isize;
            let code = ((wparam >> 16) & 0xFFFF) as u32;
            if id == IDC_EDIT_TZ {
                match code {
                    EN_CHANGE_ => {
                        SetTimer(hwnd, TIMER_TZ, 700, None);
                    }
                    EN_SETFOCUS_ => {
                        EDIT_FOCUS.store(true, Ordering::Relaxed);
                        let _ = InvalidateRect(hwnd, null(), 0);
                    }
                    EN_KILLFOCUS_ => {
                        EDIT_FOCUS.store(false, Ordering::Relaxed);
                        SetTimer(hwnd, TIMER_TZ, 10, None);
                        let _ = InvalidateRect(hwnd, null(), 0);
                    }
                    _ => {}
                }
                return 0;
            }
        }

        WM_LBUTTONDOWN => {
            if !ptr.is_null() {
                SetFocus(hwnd);
                let capture = {
                    let app = &mut *ptr;
                    app.on_down(lo(lparam), hi(lparam))
                };
                if capture {
                    SetCapture(hwnd);
                }
                return 0;
            }
        }

        WM_MOUSEMOVE => {
            if !ptr.is_null() {
                let need_track = {
                    let app = &mut *ptr;
                    app.on_move(lo(lparam), hi(lparam));
                    let n = !app.tracking;
                    app.tracking = true;
                    n
                };
                if need_track {
                    let mut t = TrackMouse {
                        cb_size: size_of::<TrackMouse>() as u32,
                        flags: 2,
                        hwnd,
                        hover_time: 0,
                    };
                    TrackMouseEvent(&mut t);
                }
                return 0;
            }
        }

        WM_MOUSELEAVE_ => {
            if !ptr.is_null() {
                (&mut *ptr).on_leave();
                return 0;
            }
        }

        WM_LBUTTONUP => {
            if !ptr.is_null() {
                let had = (&mut *ptr).on_up(lo(lparam), hi(lparam));
                if had {
                    ReleaseCapture();
                }
                return 0;
            }
        }

        WM_CAPTURECHANGED => {
            if !ptr.is_null() {
                (&mut *ptr).cancel();
                return 0;
            }
        }

        WM_SETCURSOR => {
            if !ptr.is_null() && (lparam & 0xFFFF) as u32 == 1 && (&*ptr).hover.is_some() {
                SetCursor(LoadCursorW(null_mut(), IDC_HAND));
                return 1;
            }
        }

        WM_TIMER => {
            if !ptr.is_null() {
                if wparam == TIMER_POLL {
                    (&mut *ptr).on_poll();
                    return 0;
                }
                if wparam == TIMER_TZ {
                    (&mut *ptr).commit_tz();
                    return 0;
                }
                if wparam == TIMER_ANIM {
                    (&mut *ptr).tick();
                    return 0;
                }
            }
        }

        WM_DESTROY => {
            PostQuitMessage(0);
            return 0;
        }

        _ => {}
    }

    DefWindowProcW(hwnd, msg, wparam, lparam)
}

// ───────────────────────── утилиты ─────────────────────────

unsafe fn make_font(height: i32, weight: i32, face: &str, mono: bool) -> HFONT {
    let pitch = if mono { FIXED_PITCH | FF_MODERN } else { DEFAULT_PITCH | FF_SWISS };
    CreateFontW(
        height,
        0,
        0,
        0,
        weight,
        0,
        0,
        0,
        DEFAULT_CHARSET as u32,
        OUT_DEFAULT_PRECIS as u32,
        CLIP_DEFAULT_PRECIS as u32,
        CLEARTYPE_QUALITY as u32,
        pitch as u32,
        wide(face).as_ptr(),
    )
}

unsafe fn read_text(hwnd: HWND) -> String {
    if hwnd.is_null() {
        return String::new();
    }
    let len = GetWindowTextLengthW(hwnd);
    if len <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; (len as usize) + 1];
    let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

// ───────────────────────── конфиг ─────────────────────────

fn json_esc(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

fn json_unesc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn save_cfg(path: &Path, slots: &[ModeSlot]) {
    if let Some(dir) = path.parent() {
        let _ = fs::create_dir_all(dir);
    }
    let mut sections = Vec::with_capacity(slots.len());
    for s in slots {
        let interval_ms = (1000 / s.cfg.fps.max(1)).max(1);
        let body = match s.name.as_str() {
            "cava" => format!(
                "\"color\": \"{}\", \"fps\": {}, \"interval_ms\": {}, \"bars\": {}, \"gain\": {:.2}, \"source\": \"{}\"",
                json_esc(&s.cfg.color), s.cfg.fps, interval_ms, s.cfg.bars, s.cfg.gain, json_esc(&s.cfg.source)
            ),
            "rain" | "cmatrix" => format!(
                "\"color\": \"{}\", \"fps\": {}, \"interval_ms\": {}, \"speed\": {:.2}, \"density\": {:.2}",
                json_esc(&s.cfg.color), s.cfg.fps, interval_ms, s.cfg.speed, s.cfg.density
            ),
            "lava" => format!(
                "\"color\": \"{}\", \"fps\": {}, \"interval_ms\": {}, \"speed\": {:.2}, \"blobs\": {}, \"heat\": {:.2}",
                json_esc(&s.cfg.color), s.cfg.fps, interval_ms, s.cfg.speed, s.cfg.blobs, s.cfg.heat
            ),
            "pipes" => format!(
                "\"color\": \"{}\", \"fps\": {}, \"interval_ms\": {}, \"speed\": {:.2}, \"count\": {}, \"length\": {}",
                json_esc(&s.cfg.color), s.cfg.fps, interval_ms, s.cfg.speed, s.cfg.count, s.cfg.length
            ),
            "pixel" => format!(
                "\"color\": \"{}\", \"fps\": {}, \"interval_ms\": {}, \"speed\": {:.2}, \"scale\": {}",
                json_esc(&s.cfg.color), s.cfg.fps, interval_ms, s.cfg.speed, s.cfg.scale
            ),
            "tree" => format!(
                "\"fps\": {}, \"interval_ms\": {}, \"speed\": {:.2}", s.cfg.fps, interval_ms, s.cfg.speed
            ),
            "pclock" => format!(
                "\"color\": \"{}\", \"fps\": {}, \"interval_ms\": {}, \"tz\": \"{}\", \"fmt\": \"{}\"",
                json_esc(&s.cfg.color), s.cfg.fps, interval_ms, json_esc(&s.cfg.tz), json_esc(&s.cfg.fmt)
            ),
            _ => String::new(),
        };
        sections.push(format!("  \"{}\": {{ {} }}", s.name, body));
    }
    let text = format!("{{\n{}\n}}\n", sections.join(",\n"));

    let tmp = path.with_extension("json.tmp");
    if fs::write(&tmp, &text).is_ok() {
        if fs::rename(&tmp, path).is_err() {
            let _ = fs::write(path, &text);
            let _ = fs::remove_file(&tmp);
        }
    } else {
        let _ = fs::write(path, &text);
    }
}

fn load_cfg(path: &Path, slots: &mut [ModeSlot]) {
    let Ok(raw) = fs::read_to_string(path) else {
        return;
    };
    for s in slots.iter_mut() {
        let needle = format!("\"{}\"", s.name);
        let Some(p) = raw.find(&needle) else { continue };
        let Some(b0) = raw[p..].find('{') else { continue };
        let sub = &raw[p + b0..];
        let Some(b1) = sub.find('}') else { continue };
        let sec = &sub[..=b1];

        if let Some(v) = json_str(sec, "color") { s.cfg.color = v; }
        if let Some(v) = json_u64(sec, "fps") { s.cfg.fps = (v as u32).clamp(5, 120); }
        if let Some(v) = json_f64(sec, "speed") { s.cfg.speed = v; }
        if let Some(v) = json_f64(sec, "density") { s.cfg.density = v; }
        if let Some(v) = json_f64(sec, "gain") { s.cfg.gain = v; }
        if let Some(v) = json_u64(sec, "bars") { s.cfg.bars = v as usize; }
        if let Some(v) = json_str(sec, "source") { s.cfg.source = v; }
        if let Some(v) = json_u64(sec, "blobs") { s.cfg.blobs = v as usize; }
        if let Some(v) = json_f64(sec, "heat") { s.cfg.heat = v; }
        if let Some(v) = json_u64(sec, "count") { s.cfg.count = v as usize; }
        if let Some(v) = json_u64(sec, "length") { s.cfg.length = v as usize; }
        if let Some(v) = json_u64(sec, "scale") { s.cfg.scale = v as usize; }
        if let Some(v) = json_str(sec, "tz") { s.cfg.tz = v; }
        if let Some(v) = json_str(sec, "fmt") { s.cfg.fmt = v; }
    }
}

fn json_str(sec: &str, key: &str) -> Option<String> {
    let k = format!("\"{key}\"");
    let p = sec.find(&k)?;
    let col = sec[p + k.len()..].find(':')?;
    let rest = sec[p + k.len() + col + 1..].trim_start().strip_prefix('"')?;
    let mut raw = String::new();
    let mut escaped = false;
    for c in rest.chars() {
        if escaped {
            raw.push('\\');
            raw.push(c);
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == '"' {
            return Some(json_unesc(&raw));
        } else {
            raw.push(c);
        }
    }
    None
}

fn json_u64(sec: &str, key: &str) -> Option<u64> {
    json_num(sec, key)?.parse::<u64>().ok()
}

fn json_f64(sec: &str, key: &str) -> Option<f64> {
    json_num(sec, key)?.parse::<f64>().ok()
}

fn json_num(sec: &str, key: &str) -> Option<String> {
    let k = format!("\"{key}\"");
    let p = sec.find(&k)?;
    let col = sec[p + k.len()..].find(':')?;
    let rest = sec[p + k.len() + col + 1..].trim_start();
    let num: String = rest
        .chars()
        .take_while(|c| c.is_ascii_digit() || matches!(c, '.' | '-' | '+'))
        .collect();
    if num.is_empty() { None } else { Some(num) }
}

fn main() -> std::io::Result<()> {
    run_gui()
}