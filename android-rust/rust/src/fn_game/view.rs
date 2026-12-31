//! Отрисовка. Всё в логических единицах: меньшая сторона экрана = 540.
use super::art::{self, Sprites};
use super::engine::{tr, Engine, Mode, P, Tone, Kind, BLITZ_STEPS};
use super::store::{blade_name, blade_skill, BLADE_ORDER, BLADE_POINTS, NIGHT_POINTS};
use super::{Action, Game, State};
use super::mq::*;

pub fn unit() -> f32 { (screen_width().min(screen_height()) / 540.0).max(0.1) }
pub fn logical_size() -> (f32, f32) { (screen_width() / unit(), screen_height() / unit()) }

/// Партия сохраняет геометрию, с которой началась: при повороте поле вписывается в экран.
fn projection(e: &Engine) -> (Vec2, f32) {
    let (w, h) = logical_size();
    let m = (w / e.w).min(h / e.h);
    (vec2((w - e.w * m) * 0.5, (h - e.h * m) * 0.5), m)
}
pub fn to_field(e: &Engine, p: Vec2) -> Vec2 {
    let (o, m) = projection(e);
    (p - o) / m - vec2(e.shake_x, e.shake_y)
}

fn rgb(c: u32, a: f32) -> Color {
    Color::new((c >> 16 & 255) as f32 / 255.0, (c >> 8 & 255) as f32 / 255.0, (c & 255) as f32 / 255.0, a.clamp(0.0, 1.0))
}

const CREAM: u32 = 0xFFF2D7;
const HONEY: u32 = 0xFFCF67;
const MINT: u32 = 0xCFF583;
const INK: u32 = 0x192622;
const TRAILS: [(u32, u32); 7] = [(0xD6EEFF, 0xFFFFFF), (0xA45BFF, 0xFAE7FF), (0xFF80B0, 0xFFF9FC), (0x36E4FF, 0xE2FFFF),
    (0xFF7325, 0xFFF09B), (0x7343BD, 0xD4A3FF), (0xFFC632, 0xFFFAD1)];

pub struct View {
    font: Font,
    sprites: Option<Sprites>,
    board: Option<(Texture2D, f32, f32, bool)>,
}

struct Ui<'a> {
    font: &'a Font,
    sprites: &'a Sprites,
    zones: Vec<(Rect, Action)>,
    s: f32,
}

impl Ui<'_> {
    fn text(&self, t: &str, x: f32, y: f32, size: f32, color: Color, limit: f32) {
        let mut px = ((size * self.s).round() as u16).clamp(8, 160);
        let mut dim = measure_text(t, Some(self.font), px, 1.0 / self.s);
        if limit > 0.0 && dim.width > limit {
            px = ((px as f32 * limit / dim.width) as u16).max(6);
            dim = measure_text(t, Some(self.font), px, 1.0 / self.s);
        }
        draw_text_ex(t, x - dim.width * 0.5, y + size * 0.34, TextParams {
            font: Some(self.font), font_size: px, font_scale: 1.0 / self.s, color, ..Default::default()
        });
    }

    fn pill(&self, x: f32, y: f32, w: f32, h: f32, color: Color) {
        let r = (h * 0.5).min(14.0);
        let (l, t) = (x - w * 0.5, y - h * 0.5);
        // без наложений, чтобы полупрозрачные плашки не темнели на стыках
        draw_rectangle(l + r, t, w - 2.0 * r, h, color);
        draw_rectangle(l, t + r, r, h - 2.0 * r, color);
        draw_rectangle(l + w - r, t + r, r, h - 2.0 * r, color);
        for (cx, cy, from) in [(l + r, t + r, 180.0f32), (l + w - r, t + r, 270.0), (l + w - r, t + h - r, 0.0), (l + r, t + h - r, 90.0)] {
            for i in 0..6 {
                let a = (from + i as f32 * 15.0).to_radians();
                let b = (from + (i + 1) as f32 * 15.0).to_radians();
                draw_triangle(vec2(cx, cy), vec2(cx + r * a.cos(), cy + r * a.sin()), vec2(cx + r * b.cos(), cy + r * b.sin()), color);
            }
        }
    }

    fn button(&mut self, a: Action, label: &str, sub: &str, x: f32, y: f32, w: f32, h: f32, bg: u32) {
        self.pill(x, y + 4.0, w, h, rgb(0x0B100E, 0.45));
        self.pill(x, y, w, h, rgb(0xC59453, 1.0));
        self.pill(x, y, w - 4.0, h - 4.0, rgb(bg, 1.0));
        if sub.is_empty() {
            self.text(label, x, y, (h * 0.42).min(25.0), rgb(CREAM, 1.0), w - 24.0);
        } else {
            self.text(label, x, y - h * 0.16, (h * 0.34).min(25.0), rgb(CREAM, 1.0), w - 24.0);
            self.text(sub, x, y + h * 0.24, (h * 0.23).min(17.0), rgb(0xE2C69B, 1.0), w - 20.0);
        }
        self.zones.push((Rect::new(x - w * 0.5, y - h * 0.5, w, h), a));
    }

    fn sprite(&self, kind: Kind, side: i8, x: f32, y: f32, r: f32, angle: f32) {
        let (tex, flip) = self.sprites.get(kind, side);
        let d = r * 3.2; // клетка 128 ед. при радиусе 40
        draw_texture_ex(tex, x - d * 0.5, y - d * 0.5, WHITE, DrawTextureParams {
            dest_size: Some(vec2(d, d)), rotation: angle.to_radians(), flip_x: flip, ..Default::default()
        });
    }

    fn blob(&self, x: f32, y: f32, rx: f32, ry: f32, color: Color) {
        draw_texture_ex(&self.sprites.glow, x - rx, y - ry, color, DrawTextureParams {
            dest_size: Some(vec2(rx * 2.0, ry * 2.0)), ..Default::default()
        });
    }

    fn field(&self, e: &Engine, soft: bool, time: f32) {
        for s in &e.scorches {
            let a = (s.life / 3.0).min(1.0);
            self.blob(s.x, s.y, s.r * 2.6, s.r * 2.6, rgb(0x090708, 0.9 * a));
        }
        for s in &e.stains {
            let a = (s.life / (0.68 * s.span)).min(1.0);
            let d = s.r * 3.1;
            draw_texture_ex(&self.sprites.splats[s.variant], s.x - d * 0.5, s.y - d * 0.5, rgb(s.color, 0.72 * a), DrawTextureParams {
                dest_size: Some(vec2(d, d)), rotation: s.angle, ..Default::default()
            });
        }
        for f in &e.fruits {
            let rise = ((1.0 - f.y / e.h) * 1.24).clamp(0.0, 1.0);
            let (x, y) = (f.x + f.r * (0.19 + rise * 0.49), f.y + f.r * (0.28 + rise * 0.6));
            let r = f.r * (1.2 + rise * 0.6);
            draw_texture_ex(&self.sprites.shadow, x - r, y - r, WHITE, DrawTextureParams {
                dest_size: Some(vec2(r * 2.0, r * 2.0)), ..Default::default()
            });
        }
        for f in &e.halves { self.sprite(f.kind, f.side, f.x, f.y, f.r, f.angle); }
        for f in e.fruits.iter().chain(&e.flung) {
            self.sprite(f.kind, 0, f.x, f.y, f.r, f.angle);
            if f.hits > 0 { self.text(&format!("×{}", f.hits), f.x, f.y, 26.0, WHITE, 0.0); }
        }
        for p in &e.particles {
            let a = (2.1 * p.life / p.span).min(1.0);
            match p.kind {
                P::Smoke => self.blob(p.x, p.y, p.r * 2.4, p.r * 2.4, rgb(p.color, 0.6 * a)),
                P::Spark | P::Ember | P::Gold => {
                    self.blob(p.x, p.y, p.r * 2.6, p.r * 2.6, rgb(p.color, a));
                    draw_line(p.x, p.y, p.x - p.vx * 0.025, p.y - p.vy * 0.025, p.r * 0.7, rgb(0xFFF4C8, a));
                }
                P::Drop => {
                    draw_line(p.x, p.y, p.x - p.vx * 0.018, p.y - p.vy * 0.018, p.r * 1.5, rgb(p.color, a));
                    draw_circle(p.x, p.y, p.r, rgb(p.color, a));
                }
                _ => draw_poly(p.x, p.y, if p.kind == P::Ice { 6 } else { 4 }, p.r, p.life * 500.0, rgb(p.color, a)),
            }
        }
        for s in &e.slashes {
            let a = s.life / s.span;
            if let Some(c) = s.ring {
                let spread = if soft { 1.0 } else { 0.8 + 2.2 * (1.0 - a * a) };
                draw_poly_lines(s.x, s.y, 48, s.r * spread, 0.0, 1.0 + 4.0 * a, rgb(c, a));
            } else {
                let (dx, dy) = (s.angle.cos() * s.r * 1.8, s.angle.sin() * s.r * 1.8);
                draw_line(s.x - dx, s.y - dy, s.x + dx, s.y + dy, 9.0 * a, rgb(0xFFFFF1, a));
            }
        }
        if let Some(b) = &e.bomb {
            if !b.detonated {
                let t = (b.age / b.fuse).min(1.0);
                let span = e.w.hypot(e.h) * t * (2.0 - t);
                let strength = if soft { 0.15 } else { 0.55 };
                for i in 0..12 {
                    let a = i as f32 * std::f32::consts::TAU / 12.0 + if soft { 0.0 } else { b.age * 1.4 };
                    let w = 0.02 + 0.04 * t;
                    draw_triangle(vec2(b.x, b.y), vec2(b.x + span * (a - w).cos(), b.y + span * (a - w).sin()),
                        vec2(b.x + span * (a + w).cos(), b.y + span * (a + w).sin()), rgb(0xFFF6D0, strength * (0.4 + 0.6 * t)));
                }
                let jitter = if soft { 0.0 } else { (0.5 + 2.6 * t * t) * (149.0 * b.age).sin() };
                self.blob(b.x, b.y, b.r * 3.0, b.r * 3.0, rgb(0xFF8626, 0.3 + 0.6 * t));
                self.sprite(Kind::Bomb, 0, b.x + jitter, b.y, b.r * (1.0 + 0.2 * t * t), b.angle);
            } else {
                let age = b.age - b.fuse;
                let u = (age / 0.48).min(1.0);
                let r = b.r + (e.w + e.h) * 0.49 * u * (2.0 - u);
                draw_poly_lines(b.x, b.y, 64, r, 0.0, 14.0 * (1.0 - u) + 1.0, rgb(0xFFEBB0, 0.8 * (1.0 - u)));
                let heat = (1.0 - age / 0.47).max(0.0);
                self.blob(b.x, b.y, b.r * 6.0, b.r * 5.4, rgb(0xFF7F0F, heat));
                self.blob(b.x, b.y, b.r * 2.6, b.r * 2.4, rgb(0xFFF9C9, heat));
            }
        }
        // след клинка
        let blade = TRAILS[e.blade];
        let n = e.trail.len();
        for (width, color, alpha) in [(22.0, blade.0, 0.30), (12.0, blade.0, 0.75), (4.5, blade.1, 1.0)] {
            for i in 1..n {
                let (a, b) = (e.trail[i - 1], e.trail[i]);
                let fade = (1.0 - (e.elapsed - b.2) / 0.16).clamp(0.0, 1.0);
                let k = (i as f32 / (n - 1).max(1) as f32).powf(0.72) * fade;
                draw_line(a.0, a.1, b.0, b.1, width * k, rgb(color, alpha));
                if e.blade == 1 && width < 5.0 {
                    let j = (time * 34.0 + i as f32 * 2.4).sin() * 14.0;
                    draw_line(a.0, a.1 + j, b.0, b.1 - j, 2.0 * k, rgb(0xF7CEFF, 0.8));
                }
            }
        }
        for l in &e.labels {
            let color = match l.tone { Tone::Combo => MINT, Tone::Bad => 0xFF7861, Tone::Ice => 0x98F4FF, Tone::Shield => 0xFFACCE,
                _ => HONEY };
            let size = if l.tone == Tone::Blitz { 30.0 } else { 23.0 };
            let a = (l.life * 2.2).min(1.0);
            let width = (l.text.chars().count() as f32 * size * 0.62 + 24.0).min(e.w * 0.85).max(46.0);
            let x = l.x.min(e.w - width * 0.5 - 6.0).max(width * 0.5 + 6.0);
            self.pill(x, l.y, width, size + 16.0, rgb(INK, 0.82 * a));
            self.text(&l.text, x, l.y, size, rgb(color, a), width - 12.0);
        }
    }

    fn icon(&mut self, a: Action, x: f32, y: f32, sound_on: bool) {
        draw_circle(x, y, 27.0, rgb(INK, 0.9));
        match a {
            Action::Pause => for dx in [-7.0, 3.0] { draw_rectangle(x + dx, y - 11.0, 5.0, 22.0, rgb(CREAM, 1.0)); },
            _ => {
                draw_rectangle(x - 12.0, y - 6.0, 7.0, 12.0, rgb(CREAM, 1.0));
                draw_triangle(vec2(x - 7.0, y), vec2(x + 2.0, y - 12.0), vec2(x + 2.0, y + 12.0), rgb(CREAM, 1.0));
                if sound_on {
                    for r in [8.0f32, 14.0] {
                        draw_line(x + r * 0.7, y - r * 0.6, x + r, y, 2.6, rgb(MINT, 1.0));
                        draw_line(x + r, y, x + r * 0.7, y + r * 0.6, 2.6, rgb(MINT, 1.0));
                    }
                } else {
                    draw_line(x + 5.0, y - 5.0, x + 14.0, y + 5.0, 3.0, rgb(0xFB9077, 1.0));
                    draw_line(x + 5.0, y + 5.0, x + 14.0, y - 5.0, 3.0, rgb(0xFB9077, 1.0));
                }
            }
        }
        self.zones.push((Rect::new(x - 32.0, y - 33.0, 64.0, 66.0), a));
    }

    fn hud(&mut self, g: &Game, e: &Engine) {
        let (w, h) = logical_size();
        if e.flash > 0.0 && e.bomb.is_none() {
            draw_rectangle(0.0, 0.0, w, h, rgb(0xFFFFFF, e.flash * if g.opts.soft { 0.2 } else { 0.4 }));
        }
        if e.ice_left > 0.0 || e.freeze > 0.0 {
            let c = rgb(0x9DF5FF, 0.22);
            for k in [14.0, 30.0] { draw_rectangle_lines(0.0, 0.0, w, h, k * 2.0, c); }
        }
        if e.blitz_level > 0 {
            draw_rectangle_lines(0.0, 0.0, w, h, 8.0 + 6.0 * e.blitz_level as f32, rgb(0xFF7015, 0.45));
        }
        let y = 55.0;
        self.pill(96.0, y, 150.0, 54.0, rgb(INK, 0.87));
        self.sprite(Kind::Orange, 0, 52.0, y, 16.0, -13.0);
        self.text(&e.score.to_string(), 115.0, y, 29.0, rgb(CREAM, 1.0), 83.0);
        if e.blade == 2 && e.sakura_wait > 0.0 {
            self.text(&format!("✿{}", e.sakura_wait.ceil()), 52.0, y + 42.0, 18.0, rgb(0xFFA2CB, 1.0), 0.0);
        }
        let cx = w - 239.0;
        self.pill(cx, y, 141.0, 53.0, rgb(INK, 0.87));
        match e.mode {
            Mode::Classic => for j in 0..3 {
                let x = cx + (j - 1) as f32 * 35.0;
                let c = rgb(if j < e.lives { 0xFF6D5E } else { 0x57685B }, 1.0);
                for d in [-8.0, 8.0] { draw_line(x - 8.0, y + d, x + 8.0, y - d, 5.5, c); }
            },
            Mode::Free => {
                self.text("∞", cx - if e.free_bombs { 14.0 } else { 0.0 }, y, 34.0, rgb(CREAM, 1.0), 0.0);
                if e.free_bombs { self.sprite(Kind::Bomb, 0, cx + 30.0, y + 1.0, 13.0, 0.0); }
            }
            _ => {
                let sec = e.remaining.max(0.0).ceil() as u32;
                let c = if e.freeze > 0.0 { 0xA6ECFF } else if sec <= 10 { 0xFF9573 } else { CREAM };
                self.text(&format!("{}:{:02}", sec / 60, sec % 60), cx, y, 29.0, rgb(c, 1.0), 0.0);
            }
        }
        if e.blitz_on && e.blitz_left > 0.0 {
            let l = e.blitz_level;
            let title = if l < 4 { format!("{} {}/{}", tr("СЕРИЯ", "STREAK"), e.blitz_count, BLITZ_STEPS[l]) } else { tr("УЛЬТРАБЛИЦ", "ULTRA BLITZ").into() };
            self.pill(147.0, 113.0, 254.0, 46.0, rgb(INK, 0.92));
            self.text(&format!("{title}  ×{}", 1.0 + l as f32 * 0.5), 147.0, 108.0, 17.0, rgb(HONEY, 1.0), 230.0);
            let width = 228.0 * e.blitz_left / 3.5;
            draw_rectangle(33.0, 123.0, width, 5.0, rgb(0xFFAD45, 1.0));
        }
        let effects = [(e.freeze, tr("Лёд", "Ice"), 0x8BFAFF), (e.frenzy, tr("Шквал", "Frenzy"), 0xFFA6BB), (e.double, "×2", HONEY),
            (e.slow, tr("Гранат", "Pomegranate"), 0xFF8397)];
        for (i, (v, name, c)) in effects.iter().filter(|x| x.0 > 0.0).enumerate() {
            let x = 70.0 + i as f32 * 108.0;
            self.pill(x, 160.0, 104.0, 32.0, rgb(INK, 0.9));
            self.text(&format!("{name}  {}", v.ceil()), x, 160.0, 17.0, rgb(*c, 1.0), 94.0);
        }
        if g.state == State::Play {
            self.icon(Action::Pause, w - 49.0, 55.0, false);
            self.icon(Action::Sound, w - 119.0, 55.0, g.opts.sound);
        }
    }

    fn home(&mut self, g: &Game) {
        let (w, h) = logical_size();
        self.button(Action::Exit, "←", "", 46.0, 46.0, 62.0, 44.0, 0x2A1B14);
        let wide = w > h * 1.15;
        let title_x = if wide { w * 0.27 } else { w * 0.5 };
        let step = if wide { 92.0 } else { ((h - 270.0) / 7.0).min(98.0) };
        let top = if wide { h * 0.5 - 150.0 } else { ((h - step * 6.6 - 190.0) * 0.5).max(0.0) + 70.0 };
        self.sprite(Kind::Apple, 0, title_x - 80.0, top + 6.0, 34.0, -22.0);
        self.sprite(Kind::Lemon, 0, title_x + 80.0, top + 12.0, 31.0, 25.0);
        self.sprite(Kind::Watermelon, 0, title_x, top, 46.0, 12.0);
        self.pill(title_x, top + 90.0, 340.0, 60.0, rgb(0x742D20, 1.0));
        self.text("FRUIT NINJA", title_x, top + 90.0, 36.0, rgb(CREAM, 1.0), 320.0);

        let bw = if wide { (w * 0.45).min(480.0) } else { (w - 48.0).min(500.0) };
        let x = if wide { w * 0.73 } else { w * 0.5 };
        let mut y = if wide { h * 0.5 - 1.5 * step } else { top + 90.0 + step };
        let modes = [(Mode::Classic, tr("Классика", "Classic"), tr("3 жизни", "3 lives")),
            (Mode::Zen, tr("Дзен", "Zen"), tr("90 с без ловушек", "90 s · no bombs")),
            (Mode::Arcade, tr("Аркада", "Arcade"), tr("60 с и бонусы", "60 s · power-ups")),
            (Mode::Free, tr("Свободный", "Free"), tr("Без таймера", "No timer"))];
        for (m, name, desc) in modes {
            let sub = format!("{desc}  ·  {} {}", tr("рекорд", "best"), g.opts.best[m as usize]);
            self.button(Action::Start(m), name, &sub, x, y, bw, step - 10.0, 0x6B3A22);
            y += step;
        }
        let onoff = |v: bool| if v { tr("вкл", "on") } else { tr("выкл", "off") };
        let night = if g.opts.night_unlocked() { onoff(g.opts.night).to_string() } else { format!("{NIGHT_POINTS}+") };
        let toggles = [
            (Action::Blades, tr("Клинок", "Blade").to_string(), blade_name(g.opts.blade).to_string()),
            (Action::Night, tr("Ночная доска", "Night board").into(), night),
            (Action::Blitz, tr("Комбо-Блиц", "Combo Blitz").into(), onoff(g.opts.blitz).into()),
            (Action::FreeBombs, tr("Бомбы в свободном", "Bombs in Free").into(), onoff(g.opts.free_bombs).into()),
            (Action::Soft, tr("Мягкие вспышки", "Reduce flashes").into(), onoff(g.opts.soft).into()),
            (Action::Language, "Язык / Language".into(), tr("Русский", "English").into()),
        ];
        let tw = (bw - 10.0) * 0.5;
        let th = (step - 10.0).min(66.0);
        let (tx, ty) = if wide { (title_x, top + 165.0) } else { (x, y) };
        for (i, (a, label, value)) in toggles.iter().enumerate() {
            let cx = tx + if i % 2 == 0 { -1.0 } else { 1.0 } * (tw + 10.0) * 0.5;
            self.button(*a, label, value, cx, ty + (i / 2) as f32 * (th + 8.0), tw, th, 0x143B38);
        }
        self.icon(Action::Sound, w - 40.0, 40.0, g.opts.sound);
    }

    fn blades(&mut self, g: &Game) {
        let (w, h) = logical_size();
        draw_rectangle(0.0, 0.0, w, h, rgb(0x180C09, 0.45));
        let cols = if w >= 800.0 { 2 } else { 1 };
        let rows = (7 + cols - 1) / cols;
        let step = ((h - 190.0) / rows as f32).min(92.0);
        let bw = ((w - 48.0) / cols as f32).min(460.0);
        let top = (h - step * rows as f32) * 0.5;
        self.text(tr("Клинки", "Blades"), w * 0.5, top - 40.0, 34.0, rgb(CREAM, 1.0), 0.0);
        for (i, &b) in BLADE_ORDER.iter().enumerate() {
            let x = w * 0.5 + ((i % cols) as f32 - (cols - 1) as f32 * 0.5) * bw;
            let y = top + ((i / cols) as f32 + 0.5) * step;
            let owned = g.opts.owns(b);
            let sub = if owned { blade_skill(b).to_string() } else { format!("{}: {}", tr("Нужно очков", "Points needed"), BLADE_POINTS[b]) };
            let bg = if g.opts.blade == b { 0x155345 } else if owned { 0x173537 } else { 0x30292A };
            self.button(Action::Blade(b), blade_name(b), &sub, x, y, bw - 8.0, step - 8.0, bg);
            draw_line(x - bw * 0.45, y + step * 0.2, x - bw * 0.36, y - step * 0.2, 5.0, rgb(TRAILS[b].0, 1.0));
        }
        self.button(Action::Back, tr("Назад", "Back"), "", w * 0.5, top + rows as f32 * step + 40.0, 300.0, 60.0, 0x6B3A22);
    }

    fn panel(&mut self, g: &Game, e: &Engine) {
        let (w, h) = logical_size();
        let (x, y) = (w * 0.5, h * 0.5);
        let k = ((h - 20.0) / 600.0).min(1.0);
        let bw = (w - 48.0).min(470.0);
        let pause = g.state == State::Pause;
        draw_rectangle(0.0, 0.0, w, h, rgb(0x180C09, 0.55));
        self.pill(x, y, bw, 580.0 * k, rgb(0x132A29, 0.97));
        let title = if pause { tr("Пауза", "Paused") } else if g.record { tr("Новый рекорд!", "New high score!") } else { tr("Игра окончена", "Game over") };
        self.text(title, x, y - 235.0 * k, 34.0 * k, rgb(CREAM, 1.0), bw - 40.0);
        self.text(&e.score.to_string(), x, y - 150.0 * k, 78.0 * k, rgb(HONEY, 1.0), bw - 40.0);
        let stats = format!("{} ×{}     {} {}", tr("Комбо", "Combo"), e.best_combo, tr("Рекорд", "Best"), g.opts.best[e.mode as usize].max(e.score));
        self.text(&stats, x, y - 75.0 * k, 21.0 * k, rgb(CREAM, 1.0), bw - 40.0);
        let mut by = y - 5.0 * k;
        let free = pause && e.mode == Mode::Free;
        if pause {
            self.button(Action::Resume, tr("Продолжить", "Resume"), "", x, by, bw - 40.0, 68.0 * k, 0x2F6B3A);
            by += 80.0 * k;
            self.button(Action::Blades, tr("Клинок", "Blade"), blade_name(g.opts.blade), x, by, bw - 40.0, 68.0 * k, 0x143B38);
            by += 80.0 * k;
            if free {
                let v = if g.opts.free_bombs { tr("вкл", "on") } else { tr("выкл", "off") };
                self.button(Action::FreeBombs, tr("Бомбы", "Bombs"), v, x, by, bw - 40.0, 68.0 * k, 0x143B38);
                by += 80.0 * k;
                self.button(Action::Finish, tr("Завершить", "Finish"), "", x, by, bw - 40.0, 58.0 * k, 0x6B3A22);
            } else {
                self.button(Action::Home, tr("В меню", "Main menu"), "", x, by, bw - 40.0, 58.0 * k, 0x6B3A22);
            }
        } else {
            self.button(Action::Replay, tr("Ещё раз", "Play again"), "", x, by + 40.0 * k, bw - 40.0, 76.0 * k, 0x2F6B3A);
            self.button(Action::Home, tr("В меню", "Main menu"), "", x, by + 135.0 * k, bw - 40.0, 64.0 * k, 0x6B3A22);
        }
    }
}

impl View {
    pub fn new() -> Self {
        let font = Font;
        View { font, sprites: None, board: None }
    }

    pub fn loading(&self) {
        let dim = measure_text("Fruit Ninja…", Some(&self.font), 32, 1.0);
        draw_text_ex("Fruit Ninja…", (screen_width() - dim.width) * 0.5, screen_height() * 0.5,
            TextParams { font: Some(&self.font), font_size: 32, color: rgb(CREAM, 1.0), ..Default::default() });
    }

    /// Рисует кадр и возвращает зоны нажатия.
    pub fn draw(&mut self, g: &Game) -> Vec<(Rect, Action)> {
        let sprites = self.sprites.get_or_insert_with(Sprites::new);
        let s = unit();
        let (w, h) = logical_size();
        let night = g.opts.night;
        if self.board.as_ref().map_or(true, |b| b.1 != w || b.2 != h || b.3 != night) {
            self.board = Some((art::board(w, h, night), w, h, night));
        }
        clear_background(BLACK);
        // переход в логические координаты
        unsafe { get_internal_gl().quad_gl.push_model_matrix(Mat4::from_scale(vec3(s, s, 1.0))) };
        draw_texture_ex(&self.board.as_ref().unwrap().0, 0.0, 0.0, WHITE, DrawTextureParams { dest_size: Some(vec2(w, h)), ..Default::default() });
        let mut ui = Ui { font: &self.font, sprites, zones: vec![], s };
        if let Some(e) = &g.engine {
            if matches!(g.state, State::Play | State::Ending) {
                let (o, m) = projection(e);
                let shake = if g.opts.soft { Vec2::ZERO } else { vec2(e.shake_x, e.shake_y) };
                unsafe {
                    get_internal_gl().quad_gl.push_model_matrix(
                        Mat4::from_translation(vec3(o.x + shake.x * m, o.y + shake.y * m, 0.0)) * Mat4::from_scale(vec3(m, m, 1.0)));
                }
                ui.field(e, g.opts.soft, get_time() as f32);
                unsafe { get_internal_gl().quad_gl.pop_model_matrix() };
                ui.hud(g, e);
                if let Some(b) = e.bomb.as_ref().filter(|b| b.detonated) {
                    let fade = (1.0 - (b.age - b.fuse) / 0.3).max(0.0).powi(3);
                    let peak = if g.opts.soft { 0.15 } else if night { 0.15 } else { 1.0 };
                    draw_rectangle(0.0, 0.0, w, h, rgb(if night { 0xC5DEFF } else { 0xFFFFFF }, fade * peak));
                }
            }
        }
        match g.state {
            State::Home => ui.home(g),
            State::Blades => ui.blades(g),
            State::Pause | State::End => if let Some(e) = &g.engine { ui.panel(g, e) },
            _ => {}
        }
        if g.notice.1 > 0.0 {
            ui.pill(w * 0.5, h - 70.0, (w - 32.0).min(500.0), 64.0, rgb(0x10201F, g.notice.1.min(1.0) * 0.95));
            ui.text(&g.notice.0, w * 0.5, h - 70.0, 21.0, rgb(HONEY, g.notice.1.min(1.0)), (w - 60.0).min(470.0));
        }
        unsafe { get_internal_gl().quad_gl.pop_model_matrix() };
        ui.zones
    }
}
