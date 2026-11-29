use std::f64::consts::PI;

pub const TREE_COLS: usize = 161;
pub const TREE_ROWS: usize = 115;
const CW: f64 = 5.0;
const CH: f64 = 7.0;
const NSNOW_BASE: usize = 260;

const TREE_HEIGHT: f64 = 2.5;
const TREE_RADIUS: f64 = 1.15;
const BASE_Y: f64 = -1.2;
const TIERS: f64 = 5.0;
const CAM_DIST: f64 = 9.0;
const FOCAL: f64 = 2250.0 * 805.0 / 900.0;
const TILT: f64 = 0.22;

type Col = (f64, f64, f64);

const GOLD: Col = (255.0, 205.0, 70.0);
const RED: Col = (230.0, 45.0, 50.0);
const BAUBLES: [Col; 6] = [
    RED,
    GOLD,
    (70.0, 130.0, 255.0),
    (255.0, 125.0, 190.0),
    (255.0, 150.0, 40.0),
    (170.0, 90.0, 230.0),
];

// Символы из референса (01#$%&*+=@)
const GLYPH_CHARS: [char; 10] = ['0', '1', '#', '$', '%', '&', '*', '+', '=', '@'];

struct GiftSpec {
    deg: f64,
    dist: f64,
    size: (f64, f64, f64),
    yaw: f64,
    color: Col,
    rib: Col,
    delay: f64,
}

const GIFTS: [GiftSpec; 6] = [
    GiftSpec { deg: 200.0, dist: 1.20, size: (0.55, 0.42, 0.50), yaw: 25.0, color: (150.0, 100.0, 210.0), rib: GOLD, delay: 0.00 },
    GiftSpec { deg: 250.0, dist: 1.05, size: (0.42, 0.55, 0.42), yaw: -15.0, color: (60.0, 170.0, 90.0), rib: RED, delay: 0.25 },
    GiftSpec { deg: 320.0, dist: 1.30, size: (0.60, 0.40, 0.50), yaw: 40.0, color: RED, rib: GOLD, delay: 0.50 },
    GiftSpec { deg: 10.0, dist: 1.20, size: (0.45, 0.35, 0.45), yaw: 10.0, color: (60.0, 100.0, 230.0), rib: RED, delay: 0.75 },
    GiftSpec { deg: 80.0, dist: 1.25, size: (0.50, 0.45, 0.50), yaw: -30.0, color: (235.0, 120.0, 40.0), rib: GOLD, delay: 1.00 },
    GiftSpec { deg: 140.0, dist: 1.10, size: (0.38, 0.30, 0.38), yaw: 20.0, color: RED, rib: GOLD, delay: 1.25 },
];

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(if seed == 0 { 0x9E37_79B9_7F4A_7C15 } else { seed })
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / ((1u64 << 53) as f64)
    }

    fn range(&mut self, a: f64, b: f64) -> f64 {
        a + (b - a) * self.f64()
    }

    fn normal(&mut self) -> f64 {
        let u1 = self.f64().max(1e-12);
        let u2 = self.f64();
        (-2.0 * u1.ln()).sqrt() * (2.0 * PI * u2).cos()
    }
}

#[derive(Clone, Copy)]
struct Vec3 {
    x: f64,
    y: f64,
    z: f64,
}

impl Vec3 {
    fn rot_y(self, angle: f64) -> Self {
        let (s, c) = angle.sin_cos();
        Self {
            x: self.x * c + self.z * s,
            y: self.y,
            z: -self.x * s + self.z * c,
        }
    }
}

struct PointItem {
    pos: Vec3,
    col: Col,
    t0: f64,
}

struct ScreenSnow {
    nx: f64,
    ny: f64,
    speed: f64,
    drift: f64,
    phase: f64,
    ch: char,
    bright: u8,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct AsciiCell {
    pub ch: char,
    pub fg: Option<(u8, u8, u8)>,
    pub bg: Option<(u8, u8, u8)>,
}

#[derive(Clone, Debug)]
pub struct TreeConfig {
    pub fps: u32,
    pub speed: f64,
    pub snow_count: usize,
}

impl Default for TreeConfig {
    fn default() -> Self {
        Self {
            fps: 30,
            speed: 1.0,
            snow_count: NSNOW_BASE,
        }
    }
}

pub struct TreeAnim {
    pub cfg: TreeConfig,
    points: Vec<PointItem>,
    snow: Vec<ScreenSnow>,
    rng: Rng,
    t: f64,
    angle: f64,
    last_area: usize,
}

fn tree_radius(h: f64) -> f64 {
    let frac = (h * TIERS).rem_euclid(1.0);
    TREE_RADIUS * (1.0 - h) * (0.62 + 0.38 * (1.0 - frac))
}

impl TreeAnim {
    pub fn new(cfg: TreeConfig) -> Self {
        let mut rng = Rng::new(7);
        let points = build_scene(&mut rng);
        let initial_snow = cfg.snow_count.clamp(20, 2500);
        let mut snow = Vec::with_capacity(initial_snow);
        for i in 0..initial_snow {
            snow.push(ScreenSnow {
                nx: rng.f64(),
                ny: rng.f64(),
                speed: rng.range(0.05, 0.18),
                drift: rng.range(0.01, 0.04),
                phase: rng.range(0.0, 2.0 * PI),
                ch: if i % 4 == 0 { '*' } else { '.' },
                bright: rng.range(160.0, 245.0) as u8,
            });
        }
        Self {
            cfg,
            points,
            snow,
            rng,
            t: 0.0,
            angle: 0.0,
            last_area: 0,
        }
    }

    pub fn interval_ms(&self) -> u64 {
        (1000 / self.cfg.fps.max(1) as u64).max(1)
    }

    fn sync_snow_to_term(&mut self, cols: usize, rows: usize) {
        let area = cols.max(1) * rows.max(1);
        if area == self.last_area {
            return;
        }
        self.last_area = area;
        let target = ((area / 65) + self.cfg.snow_count / 3).clamp(80, 2500);
        while self.snow.len() < target {
            let i = self.snow.len();
            self.snow.push(ScreenSnow {
                nx: self.rng.f64(),
                ny: self.rng.f64(),
                speed: self.rng.range(0.05, 0.18),
                drift: self.rng.range(0.01, 0.04),
                phase: self.rng.range(0.0, 2.0 * PI),
                ch: if i % 4 == 0 { '*' } else { '.' },
                bright: self.rng.range(160.0, 245.0) as u8,
            });
        }
        if self.snow.len() > target {
            self.snow.truncate(target);
        }
    }

    pub fn tick_dt(&mut self, raw_dt: f64) {
        let dt = raw_dt.clamp(0.0, 0.25) * self.cfg.speed.max(0.05);
        self.t += dt;
        self.angle += dt * 0.5;

        for fl in &mut self.snow {
            fl.ny += fl.speed * dt;
            fl.nx += (self.t * 1.3 + fl.phase).sin() * fl.drift * dt;
            if fl.nx < 0.0 {
                fl.nx += 1.0;
            } else if fl.nx >= 1.0 {
                fl.nx -= 1.0;
            }
            if fl.ny > 1.0 {
                fl.ny -= 1.0;
                fl.nx = self.rng.f64();
            }
        }
    }

    pub fn render_for_term(&mut self, out_cols: usize, out_rows: usize, out: &mut [AsciiCell]) {
        if out_cols == 0 || out_rows == 0 || out.len() < out_cols * out_rows {
            return;
        }
        self.sync_snow_to_term(out_cols, out_rows);
        out.fill(AsciiCell {
            ch: ' ',
            fg: None,
            bg: Some((0, 0, 0)),
        });

        let mut tree_grid = vec![
            AsciiCell {
                ch: ' ',
                fg: None,
                bg: Some((0, 0, 0)),
            };
            TREE_COLS * TREE_ROWS
        ];

        let w = (TREE_COLS as f64) * CW;
        let h = (TREE_ROWS as f64) * CH;
        let (tilt_s, tilt_c) = TILT.sin_cos();

        let project_pt = |p: Vec3| -> Option<(f64, f64, f64)> {
            let r = p.rot_y(self.angle);
            let y = r.y * tilt_c - r.z * tilt_s;
            let z = r.y * tilt_s + r.z * tilt_c;
            let denom = CAM_DIST - z;
            if denom <= 0.1 {
                return None;
            }
            let k = FOCAL / denom;
            let sx = w * 0.5 + r.x * k;
            let sy = h * 0.5 - y * k;
            Some((sx, sy, z))
        };

        struct Projected {
            idx: usize,
            cx: usize,
            cy: usize,
            z: f64,
        }

        let mut vis: Vec<Projected> = Vec::with_capacity(self.points.len());
        for (i, pt) in self.points.iter().enumerate() {
            if pt.t0 > self.t {
                continue;
            }
            if let Some((sx, sy, z)) = project_pt(pt.pos) {
                let cx = (sx / CW).floor() as isize;
                let cy = (sy / CH).floor() as isize;
                if cx >= 0 && cx < TREE_COLS as isize && cy >= 0 && cy < TREE_ROWS as isize {
                    vis.push(Projected {
                        idx: i,
                        cx: cx as usize,
                        cy: cy as usize,
                        z,
                    });
                }
            }
        }

        vis.sort_by(|a, b| a.z.total_cmp(&b.z));

        for item in vis {
            let cell = item.cy * TREE_COLS + item.cx;
            let shade = (0.55 + 0.45 * (item.z + 2.2) / 4.4).clamp(0.55, 1.0);
            let c = self.points[item.idx].col;
            let fg = (
                (c.0 * shade).clamp(0.0, 255.0) as u8,
                (c.1 * shade).clamp(0.0, 255.0) as u8,
                (c.2 * shade).clamp(0.0, 255.0) as u8,
            );
            // Тёмный фон того же цвета (как в оригинале: ~97/256 от яркости штриха)
            let bg = (
                ((fg.0 as u16 * 97) >> 8) as u8,
                ((fg.1 as u16 * 97) >> 8) as u8,
                ((fg.2 as u16 * 97) >> 8) as u8,
            );
            tree_grid[cell] = AsciiCell {
                ch: GLYPH_CHARS[item.idx % GLYPH_CHARS.len()],
                fg: Some(fg),
                bg: Some(bg),
            };
        }

        // Масштабируем так, чтобы ёлка была крупной (занимала ~86% высоты окна),
        // с поправкой на высоту символа консоли (~1.85x), но не сжималась в точку.
        let char_aspect = 1.85_f64;
        let target_h = ((out_rows as f64) * 0.88).max(8.0);
        let target_w = (target_h * ((TREE_COLS as f64) / (TREE_ROWS as f64)) * char_aspect)
            .min((out_cols as f64) * 0.96)
            .max(12.0);

        let draw_w = target_w.round().clamp(1.0, out_cols as f64) as usize;
        let draw_h = target_h.round().clamp(1.0, out_rows as f64) as usize;

        let off_x = out_cols.saturating_sub(draw_w) / 2;
        let off_y = out_rows.saturating_sub(draw_h) / 2;

        for dy in 0..draw_h {
            let sy = ((dy * TREE_ROWS) / draw_h).min(TREE_ROWS - 1);
            for dx in 0..draw_w {
                let sx = ((dx * TREE_COLS) / draw_w).min(TREE_COLS - 1);
                let cell = tree_grid[sy * TREE_COLS + sx];
                if cell.fg.is_some() {
                    out[(off_y + dy) * out_cols + (off_x + dx)] = cell;
                }
            }
        }

        // Снежинки по всему терминалу (не перекрывают саму ёлку)
        for fl in &self.snow {
            let x = ((fl.nx * out_cols as f64).floor() as usize).min(out_cols - 1);
            let y = ((fl.ny * out_rows as f64).floor() as usize).min(out_rows - 1);
            let idx = y * out_cols + x;
            if out[idx].fg.is_none() {
                out[idx] = AsciiCell {
                    ch: fl.ch,
                    fg: Some((fl.bright, fl.bright, fl.bright)),
                    bg: Some((0, 0, 0)),
                };
            }
        }
    }
}

fn build_scene(rng: &mut Rng) -> Vec<PointItem> {
    let mut pts = Vec::with_capacity(80_000);

    for _ in 0..42_000 {
        let r = 1.8 * rng.f64().sqrt();
        let a = rng.f64() * 2.0 * PI;
        let shade = 190.0 + rng.f64() * 60.0;
        pts.push(PointItem {
            pos: Vec3 { x: r * a.cos(), y: BASE_Y - 0.02, z: r * a.sin() },
            col: (shade * 0.85, shade * 0.93, shade),
            t0: r * 0.35,
        });
    }

    for _ in 0..180 {
        let a = rng.f64() * 2.0 * PI;
        pts.push(PointItem {
            pos: Vec3 { x: 0.13 * a.cos(), y: BASE_Y + rng.f64() * 0.3, z: 0.13 * a.sin() },
            col: (110.0, 70.0, 40.0),
            t0: 0.2,
        });
    }

    for _ in 0..28_000 {
        let h = rng.f64().powf(0.85);
        let a = rng.f64() * 2.0 * PI;
        let r = tree_radius(h) * (1.0 - rng.f64().powi(3) * 0.85);
        let k = rng.f64();
        pts.push(PointItem {
            pos: Vec3 { x: r * a.cos(), y: BASE_Y + h * TREE_HEIGHT, z: r * a.sin() },
            col: (15.0 + 35.0 * k, 105.0 + 125.0 * k, 25.0 + 40.0 * k),
            t0: 0.4 + h * 2.8 + rng.f64() * 0.25,
        });
    }

    let garland_n = 4_200;
    let mut hs: Vec<f64> = (0..garland_n).map(|_| rng.range(0.07, 0.90)).collect();
    hs.sort_by(|a, b| a.total_cmp(b));
    for h in hs {
        let ang = h * 5.5 * 2.0 * PI;
        let r = tree_radius(h) * 1.04;
        let mul = rng.range(0.8, 1.1);
        pts.push(PointItem {
            pos: Vec3 {
                x: r * ang.cos(),
                y: BASE_Y + h * TREE_HEIGHT + rng.range(-0.02, 0.02),
                z: r * ang.sin(),
            },
            col: (RED.0 * mul, RED.1 * mul, RED.2 * mul),
            t0: 3.4 + (h - 0.07) * 2.2,
        });
    }

    for i in 0..20 {
        let h = rng.range(0.08, 0.85);
        let a = rng.range(0.0, 2.0 * PI);
        let r = tree_radius(h) * 0.97;
        let center = Vec3 {
            x: r * a.cos(),
            y: BASE_Y + h * TREE_HEIGHT - 0.03,
            z: r * a.sin(),
        };
        let col = BAUBLES[i % BAUBLES.len()];
        let t0 = 4.6 + i as f64 * 0.12;
        for _ in 0..320 {
            let mut v = Vec3 { x: rng.normal(), y: rng.normal(), z: rng.normal() };
            let len = (v.x * v.x + v.y * v.y + v.z * v.z).sqrt().max(1e-9);
            v.x = center.x + (v.x / len) * 0.1;
            v.y = center.y + (v.y / len) * 0.1;
            v.z = center.z + (v.z / len) * 0.1;
            pts.push(PointItem { pos: v, col, t0 });
        }
    }

    let cy = BASE_Y + TREE_HEIGHT + 0.13;
    let mut star_added = 0;
    while star_added < 1_000 {
        let x = rng.range(-1.0, 1.0);
        let y = rng.range(-1.0, 1.0);
        let ang = y.atan2(x);
        let rad = x.hypot(y);
        let sector = 2.0 * PI / 5.0;
        let half_sec = PI / 5.0;
        let d = ((ang - PI / 2.0 + half_sec).rem_euclid(sector) - half_sec).abs();
        let max_r = 1.0 + (0.42 - 1.0) * d / half_sec;
        if rad <= max_r {
            pts.push(PointItem {
                pos: Vec3 { x: x * 0.19, y: cy + y * 0.19, z: rng.range(-0.04, 0.04) },
                col: (255.0, 215.0, 80.0),
                t0: 4.2,
            });
            star_added += 1;
        }
    }

    for g in &GIFTS {
        let a = g.deg.to_radians();
        let yaw = g.yaw.to_radians();
        let (sx, sy, sz) = g.size;
        let base = Vec3 {
            x: g.dist * a.cos(),
            y: BASE_Y + sy * 0.5,
            z: g.dist * a.sin(),
        };
        let areas = [sy * sz, sy * sz, sx * sz, sx * sz, sx * sy, sx * sy];
        let total_area: f64 = areas.iter().sum();
        let w = 0.06 * (sx + sz);

        for _ in 0..4_200 {
            let mut r_pick = rng.f64() * total_area;
            let mut face = 5usize;
            for (idx, area) in areas.iter().enumerate() {
                if r_pick <= *area {
                    face = idx;
                    break;
                }
                r_pick -= *area;
            }
            let mut p = Vec3 {
                x: rng.range(-0.5, 0.5) * sx,
                y: rng.range(-0.5, 0.5) * sy,
                z: rng.range(-0.5, 0.5) * sz,
            };
            let mut nrm = (0.0, 0.0, 0.0);
            let sign = if face % 2 == 1 { 1.0 } else { -1.0 };
            match face / 2 {
                0 => {
                    p.x = sign * sx * 0.5;
                    nrm.0 = sign;
                }
                1 => {
                    p.y = sign * sy * 0.5;
                    nrm.1 = sign;
                }
                _ => {
                    p.z = sign * sz * 0.5;
                    nrm.2 = sign;
                }
            }

            let is_rib = (p.x.abs() < w && nrm.0 == 0.0) || (p.z.abs() < w && nrm.2 == 0.0);
            let base_c = if is_rib { g.rib } else { g.color };
            let mul = rng.range(0.85, 1.1);
            let t0 = 5.4 + g.delay + (p.y / sy + 0.5) * 0.4 + if is_rib { 0.35 } else { 0.0 };
            let rot_p = p.rot_y(yaw);
            pts.push(PointItem {
                pos: Vec3 { x: rot_p.x + base.x, y: rot_p.y + base.y, z: rot_p.z + base.z },
                col: (base_c.0 * mul, base_c.1 * mul, base_c.2 * mul),
                t0,
            });
        }

        for sgn in [-1.0, 1.0] {
            let bow_c = Vec3 { x: sgn * 0.07, y: sy * 0.5 + 0.03, z: 0.0 };
            let t0 = 6.6 + g.delay;
            for _ in 0..50 {
                let mut v = Vec3 { x: rng.normal(), y: rng.normal(), z: rng.normal() };
                let len = (v.x * v.x + v.y * v.y + v.z * v.z).sqrt().max(1e-9);
                v.x = bow_c.x + (v.x / len) * 0.055;
                v.y = bow_c.y + (v.y / len) * 0.055;
                v.z = bow_c.z + (v.z / len) * 0.055;
                let rot_v = v.rot_y(yaw);
                pts.push(PointItem {
                    pos: Vec3 { x: rot_v.x + base.x, y: rot_v.y + base.y, z: rot_v.z + base.z },
                    col: g.rib,
                    t0,
                });
            }
        }
    }

    pts
}