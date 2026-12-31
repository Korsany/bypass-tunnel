//! Игровая логика: порт FruitEngine из плагина. Никакой графики и платформенного кода.
use std::f32::consts::{PI, TAU};
use std::sync::atomic::{AtomicBool, Ordering};

pub static ENGLISH: AtomicBool = AtomicBool::new(false);
pub fn tr(ru: &'static str, en: &'static str) -> &'static str {
    if ENGLISH.load(Ordering::Relaxed) { en } else { ru }
}

#[derive(Clone)]
pub struct Rng(u64);
impl Rng {
    pub fn new(seed: u64) -> Self { Rng(seed.wrapping_mul(0x9E3779B97F4A7C15) | 1) }
    pub fn f(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }
    pub fn range(&mut self, a: f32, b: f32) -> f32 { a + (b - a) * self.f() }
    pub fn int(&mut self, a: usize, b: usize) -> usize { a + ((self.f() * (b - a + 1) as f32) as usize).min(b - a) }
    pub fn sign(&mut self) -> f32 { if self.f() < 0.5 { -1.0 } else { 1.0 } }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind { Watermelon, Orange, Apple, Banana, Kiwi, Coconut, Pineapple, Lemon, Pomegranate, Freeze, Frenzy, Double, Bomb }
impl Kind {
    pub const ALL: [Kind; 13] = [Kind::Watermelon, Kind::Orange, Kind::Apple, Kind::Banana, Kind::Kiwi, Kind::Coconut,
        Kind::Pineapple, Kind::Lemon, Kind::Pomegranate, Kind::Freeze, Kind::Frenzy, Kind::Double, Kind::Bomb];
    fn radius(self) -> f32 {
        use Kind::*;
        match self { Watermelon => 49., Orange => 37., Apple => 40., Banana => 41., Kiwi => 33., Coconut => 41., Pineapple => 44.,
            Lemon => 35., Pomegranate => 51., Bomb => 38., Freeze | Frenzy | Double => 43. }
    }
    pub fn juice(self) -> u32 {
        use Kind::*;
        match self { Watermelon => 0xFF4449, Orange => 0xFF8A18, Apple => 0xFF6870, Banana => 0xFFC44E, Kiwi => 0xB9ED45,
            Coconut => 0xF9EEE2, Pineapple => 0xFFCC31, Lemon => 0xFFEF44, Pomegranate => 0xFF3174, Freeze => 0x75F3FF,
            Frenzy => 0xFF5982, Double => 0xFFD341, Bomb => 0xFF913C }
    }
    fn regular(self) -> bool { (self as usize) < 8 }
}
const REGULAR: [Kind; 8] = [Kind::Watermelon, Kind::Orange, Kind::Apple, Kind::Banana, Kind::Kiwi, Kind::Coconut, Kind::Pineapple, Kind::Lemon];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode { Classic, Zen, Arcade, Free }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Snd { Start, Whoosh, Squish(u8), Combo, Fuse, Boom, Miss, Crunch, Over }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Haptic { Cut, Combo, Boom }

#[derive(Clone)]
pub struct Body {
    pub kind: Kind,
    pub x: f32, pub y: f32, pub r: f32, pub vx: f32, pub vy: f32,
    pub angle: f32, pub spin: f32,
    pub side: i8,
    pub hits: u32,
    last_cut: f64,
    armed: bool,
    spark: f32,
    last_dir: f32,
    last_speed: f32,
}
impl Body {
    fn new(kind: Kind, x: f32, y: f32, r: f32, vx: f32, vy: f32, angle: f32, spin: f32) -> Self {
        Body { kind, x, y, r, vx, vy, angle, spin, side: 0, hits: 0, last_cut: -1000.0, armed: true, spark: 0.0,
            last_dir: 0.0, last_speed: 0.0 }
    }
    fn fly(&mut self, dt: f32, g: f32) {
        self.x += self.vx * dt;
        self.y += (self.vy + 0.5 * g * dt) * dt;
        self.vy += g * dt;
        self.angle = (self.angle + self.spin * dt) % 360.0;
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum P { Drop, Spark, Smoke, Chip, Petal, Ember, Ice, Gold, Violet, Steel }

pub struct Particle {
    pub kind: P, pub color: u32,
    pub x: f32, pub y: f32, pub r: f32, pub vx: f32, pub vy: f32,
    pub life: f32, pub span: f32,
}
pub struct Stain { pub x: f32, pub y: f32, pub r: f32, pub angle: f32, pub color: u32, pub life: f32, pub span: f32, pub variant: usize }
pub struct Slash { pub x: f32, pub y: f32, pub r: f32, pub angle: f32, pub ring: Option<u32>, pub life: f32, pub span: f32 }

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tone { Combo, Bonus, Bad, Ice, Shield, Blitz }
pub struct Label { pub tone: Tone, pub text: String, pub x: f32, pub y: f32, pub life: f32, id: u32 }

pub struct BombScene { pub x: f32, pub y: f32, pub r: f32, pub angle: f32, pub age: f32, pub fuse: f32, pub duration: f32, pub detonated: bool }
pub struct Scorch { pub x: f32, pub y: f32, pub r: f32, pub life: f32 }

pub const BLITZ_STEPS: [u32; 4] = [3, 5, 7, 10];

pub struct Engine {
    pub w: f32, pub h: f32, g: f32,
    rng: Rng, fx: Rng,
    pub mode: Mode, pub over: bool, pub bombed: bool, finished: bool,
    pub fruits: Vec<Body>, pub halves: Vec<Body>, pub flung: Vec<Body>,
    pub particles: Vec<Particle>, pub stains: Vec<Stain>, pub slashes: Vec<Slash>,
    pub labels: Vec<Label>, pub scorches: Vec<Scorch>,
    pub trail: Vec<(f32, f32, f32)>,
    pub bomb: Option<BombScene>,
    pub sounds: Vec<(Snd, f32)>, pub haptics: Vec<Haptic>,
    pub lives: i32, pub score: u32, pub best_combo: u32, pub sliced: u32, pub blade_peak: u32,
    pub blade: usize,
    pub remaining: f32, pub elapsed: f32, pub flash: f32,
    pub freeze: f32, pub frenzy: f32, pub double: f32, pub slow: f32,
    pub ice_wait: f32, pub ice_left: f32, pub sakura_wait: f32,
    pub blitz_on: bool, pub blitz_count: u32, pub blitz_level: usize, pub blitz_left: f32,
    pub free_bombs: bool,
    half_point: u32, fire_hits: u32,
    shake: f32, shake_peak: f32, shake_time: f32, pub shake_x: f32, pub shake_y: f32, hit_stop: f32,
    combo: u32, combo_paid: u32, combo_label: u32, label_seq: u32,
    finger: Option<(f32, f32, f64)>,
    first_cut: f64, whoosh: f64, last_ember: f64, squish: f32, fuse_snd: f32,
    wave: f32, wave_count: usize, rush: f32, next_power: f32, next_gem: f32,
    specials: Vec<Kind>,
    feedback: u8,
}

fn tick(t: f32, dt: f32) -> f32 { if t > dt + 1e-6 { t - dt } else { 0.0 } }

impl Engine {
    pub fn new(w: f32, h: f32, seed: u64, mode: Mode, free_bombs: bool, blitz_on: bool, blade: usize) -> Self {
        let mut rng = Rng::new(seed);
        let next_power = rng.range(4.0, 6.5);
        let next_gem = rng.range(12.0, 22.0);
        Engine {
            w, h, g: 2.45 * h, fx: Rng::new(seed ^ 0xABCDEF), rng, mode, over: false, bombed: false, finished: false,
            fruits: vec![], halves: vec![], flung: vec![], particles: vec![], stains: vec![], slashes: vec![], labels: vec![],
            scorches: vec![], trail: vec![], bomb: None, sounds: vec![(Snd::Start, 1.0)], haptics: vec![],
            lives: if mode == Mode::Classic { 3 } else { 0 }, score: 0, best_combo: 0, sliced: 0, blade_peak: 0, blade,
            remaining: match mode { Mode::Arcade => 60.0, Mode::Zen => 90.0, _ => 0.0 },
            elapsed: 0.0, flash: 0.0, freeze: 0.0, frenzy: 0.0, double: 0.0, slow: 0.0,
            ice_wait: 20.0, ice_left: 0.0, sakura_wait: 0.0, blitz_on, blitz_count: 0, blitz_level: 0, blitz_left: 0.0,
            free_bombs: mode == Mode::Free && free_bombs, half_point: 0, fire_hits: 0,
            shake: 0.0, shake_peak: 0.0, shake_time: 0.0, shake_x: 0.0, shake_y: 0.0, hit_stop: 0.0,
            combo: 0, combo_paid: 0, combo_label: 0, label_seq: 0, finger: None, first_cut: -1000.0, whoosh: -1000.0,
            last_ember: -1000.0, squish: -1.0, fuse_snd: -1.0, wave: 0.16, wave_count: 0, rush: 0.0, next_power, next_gem,
            specials: vec![], feedback: 0,
        }
    }

    pub fn set_free_bombs(&mut self, on: bool) {
        if self.mode != Mode::Free || self.over { return; }
        self.free_bombs = on;
        if !on {
            self.fruits.retain(|f| f.kind != Kind::Bomb);
            self.flung.retain(|f| f.kind != Kind::Bomb);
        }
    }

    pub fn finish_free(&mut self) -> bool {
        if self.mode != Mode::Free || self.over { return false; }
        self.finished = true;
        self.finish();
        true
    }

    fn play(&mut self, s: Snd, rate: f32) { self.sounds.push((s, rate)); }

    fn finish(&mut self) {
        self.over = true;
        self.finger = None;
        if !self.bombed { self.play(Snd::Over, 1.0); }
    }

    fn impact(&mut self, amplitude: f32, hold: f32) {
        self.hit_stop = self.hit_stop.max(hold);
        if amplitude >= self.shake {
            self.shake = amplitude;
            self.shake_peak = amplitude;
            self.shake_time = 0.0;
        }
    }

    fn camera(&mut self, dt: f32) {
        if self.shake == 0.0 { return; }
        self.shake_time += dt;
        let t = self.shake_time;
        if t >= 0.4 {
            self.shake = 0.0;
            self.shake_x = 0.0;
            self.shake_y = 0.0;
            return;
        }
        self.shake = self.shake_peak * (-12.0 * t).exp();
        self.shake_x = 10.5 * self.shake * (82.0 * t).sin();
        self.shake_y = -7.5 * self.shake * (61.0 * t).sin();
    }

    #[allow(clippy::too_many_arguments)]
    fn particle(&mut self, kind: P, color: u32, x: f32, y: f32, r: f32, vx: f32, vy: f32, span: f32) {
        if self.particles.len() >= 180 { self.particles.remove(0); }
        self.particles.push(Particle { kind, color, x, y, r, vx, vy, life: span, span });
    }

    fn burst(&mut self, kind: P, color: u32, x: f32, y: f32, n: usize, speed: (f32, f32), r: (f32, f32), span: (f32, f32)) {
        for _ in 0..n {
            let a = self.fx.range(-PI, PI);
            let v = self.fx.range(speed.0, speed.1);
            let (r, s) = (self.fx.range(r.0, r.1), self.fx.range(span.0, span.1));
            self.particle(kind, color, x, y, r, v * a.cos(), v * a.sin() - 100.0, s);
        }
    }

    fn launch(&mut self, kind: Kind, lane: usize, count: usize, side: i8) {
        let (w, h) = (self.w, self.h);
        let r = kind.radius() * self.rng.range(0.96, 1.04);
        let low = (0.165 * h).max(75.0 + r);
        let peak = self.rng.range(low, 0.312 * h);
        let (x, y, target);
        if side != 0 {
            y = self.rng.range(0.7, 0.94) * h;
            x = if side < 0 { -r } else { w + r };
            target = self.rng.range(0.38, 0.62) * w;
        } else {
            y = h + r + self.rng.range(0.0, 0.10 * h);
            let margin = (r + 6.0).max(w * 0.09);
            let t = if count > 1 { w * (lane as f32 + 0.5 + self.rng.range(-0.08, 0.08)) / count as f32 }
                    else { w * self.rng.range(0.21, 0.79) };
            target = t.max(margin).min((w - margin).max(margin));
            let drift = (w * 0.25).min(target - r).min(w - r - target).max(0.0);
            x = target + self.rng.range(-drift, drift);
        }
        let rise = (2.0 * (y - peak).max(1.0) / self.g).sqrt();
        let mut spin = self.rng.range(50.0, 205.0) * self.rng.sign();
        if kind == Kind::Bomb { spin *= 0.46; }
        let angle = self.rng.range(0.0, 360.0);
        let f = Body::new(kind, x, y, r, (target - x) / rise, -self.g * rise, angle, spin);
        self.fruits.push(f);
    }

    fn wave_now(&mut self) {
        let difficulty = (self.elapsed / 85.0).min(1.0);
        let ceiling = (1 + self.wave_count).min(3 + (4.0 * difficulty) as usize).min(6);
        let low = (1 + (2.25 * difficulty) as usize).min(ceiling);
        let count = self.rng.int(low, ceiling);
        let mut kinds: Vec<Kind> = (0..count).map(|_| REGULAR[self.rng.int(0, 7)]).collect();
        let bombs_allowed = matches!(self.mode, Mode::Classic | Mode::Arcade) || self.free_bombs;
        if self.mode == Mode::Arcade && self.elapsed >= self.next_power {
            if self.specials.is_empty() {
                self.specials = vec![Kind::Freeze, Kind::Frenzy, Kind::Double];
                for i in (1..3).rev() {
                    let j = self.rng.int(0, i);
                    self.specials.swap(i, j);
                }
            }
            kinds[0] = self.specials.pop().unwrap();
            self.next_power = self.elapsed + self.rng.range(5.5, 9.0);
        } else if self.elapsed >= self.next_gem {
            kinds[0] = Kind::Pomegranate;
            self.next_gem = self.elapsed + self.rng.range(21.0, 32.0);
        } else if bombs_allowed && self.bomb.is_none() && self.wave_count >= 2 && count >= 2
            && self.frenzy <= 0.0
            && self.rng.f() < (0.28 + 0.35 * difficulty) * if self.blade == 5 { 0.5 } else { 1.0 } {
            kinds[0] = Kind::Bomb;
        }
        for i in (1..kinds.len()).rev() {
            let j = self.rng.int(0, i);
            kinds.swap(i, j);
        }
        for (i, k) in kinds.into_iter().enumerate() { self.launch(k, i, count, 0); }
        self.wave_count += 1;
        self.wave += self.rng.range(1.14, 1.57) * (1.0 - 0.45 * difficulty);
    }

    fn label(&mut self, tone: Tone, text: String, x: f32, y: f32) -> u32 {
        let edge = (0.42 * self.w).min(14.0 + text.chars().count() as f32 * 7.0);
        let x = x.min(self.w - edge).max(edge);
        let y = y.min(self.h - 38.0).max(159.0);
        self.label_seq += 1;
        self.labels.push(Label { tone, text, x, y, life: 0.92, id: self.label_seq });
        if self.labels.len() > 10 { self.labels.remove(0); }
        self.label_seq
    }

    fn juice(&mut self, f: &Body, x: f32, y: f32, angle: f32, swipe: f32) {
        self.slashes.push(Slash { x, y, r: f.r, angle, ring: None, life: 0.14, span: 0.14 });
        if self.stains.len() >= 25 { self.stains.remove(0); }
        let r = f.r * self.fx.range(0.68, 1.08);
        let variant = self.fx.int(0, 2);
        self.stains.push(Stain { x, y, r, angle, color: f.kind.juice(), life: 6.0, span: 6.0, variant });
        let n = self.fx.int(12, 20);
        for i in 0..n {
            let (theta, v, radius, life, lift) = if i < 5 {
                (angle + self.fx.range(-0.23, 0.23), self.fx.range(340.0, 590.0) + (0.085 * swipe).min(290.0),
                 self.fx.range(1.5, 3.4), self.fx.range(0.18, 0.45), 0.0)
            } else {
                (self.fx.range(-PI, PI), self.fx.range(85.0, 408.0), self.fx.range(2.4, 5.3), self.fx.range(0.36, 0.72), 115.0)
            };
            self.particle(P::Drop, f.kind.juice(), x, y, radius, v * theta.cos(), v * theta.sin() - lift, life);
        }
        let chip = match f.kind {
            Kind::Watermelon => Some(0x362322), Kind::Kiwi => Some(0x815022), Kind::Apple => Some(0x70AD32),
            Kind::Pineapple => Some(0xE79F26), Kind::Pomegranate => Some(0xAB0A24), _ => None,
        };
        if let Some(c) = chip { self.burst(P::Chip, c, x, y, 4, (100.0, 380.0), (2.0, 5.0), (0.43, 0.85)); }
        if self.elapsed - self.squish >= 0.032 {
            let s = Snd::Squish(self.fx.int(0, 2) as u8);
            self.play(s, 1.0);
            self.squish = self.elapsed;
        }
    }

    fn split(&mut self, f: &Body, angle: f32, swipe: f32) {
        let (tx, ty) = (angle.cos(), angle.sin());
        let (nx, ny) = (ty, -tx);
        let along = (0.089 * swipe).min(247.0);
        let radial = self.fx.range(135.0, 190.0) + (0.022 * swipe).min(78.0);
        let vx = 0.4 * f.vx + tx * along;
        let vy = 0.36 * f.vy + ty * along - 108.0;
        let rotation = angle.to_degrees() - 90.0;
        for side in [-1i8, 1] {
            let s = side as f32;
            let spin = s * self.fx.range(132.0, 320.0);
            let mut half = Body::new(f.kind, f.x + s * nx * 3.0, f.y + s * ny * 3.0, f.r,
                vx + nx * s * radial, vy + ny * s * radial, rotation, spin);
            half.side = side;
            self.halves.push(half);
        }
        while self.halves.len() > 36 { self.halves.remove(0); }
    }

    fn award(&mut self, mut points: u32) -> u32 {
        if self.blitz_level > 0 {
            let units = points * (2 + self.blitz_level as u32) + self.half_point;
            points = units >> 1;
            self.half_point = units & 1;
        }
        self.score += points;
        points
    }

    fn reset_blitz(&mut self) {
        self.blitz_count = 0;
        self.blitz_level = 0;
        self.blitz_left = 0.0;
    }

    fn blitz_combo(&mut self) {
        self.blitz_count += 1;
        self.blitz_left = 3.5;
        let level = self.blitz_level;
        if level == 4 || self.blitz_count < BLITZ_STEPS[level] { return; }
        self.blitz_level += 1;
        let bonus = 5 * self.blitz_level as u32;
        self.score += bonus;
        let name = [tr("БЛИЦ", "BLITZ"), tr("СУПЕРБЛИЦ", "SUPER BLITZ"), tr("МЕГАБЛИЦ", "MEGA BLITZ"),
            tr("УЛЬТРАБЛИЦ", "ULTRA BLITZ")][level];
        self.label(Tone::Blitz, format!("{name} +{bonus}!"), self.w * 0.5, (self.h * 0.36).max(197.0));
    }

    fn combo_hit(&mut self, x: f32, y: f32, ms: f64, mult: u32) {
        let window = if self.blade == 2 { 270.0 } else { 180.0 };
        if self.combo == 0 || ms - self.first_cut > window {
            self.combo = 0;
            self.combo_paid = 0;
            self.combo_label = 0;
            self.first_cut = ms;
        }
        self.combo += 1;
        if self.combo < 3 { return; }
        self.feedback = self.feedback.max(2);
        if self.combo >= 4 { self.impact(0.28, 0.05); }
        self.best_combo = self.best_combo.max(self.combo);
        if self.combo == 3 && self.blitz_on { self.blitz_combo(); }
        let mut base = if self.combo == 3 { 3 } else { 1 };
        if self.blade == 1 && self.combo == 4 { base += 2; }
        let bonus = self.award(base * mult);
        self.combo_paid += bonus;
        let old = self.combo_label;
        self.labels.retain(|l| l.id != old);
        let text = format!("{} ×{}  +{}", tr("Комбо", "Combo"), self.combo, self.combo_paid);
        self.combo_label = self.label(Tone::Combo, text, x, y - 43.0);
        self.play(Snd::Combo, (1.0 + 0.085 * (self.combo - 3) as f32).min(1.6));
    }

    fn fling_wave(&mut self, cx: f32, cy: f32) {
        let speed = 2.15 * self.w.hypot(self.h);
        let mut i = self.fruits.len();
        while i > 0 {
            i -= 1;
            let f = &self.fruits[i];
            if f.kind != Kind::Bomb && (f.x < -f.r || f.x > self.w + f.r || f.y < -f.r || f.y > self.h + f.r) { continue; }
            let mut f = self.fruits.remove(i);
            if f.hits > 0 { self.slow = 0.0; }
            let (mut dx, mut dy) = (f.x - cx, f.y - cy);
            let d = dx.hypot(dy);
            if d < 1e-3 {
                let a = self.fx.f() * TAU;
                dx = a.cos();
                dy = a.sin();
            } else {
                dx /= d;
                dy /= d;
            }
            let v = speed * self.fx.range(0.9, 1.1);
            f.vx = v * dx;
            f.vy = v * dy;
            f.spin = self.fx.range(920.0, 1510.0) * dx.signum();
            self.flung.push(f);
        }
    }

    fn bomb_tick(&mut self, dt: f32) {
        let Some(mut cue) = self.bomb.take() else { return };
        let prev = cue.age;
        cue.age = (prev + dt).min(cue.duration);
        if !cue.detonated && cue.age >= cue.fuse - 1e-5 {
            cue.age = cue.age.max(cue.fuse);
            cue.detonated = true;
            if self.scorches.len() >= 5 { self.scorches.remove(0); }
            self.scorches.push(Scorch { x: cue.x, y: cue.y, r: cue.r, life: 4.5 });
            self.burst(P::Ember, 0xFF9A2C, cue.x, cue.y, 45, (200.0, 800.0), (2.0, 5.0), (0.3, 0.8));
            self.burst(P::Smoke, 0x3E3438, cue.x, cue.y, 18, (30.0, 220.0), (14.0, 30.0), (0.5, 0.95));
            if self.mode != Mode::Classic {
                self.fling_wave(cue.x, cue.y);
                self.label(Tone::Bad, "−10".into(), cue.x, cue.y);
            }
            self.play(Snd::Boom, 1.0);
            self.haptics.push(Haptic::Boom);
        }
        if self.bombed && prev < cue.duration - 0.13 && cue.age >= cue.duration - 0.13 { self.play(Snd::Over, 1.0); }
        if cue.age < cue.duration - 1e-5 { self.bomb = Some(cue); }
    }

    fn sakura_save(&mut self, f: &Body) {
        self.sakura_wait = 30.0;
        self.feedback = self.feedback.max(1);
        self.play(Snd::Combo, 0.83);
        self.label(Tone::Shield, tr("Щит Сакуры", "Sakura shield").into(), f.x, f.y - 112.0);
        self.slashes.push(Slash { x: f.x, y: f.y, r: f.r, angle: 0.0, ring: Some(0xFFA8C9), life: 0.39, span: 0.39 });
        self.burst(P::Petal, 0xFF80B0, f.x, f.y, 13, (81.0, 229.0), (4.5, 8.5), (0.45, 0.92));
    }

    /// Обрабатывает удар по fruits[idx]. Возвращает true, если фрукт остался на поле (гранат).
    fn hit(&mut self, idx: usize, x: f32, y: f32, angle: f32, ms: f64, swipe: f32) -> bool {
        let f = self.fruits[idx].clone();
        if f.kind == Kind::Bomb {
            self.fruits.remove(idx);
            if self.blade == 2 && self.sakura_wait <= 0.0 {
                self.sakura_save(&f);
                return false;
            }
            let classic = self.mode == Mode::Classic;
            self.bomb = Some(BombScene { x: f.x, y: f.y, r: f.r, angle: f.angle, age: 0.0,
                fuse: if classic { 0.70 } else { 0.12 }, duration: if classic { 1.80 } else { 1.12 }, detonated: false });
            self.feedback = 0;
            self.combo = 0;
            self.finger = None;
            self.trail.clear();
            self.flash = 0.0;
            self.shake = 0.0;
            self.shake_x = 0.0;
            self.shake_y = 0.0;
            if classic {
                self.bombed = true;
                self.finish();
            } else {
                self.score = self.score.saturating_sub(10);
            }
            return false;
        }
        let mult = if self.double > 0.0 { 2 } else { 1 };
        self.feedback = self.feedback.max(1);
        if f.hits == 0 { self.sliced += 1; }
        self.juice(&f, x, y, angle, swipe);
        if self.blitz_on {
            let n = if self.blitz_level > 0 { 4 } else { 2 };
            self.burst(P::Gold, 0xFFE784, x, y, n, (148.0, 382.0), (1.4, 3.2), (0.14, 0.31));
        }
        if f.kind == Kind::Pomegranate {
            self.impact(0.21, 0.045);
            {
                let b = &mut self.fruits[idx];
                b.last_dir = angle;
                b.last_speed = swipe;
                b.hits += 1;
                b.armed = false;
                b.last_cut = ms;
                b.spin = if b.hits % 2 == 1 { 310.0 } else { -310.0 };
            }
            self.award(2 * mult);
            if self.fruits[idx].hits == 1 {
                self.slow = 2.4;
                self.combo_hit(x, y, ms, mult);
                self.label(Tone::Bonus, tr("Гранат • Режь ещё", "Keep slicing!").into(), x, y - 95.0);
            }
            return true;
        }
        self.fruits.remove(idx);
        self.split(&f, angle, swipe);
        self.award(mult);
        if self.blade == 4 && f.kind.regular() {
            self.fire_hits += 1;
            if self.fire_hits == 4 {
                self.fire_hits = 0;
                let extra = self.award(mult);
                self.label(Tone::Bonus, format!("{}  +{extra}", tr("Ожог", "Burn")), x, y - 135.0);
            }
        }
        let power = match f.kind {
            Kind::Freeze => { self.freeze = 5.0; Some(tr("Лёд • 5 с", "Freeze • 5 s")) }
            Kind::Frenzy => { self.frenzy = 5.0; self.rush = 0.0; Some(tr("Шквал • 5 с", "Frenzy • 5 s")) }
            Kind::Double => { self.double = 6.0; Some(tr("×2 • 6 с", "×2 • 6 s")) }
            _ => None,
        };
        if let Some(name) = power {
            self.label(Tone::Bonus, name.into(), x, y - 95.0);
            self.play(Snd::Combo, 1.37);
        } else if self.rng.f() < if self.blade == 6 { 0.10 } else { 0.044 } {
            let bonus = self.award(10 * mult);
            self.flash = self.flash.max(0.4);
            self.impact(0.32, 0.055);
            self.label(Tone::Bonus, format!("{}  +{bonus}", tr("Метко!", "Critical!")), x, y - 92.0);
            self.play(Snd::Combo, 1.54);
        }
        self.combo_hit(x, y, ms, mult);
        false
    }

    pub fn touch_down(&mut self, x: f32, y: f32, ms: f64) {
        if !self.can_touch() { return; }
        self.finger = Some((x, y, ms));
        self.combo = 0;
        self.trail.clear();
        self.trail.push((x, y, self.elapsed));
        for f in &mut self.fruits { f.armed = true; }
    }

    pub fn touch_up(&mut self) {
        self.finger = None;
        self.combo = 0;
    }

    fn can_touch(&self) -> bool { !self.over && !self.bomb.as_ref().is_some_and(|b| !b.detonated) }

    pub fn touch_move(&mut self, x: f32, y: f32, ms: f64) {
        if !self.can_touch() {
            self.finger = None;
            self.trail.clear();
            return;
        }
        let Some((px, py, prev_ms)) = self.finger else { return };
        let (dx, dy) = (x - px, y - py);
        let d2 = dx * dx + dy * dy;
        if d2 > 0.12 {
            let delta = (ms - prev_ms).max(1.0) as f32;
            if self.trail.is_empty() { self.trail.push((px, py, self.elapsed - (delta * 0.001).min(0.06))); }
            self.trail.push((x, y, self.elapsed));
            while self.trail.len() > 20 { self.trail.remove(0); }
            let distance = d2.sqrt();
            let speed = distance * 1000.0 / delta;
            let angle = dy.atan2(dx);
            if speed >= 540.0 && ms - self.last_ember >= 32.0 {
                self.last_ember = ms;
                let trail_fx = match self.blade {
                    1 => Some((P::Violet, 0xA45BFF)), 2 => Some((P::Petal, 0xFF80B0)), 3 => Some((P::Ice, 0x9DF5FF)),
                    4 => Some((P::Ember, 0xFF7325)), 5 => Some((P::Smoke, 0x2A1248)), 6 => Some((P::Gold, 0xFFC632)),
                    _ => Some((P::Steel, 0xD6EEFF)),
                };
                if let Some((k, c)) = trail_fx { self.burst(k, c, x, y, 2, (30.0, 150.0), (2.0, 6.0), (0.12, 0.45)); }
            }
            if speed >= 660.0 && ms - self.whoosh >= 140.0 {
                self.whoosh = ms;
                self.play(Snd::Whoosh, (0.87 + speed / 5300.0).min(1.38));
            }
            // (позиция на отрезке, индекс, точка удара)
            let mut hits: Vec<(f32, usize, f32, f32)> = vec![];
            let wide = if self.blade == 0 { 1.12 } else { 1.04 };
            for (i, f) in self.fruits.iter_mut().enumerate() {
                if !f.armed {
                    if (x - f.x).powi(2) + (y - f.y).powi(2) > (wide * f.r).powi(2) { f.armed = true; }
                    continue;
                }
                if speed < 180.0 || ms - f.last_cut < 55.0 { continue; }
                let t = (((f.x - px) * dx + (f.y - py) * dy) / d2).clamp(0.0, 1.0);
                let (hx, hy) = (px + t * dx, py + t * dy);
                let radius = if self.blade == 0 && f.kind != Kind::Bomb { f.r * 1.08 } else { f.r };
                let gap = radius * radius - (f.x - hx).powi(2) - (f.y - hy).powi(2);
                if gap >= 0.0 { hits.push(((t - (gap / d2).sqrt()).max(0.0), i, hx, hy)); }
            }
            if !hits.is_empty() {
                self.feedback = 0;
                // Сначала с конца массива, чтобы индексы не съезжали; бомбы обрабатываются по порядку взмаха.
                hits.sort_by(|a, b| a.0.total_cmp(&b.0));
                let mut pending: Vec<usize> = hits.iter().map(|h| h.1).collect();
                for n in 0..hits.len() {
                    let (_, _, hx, hy) = hits[n];
                    let idx = pending[n];
                    if idx >= self.fruits.len() { continue; }
                    let before = self.fruits.len();
                    let kind = self.fruits[idx].kind;
                    let stayed = self.hit(idx, hx, hy, angle, ms, speed);
                    if !stayed && self.fruits.len() < before {
                        for p in pending.iter_mut().skip(n + 1) { if *p > idx { *p -= 1; } }
                    }
                    self.blade_peak = self.blade_peak.max(self.score);
                    if kind != Kind::Bomb && self.blade == 3 { self.play(Snd::Crunch, 1.0); }
                    if self.over || self.bomb.as_ref().is_some_and(|b| !b.detonated) { break; }
                }
                match self.feedback {
                    1 => self.haptics.push(Haptic::Cut),
                    2 => self.haptics.push(Haptic::Combo),
                    _ => {}
                }
            }
        }
        if self.can_touch() { self.finger = Some((x, y, ms)); } else { self.finger = None; self.combo = 0; }
    }

    fn effects(&mut self, dt: f32, sim: f32) {
        let g = self.g * 0.75;
        for p in &mut self.particles {
            p.life -= sim;
            let pg = match p.kind { P::Smoke => -40.0, P::Petal => 175.0, _ => g };
            p.x += p.vx * sim;
            p.y += (p.vy + 0.5 * pg * sim) * sim;
            p.vy += pg * sim;
        }
        self.particles.retain(|p| p.life > 0.0);
        for s in &mut self.stains { s.life -= dt; }
        self.stains.retain(|s| s.life > 0.0);
        for s in &mut self.slashes { s.life -= dt; }
        self.slashes.retain(|s| s.life > 0.0);
        for l in &mut self.labels {
            l.life -= dt;
            l.y -= 62.0 * dt;
        }
        self.labels.retain(|l| l.life > 0.0);
        for s in &mut self.scorches { s.life -= dt; }
        self.scorches.retain(|s| s.life > 0.0);
        let elapsed = self.elapsed;
        self.trail.retain(|t| elapsed - t.2 <= 0.16);
        let lift = -(-0.65 * sim).exp_m1() / 0.65;
        let terminal = self.g / 0.65;
        for f in &mut self.halves {
            f.x += f.vx * lift;
            f.y += f.vy * lift + terminal * (sim - lift);
            f.vx *= 1.0 - 0.65 * lift;
            f.vy += (terminal - f.vy) * (0.65 * lift);
            f.angle = (f.angle + f.spin * lift) % 360.0;
            f.spin *= 1.0 - 0.65 * lift;
        }
        let h = self.h;
        self.halves.retain(|f| !(f.y > h + f.r && f.vy > 0.0));
    }

    fn ice_flight(&mut self, dt: f32, sim: f32, stronger: f32, held: f32) -> f32 {
        let mut start = 0.0;
        if self.ice_wait <= dt {
            start = dt.min(self.ice_wait);
            self.ice_wait += 20.0;
            self.ice_left = start + 3.0;
            self.label(Tone::Ice, tr("Заморозка · 3 с", "Freeze · 3 s").into(), self.w * 0.5, self.h * 0.36);
            self.play(Snd::Crunch, 0.91);
        }
        self.ice_wait -= dt;
        if self.ice_left == 0.0 { return sim; }
        let end = dt.min(self.ice_left);
        self.ice_left = tick(self.ice_left, dt);
        let start = start.max(stronger);
        if start >= end { return sim; }
        sim - 0.35 * (end - start - 0.90 * (end.min(held) - start).max(0.0))
    }

    fn advance(&mut self, mut dt: f32, charging: bool) {
        let timed = matches!(self.mode, Mode::Arcade | Mode::Zen);
        if timed {
            dt = dt.min(self.remaining + self.freeze);
            self.remaining = (self.remaining - (dt - self.freeze).max(0.0)).max(0.0);
        }
        self.elapsed += dt;
        self.sakura_wait = tick(self.sakura_wait, dt);
        let iced = dt.min(self.freeze);
        let gem = dt.min(self.slow);
        let mut sim = dt - 0.60 * iced - 0.78 * gem + 0.60 * iced.min(gem);
        let hold = dt.min(self.hit_stop);
        if hold > 0.0 {
            sim -= 0.90 * (hold - 0.60 * iced.min(hold) - 0.78 * gem.min(hold) + 0.60 * iced.min(gem).min(hold));
            self.hit_stop = tick(self.hit_stop, dt);
        }
        let mut fruit_sim = sim;
        if self.blade == 3 { fruit_sim = self.ice_flight(dt, sim, iced.max(gem), hold); } else { self.ice_left = 0.0; }
        self.freeze = tick(self.freeze, dt);
        self.double = tick(self.double, dt);
        self.slow = tick(self.slow, dt);
        let pace = 1.0 + 0.11 * self.blitz_level as f32;
        if self.blitz_left > 0.0 {
            self.blitz_left = tick(self.blitz_left, dt);
            if self.blitz_left == 0.0 { self.reset_blitz(); }
        }
        if charging {
            self.frenzy = tick(self.frenzy, dt);
            if timed && self.remaining <= 1e-5 {
                self.remaining = 0.0;
                self.finish();
            }
            return;
        }
        if self.frenzy > 0.0 {
            self.rush -= dt.min(self.frenzy);
            if self.rush <= 0.0 && self.fruits.len() < 18 {
                let kind = REGULAR[self.rng.int(0, 7)];
                let side = self.rng.sign() as i8;
                self.launch(kind, 0, 1, side);
                self.rush = self.rng.range(0.13, 0.24);
            }
            self.frenzy = tick(self.frenzy, dt);
        }
        self.wave -= sim * pace;
        if self.wave <= 0.0 {
            if self.fruits.len() < 18 { self.wave_now(); } else { self.wave = 0.0; }
        }
        self.effects(dt, sim);
        let mut i = self.fruits.len();
        while i > 0 {
            i -= 1;
            if self.fruits[i].hits > 0 {
                let steer = dt - 0.90 * hold;
                let pull = 1.0 - (-4.3 * steer).exp();
                let (cx, cy) = (self.w * 0.5, self.h * 0.46);
                let f = &mut self.fruits[i];
                f.x += (cx - f.x) * pull;
                f.y += (cy - f.y) * pull;
                f.angle = (f.angle + f.spin * steer) % 360.0;
                if self.slow <= 1e-5 {
                    let mut f = self.fruits.remove(i);
                    f.vx = 0.0;
                    f.vy = 0.0;
                    self.split(&f, f.last_dir, f.last_speed);
                    self.label(Tone::Bonus, format!("{} ×{}", tr("Гранат", "Pomegranate"), f.hits), f.x, f.y);
                }
                continue;
            }
            let g = self.g;
            let h = self.h;
            let f = &mut self.fruits[i];
            let step = if f.kind == Kind::Bomb { sim } else { fruit_sim };
            f.fly(step, g);
            f.spark -= sim;
            if f.spark <= 0.0 && f.y < h + f.r * 0.25 && f.kind == Kind::Bomb {
                f.spark = 0.035;
                let (x, y, r, a, vx) = (f.x, f.y, f.r, f.angle.to_radians(), f.vx);
                let (ca, sa) = (a.cos(), a.sin());
                let (sx, sy) = (x + (0.22 * ca + 1.27 * sa) * r, y + (0.22 * sa - 1.27 * ca) * r);
                let (jx, jy) = (self.fx.range(-110.0, 110.0), self.fx.range(-192.0, 0.0));
                self.particle(P::Spark, 0xFFCB41, sx, sy, 2.6, vx + jx, jy, 0.2);
                if self.elapsed - self.fuse_snd >= 0.32 {
                    self.play(Snd::Fuse, 1.0);
                    self.fuse_snd = self.elapsed;
                }
            }
            let f = &self.fruits[i];
            if f.y > h + f.r && f.vy > 0.0 {
                let f = self.fruits.remove(i);
                if self.mode == Mode::Classic && f.kind != Kind::Bomb {
                    self.lives -= 1;
                    self.play(Snd::Miss, 1.0);
                    self.label(Tone::Bad, "×".into(), f.x, self.h - 58.0);
                    if self.lives <= 0 {
                        self.finish();
                        return;
                    }
                }
            }
        }
        if timed && self.remaining <= 1e-5 {
            self.remaining = 0.0;
            self.finish();
        }
    }

    pub fn step(&mut self, dt: f32) {
        if !(dt > 0.0 && dt.is_finite()) { return; }
        let mut dt = dt.min(1.0);
        self.camera(dt);
        self.flash = (self.flash - 5.8 * dt).max(0.0);
        while dt > 1e-5 {
            let mut part = dt.min(0.05);
            let charging = self.bomb.as_ref().is_some_and(|b| !b.detonated);
            if let Some(b) = &self.bomb {
                if !b.detonated { part = part.min((b.fuse - b.age).max(1e-4)); }
            }
            if self.over { self.trail.clear(); self.effects(part, part); } else { self.advance(part, charging); }
            for f in &mut self.flung { f.fly(part, 0.0); }
            let (w, h) = (self.w, self.h);
            self.flung.retain(|f| { let m = f.r * 1.6; f.x >= -m && f.x <= w + m && f.y >= -m && f.y <= h + m });
            self.bomb_tick(part);
            dt -= part;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Прогон всех режимов и клинков со случайными взмахами: не должно быть паник.
    #[test]
    fn random_play_does_not_panic() {
        for seed in 0..60u64 {
            for mode in [Mode::Classic, Mode::Zen, Mode::Arcade, Mode::Free] {
                let mut e = Engine::new(540.0, 1100.0, seed + 1, mode, true, true, seed as usize % 7);
                let mut r = Rng::new(seed + 99);
                e.touch_down(270.0, 500.0, 0.0);
                for i in 1..6000 {
                    e.step(1.0 / 60.0);
                    e.touch_move(r.range(0.0, 540.0), r.range(100.0, 1100.0), i as f64 * 16.0);
                    e.sounds.clear();
                    e.haptics.clear();
                    if e.over { break; }
                }
                for _ in 0..200 { e.step(1.0 / 60.0); }
            }
        }
    }

    #[test]
    fn timed_mode_ends() {
        let mut e = Engine::new(540.0, 960.0, 7, Mode::Zen, false, true, 0);
        for _ in 0..(91 * 60) { e.step(1.0 / 60.0); }
        assert!(e.over && e.remaining == 0.0);
    }

    #[test]
    fn classic_loses_after_three_misses() {
        let mut e = Engine::new(540.0, 960.0, 3, Mode::Classic, false, true, 0);
        for _ in 0..(60 * 60) { e.step(1.0 / 60.0); }
        assert!(e.over && e.lives <= 0);
    }
}
