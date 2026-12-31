//! Pure-Rust native Fruit Ninja (zero WebView, zero WASM).
use crate::gl::{Color, Renderer};
use std::path::PathBuf;

struct Rng(u64);
impl Rng {
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn f32(&mut self) -> f32 {
        (self.next_u64() as u32) as f32 / (u32::MAX as f32)
    }
    fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + self.f32() * (hi - lo)
    }
}

#[derive(Clone, Copy)]
struct FruitKind {
    outer: Color,
    inner: Color,
    r: f32,
    bomb: bool,
}

const KINDS: [FruitKind; 6] = [
    FruitKind { outer: Color::hex(0x2e7d32), inner: Color::hex(0xe55353), r: 30.0, bomb: false }, // watermelon
    FruitKind { outer: Color::hex(0xf59e0b), inner: Color::hex(0xfcd34d), r: 24.0, bomb: false }, // orange
    FruitKind { outer: Color::hex(0x84cc16), inner: Color::hex(0xd9f99d), r: 23.0, bomb: false }, // lime
    FruitKind { outer: Color::hex(0xef4444), inner: Color::hex(0xfee2e2), r: 22.0, bomb: false }, // apple
    FruitKind { outer: Color::hex(0x8b5cf6), inner: Color::hex(0xddd6fe), r: 21.0, bomb: false }, // plum
    FruitKind { outer: Color::hex(0x2a2a2a), inner: Color::hex(0xe57373), r: 24.0, bomb: true },  // bomb
];

struct Entity {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    kind: FruitKind,
    sliced: bool,
    half_dir: f32, // 0 = whole, -1/+1 = sliced halves
}

struct Particle {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    r: f32,
    life: f32,
    color: Color,
}

struct TrailPt {
    x: f32,
    y: f32,
    life: f32,
}

pub struct FruitGame {
    pub score: i32,
    pub best: i32,
    pub lives: i32,
    pub game_over: bool,
    pub combo_text: String,
    combo_life: f32,
    spawn_timer: f32,
    entities: Vec<Entity>,
    particles: Vec<Particle>,
    trail: Vec<TrailPt>,
    last_touch: Option<(f32, f32)>,
    swipe_cuts: i32,
    rng: Rng,
    save_path: Option<PathBuf>,
}

impl FruitGame {
    pub fn new(data_dir: &str) -> Self {
        let save_path = if data_dir.is_empty() {
            None
        } else {
            Some(PathBuf::from(data_dir).join("fruit_best.txt"))
        };
        let best = save_path
            .as_ref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|s| s.trim().parse::<i32>().ok())
            .unwrap_or(0);
        Self {
            score: 0,
            best,
            lives: 3,
            game_over: false,
            combo_text: String::new(),
            combo_life: 0.0,
            spawn_timer: 0.35,
            entities: Vec::new(),
            particles: Vec::new(),
            trail: Vec::new(),
            last_touch: None,
            swipe_cuts: 0,
            rng: Rng(0x9E37_79B9_7F4A_7C15 ^ (best as u64 + 1337)),
            save_path,
        }
    }

    pub fn reset(&mut self) {
        self.score = 0;
        self.lives = 3;
        self.game_over = false;
        self.combo_text.clear();
        self.combo_life = 0.0;
        self.spawn_timer = 0.4;
        self.entities.clear();
        self.particles.clear();
        self.trail.clear();
        self.last_touch = None;
        self.swipe_cuts = 0;
    }

    fn save_best(&mut self) {
        if self.score > self.best {
            self.best = self.score;
            if let Some(p) = &self.save_path {
                let _ = std::fs::write(p, self.best.to_string());
            }
        }
    }

    pub fn tick(&mut self, dt: f32, w: f32, h: f32) {
        let dt = dt.clamp(0.001, 0.05);
        if self.combo_life > 0.0 {
            self.combo_life -= dt;
        }
        self.trail.retain_mut(|t| {
            t.life -= dt * 4.5;
            t.life > 0.0
        });
        let gravity = 760.0;
        self.particles.retain_mut(|p| {
            p.x += p.vx * dt;
            p.y += p.vy * dt;
            p.vy += gravity * 0.6 * dt;
            p.life -= dt * 1.4;
            p.life > 0.0
        });

        if !self.game_over {
            self.spawn_timer -= dt;
            if self.spawn_timer <= 0.0 {
                let count = if self.rng.f32() < 0.35 { 3 } else if self.rng.f32() < 0.7 { 2 } else { 1 };
                for _ in 0..count {
                    let is_bomb = self.rng.f32() < 0.16 && self.score >= 3;
                    let idx = if is_bomb { 5 } else { (self.rng.next_u64() as usize) % 5 };
                    let kind = KINDS[idx];
                    let x = self.rng.range(48.0, (w - 48.0).max(80.0));
                    let dir = if x < w * 0.5 { 1.0 } else { -1.0 };
                    let vx = dir * self.rng.range(20.0, 95.0);
                    let vy = -self.rng.range(h * 0.85, h * 1.08).clamp(560.0, 860.0);
                    self.entities.push(Entity {
                        x,
                        y: h + kind.r + 10.0,
                        vx,
                        vy,
                        kind,
                        sliced: false,
                        half_dir: 0.0,
                    });
                }
                self.spawn_timer = self.rng.range(0.85, 1.45);
            }
        }

        let mut missed = 0;
        self.entities.retain_mut(|e| {
            e.x += e.vx * dt;
            e.y += e.vy * dt;
            e.vy += gravity * dt;
            if e.y > h + 90.0 && e.vy > 0.0 {
                if !e.sliced && !e.kind.bomb && !self.game_over {
                    missed += 1;
                }
                return false;
            }
            true
        });

        if missed > 0 {
            self.lives = (self.lives - missed).max(0);
            if self.lives == 0 {
                self.game_over = true;
                self.save_best();
            }
        }
    }

    pub fn touch(&mut self, action: i32, x: f32, y: f32) {
        match action {
            0 => {
                self.last_touch = Some((x, y));
                self.swipe_cuts = 0;
                self.trail.push(TrailPt { x, y, life: 1.0 });
            }
            2 => {
                if let Some((lx, ly)) = self.last_touch {
                    self.trail.push(TrailPt { x, y, life: 1.0 });
                    if !self.game_over {
                        self.slice_segment(lx, ly, x, y);
                    }
                }
                self.last_touch = Some((x, y));
            }
            _ => {
                self.last_touch = None;
                self.swipe_cuts = 0;
            }
        }
    }

    fn slice_segment(&mut self, x0: f32, y0: f32, x1: f32, y1: f32) {
        let mut spawned = Vec::new();
        for i in 0..self.entities.len() {
            if self.entities[i].sliced {
                continue;
            }
            let e = &self.entities[i];
            if seg_circle_hit(x0, y0, x1, y1, e.x, e.y, e.kind.r + 12.0) {
                let kind = e.kind;
                let ex = e.x;
                let ey = e.y;
                let evx = e.vx;
                let evy = e.vy;
                self.entities[i].sliced = true;
                if kind.bomb {
                    self.game_over = true;
                    self.lives = 0;
                    self.save_best();
                    for _ in 0..22 {
                        let a = self.rng.range(0.0, std::f32::consts::TAU);
                        let sp = self.rng.range(90.0, 290.0);
                        self.particles.push(Particle {
                            x: ex,
                            y: ey,
                            vx: a.cos() * sp,
                            vy: a.sin() * sp,
                            r: self.rng.range(4.0, 10.0),
                            life: 1.0,
                            color: Color::hex(0xe57373),
                        });
                    }
                    return;
                }
                self.score += 1;
                self.swipe_cuts += 1;
                if self.swipe_cuts >= 2 {
                    self.score += 1;
                    self.combo_text = format!("Комбо x{}!", self.swipe_cuts);
                    self.combo_life = 0.9;
                }
                self.save_best();
                self.entities[i].half_dir = -1.0;
                self.entities[i].vx = evx - 95.0;
                self.entities[i].vy = evy - 60.0;
                spawned.push(Entity {
                    x: ex,
                    y: ey,
                    vx: evx + 95.0,
                    vy: evy - 60.0,
                    kind,
                    sliced: true,
                    half_dir: 1.0,
                });
                for _ in 0..10 {
                    let a = self.rng.range(0.0, std::f32::consts::TAU);
                    let sp = self.rng.range(70.0, 220.0);
                    self.particles.push(Particle {
                        x: ex,
                        y: ey,
                        vx: a.cos() * sp,
                        vy: a.sin() * sp - 40.0,
                        r: self.rng.range(3.0, 7.0),
                        life: 0.9,
                        color: kind.inner,
                    });
                }
            }
        }
        self.entities.extend(spawned);
    }

    pub fn render(&self, r: &mut Renderer) {
        let w = r.dp_w();
        let h = r.dp_h();
        r.clear(Color::hex(0x141010));

        // Top HUD bar
        r.rect(0.0, 0.0, w, 58.0, 0.0, Color::hex(0x1e1e1e));
        r.rect_bordered(14.0, 12.0, 92.0, 34.0, 12.0, Color::hex(0x272727), 1.0, Color::hex(0x323232));
        r.text_centered("← Назад", 60.0, 34.0, 13.0, true, Color::hex(0xf2f2f2));
        r.text(&format!("{}", self.score), 124.0, 37.0, 22.0, true, Color::hex(0xe2e2e2));
        r.text(&format!("рекорд {}", self.best), 170.0, 35.0, 12.0, false, Color::hex(0x8f8f8f));

        // Lives
        for i in 0..3 {
            let lx = w - 26.0 - i as f32 * 22.0;
            let col = if i < self.lives { Color::hex(0xe57373) } else { Color::hex(0x333333) };
            r.circle(lx, 29.0, 6.5, col);
        }

        // Particles
        for p in &self.particles {
            let mut col = p.color;
            col.a = p.life.clamp(0.0, 1.0);
            r.circle(p.x, p.y, p.r * p.life.max(0.2), col);
        }

        // Fruits / bombs
        for e in &self.entities {
            if e.kind.bomb {
                r.circle(e.x, e.y, e.kind.r, Color::hex(0x202020));
                r.rect_bordered(
                    e.x - e.kind.r,
                    e.y - e.kind.r,
                    e.kind.r * 2.0,
                    e.kind.r * 2.0,
                    e.kind.r,
                    Color::hex(0x262626),
                    2.0,
                    Color::hex(0x555555),
                );
                r.circle(e.x + 8.0, e.y - e.kind.r - 3.0, 5.0, Color::hex(0xe57373));
            } else if e.half_dir == 0.0 {
                r.circle(e.x, e.y, e.kind.r, e.kind.outer);
                r.circle(e.x - e.kind.r * 0.28, e.y - e.kind.r * 0.28, e.kind.r * 0.24, Color::rgba(255, 255, 255, 55));
            } else {
                r.circle(e.x, e.y, e.kind.r * 0.72, e.kind.outer);
                r.circle(e.x, e.y, e.kind.r * 0.56, e.kind.inner);
            }
        }

        // Blade trail
        for pair in self.trail.windows(2) {
            let a = pair[1].life.clamp(0.0, 1.0);
            r.line(
                pair[0].x,
                pair[0].y,
                pair[1].x,
                pair[1].y,
                2.5 + 6.0 * a,
                Color::rgba(226, 226, 226, (a * 210.0) as u8),
            );
        }

        if self.combo_life > 0.0 {
            r.text_centered(&self.combo_text, w * 0.5, 118.0, 22.0, true, Color::hex(0xa8d5a2));
        }

        if self.game_over {
            r.rect(0.0, 0.0, w, h, 0.0, Color::rgba(0, 0, 0, 165));
            let mw = (w - 48.0).min(320.0);
            let mx = (w - mw) * 0.5;
            let my = h * 0.5 - 92.0;
            r.rect_bordered(mx, my, mw, 184.0, 22.0, Color::hex(0x1e1e1e), 1.0, Color::hex(0x323232));
            r.text_centered("Игра окончена", w * 0.5, my + 46.0, 21.0, true, Color::hex(0xf2f2f2));
            r.text_centered(&format!("Счёт: {} · Рекорд: {}", self.score, self.best), w * 0.5, my + 82.0, 14.0, false, Color::hex(0x8f8f8f));
            r.rect(mx + 20.0, my + 114.0, mw - 40.0, 48.0, 14.0, Color::hex(0xe2e2e2));
            r.text_centered("Заново", w * 0.5, my + 144.0, 15.0, true, Color::hex(0x121212));
        }
    }

    pub fn game_over_retry_hit(&self, x: f32, y: f32, w: f32, h: f32) -> bool {
        if !self.game_over {
            return false;
        }
        let mw = (w - 48.0).min(320.0);
        let mx = (w - mw) * 0.5;
        let my = h * 0.5 - 92.0;
        x >= mx + 20.0 && x <= mx + mw - 20.0 && y >= my + 114.0 && y <= my + 162.0
    }
}

fn seg_circle_hit(x0: f32, y0: f32, x1: f32, y1: f32, cx: f32, cy: f32, r: f32) -> bool {
    let dx = x1 - x0;
    let dy = y1 - y0;
    let len2 = dx * dx + dy * dy;
    let t = if len2 < 0.0001 {
        0.0
    } else {
        (((cx - x0) * dx + (cy - y0) * dy) / len2).clamp(0.0, 1.0)
    };
    let px = x0 + t * dx;
    let py = y0 + t * dy;
    (px - cx) * (px - cx) + (py - cy) * (py - cy) <= r * r
}
