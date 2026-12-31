//! Вся графика рисуется кодом один раз (tiny-skia) и дальше живёт в текстурах GPU.
use super::engine::{Kind, Rng};
use super::mq::{FilterMode, Texture2D};
use tiny_skia::*;

fn col(rgb: u32, a: f32) -> Color {
    Color::from_rgba8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, a.clamp(0.0, 255.0) as u8)
}

#[derive(Clone)]
pub enum Brush {
    Solid(u32, f32),
    /// центр, радиус, цвет/альфа в центре и на краю
    Radial(f32, f32, f32, u32, f32, u32, f32),
    /// вертикальный градиент
    Stripe(f32, f32, u32, u32),
}
use Brush::*;

impl Brush {
    fn paint(&self) -> Paint<'static> {
        let mut p = Paint { anti_alias: true, ..Paint::default() };
        match *self {
            Solid(c, a) => p.set_color(col(c, a)),
            Radial(x, y, r, c0, a0, c1, a1) => {
                let stops = vec![GradientStop::new(0.0, col(c0, a0)), GradientStop::new(1.0, col(c1, a1))];
                match RadialGradient::new(Point::from_xy(x, y), Point::from_xy(x, y), r.max(0.1), stops, SpreadMode::Pad, Transform::identity()) {
                    Some(s) => p.shader = s,
                    None => p.set_color(col(c0, a0)),
                }
            }
            Stripe(y0, y1, c0, c1) => {
                let stops = vec![GradientStop::new(0.0, col(c0, 255.0)), GradientStop::new(1.0, col(c1, 255.0))];
                match LinearGradient::new(Point::from_xy(0.0, y0), Point::from_xy(0.0, y1), stops, SpreadMode::Pad, Transform::identity()) {
                    Some(s) => p.shader = s,
                    None => p.set_color(col(c0, 255.0)),
                }
            }
        }
        p
    }
}

/// Отрезок контура: 2 числа — линия, 4 — квадратичная кривая, 6 — кубическая.
pub type Seg<'a> = &'a [f32];

fn path(points: &[Seg], close: bool) -> Option<Path> {
    let mut b = PathBuilder::new();
    b.move_to(points[0][0], points[0][1]);
    for s in &points[1..] {
        match s.len() {
            2 => b.line_to(s[0], s[1]),
            4 => b.quad_to(s[0], s[1], s[2], s[3]),
            _ => b.cubic_to(s[0], s[1], s[2], s[3], s[4], s[5]),
        }
    }
    if close { b.close(); }
    b.finish()
}

pub struct Canvas {
    pub pix: Pixmap,
    pub t: Transform,
    clip: Option<Mask>,
}

impl Canvas {
    pub fn new(w: u32, h: u32) -> Self {
        Canvas { pix: Pixmap::new(w.max(1), h.max(1)).expect("pixmap"), t: Transform::identity(), clip: None }
    }
    fn fill_path(&mut self, p: Option<Path>, b: Brush) {
        if let Some(p) = p { self.pix.fill_path(&p, &b.paint(), FillRule::Winding, self.t, self.clip.as_ref()); }
    }
    fn stroke_path(&mut self, p: Option<Path>, b: Brush, width: f32) {
        let stroke = Stroke { width, line_cap: LineCap::Round, ..Stroke::default() };
        if let Some(p) = p { self.pix.stroke_path(&p, &b.paint(), &stroke, self.t, self.clip.as_ref()); }
    }
    pub fn shape(&mut self, pts: &[Seg], b: Brush) { self.fill_path(path(pts, true), b) }
    pub fn outline(&mut self, pts: &[Seg], rgb: u32, width: f32, a: f32) { self.stroke_path(path(pts, true), Solid(rgb, a), width) }
    pub fn curve(&mut self, pts: &[Seg], rgb: u32, width: f32, a: f32) { self.stroke_path(path(pts, false), Solid(rgb, a), width) }
    pub fn line(&mut self, x: f32, y: f32, x1: f32, y1: f32, rgb: u32, width: f32, a: f32) {
        self.curve(&[&[x, y], &[x1, y1]], rgb, width, a)
    }
    pub fn circle(&mut self, x: f32, y: f32, r: f32, b: Brush) { self.fill_path(PathBuilder::from_circle(x, y, r), b) }
    pub fn dot(&mut self, x: f32, y: f32, r: f32, rgb: u32, a: f32) { self.circle(x, y, r, Solid(rgb, a)) }
    pub fn oval(&mut self, l: f32, t: f32, r: f32, btm: f32, b: Brush) {
        self.fill_path(Rect::from_ltrb(l, t, r, btm).and_then(PathBuilder::from_oval), b)
    }
    pub fn rect(&mut self, l: f32, t: f32, r: f32, btm: f32, b: Brush) {
        self.fill_path(Rect::from_ltrb(l, t, r, btm).map(PathBuilder::from_rect), b)
    }
    pub fn clip_rect(&mut self, l: f32, t: f32, r: f32, btm: f32) {
        let mut m = Mask::new(self.pix.width(), self.pix.height()).expect("mask");
        if let Some(rc) = Rect::from_ltrb(l, t, r, btm) {
            m.fill_path(&PathBuilder::from_rect(rc), FillRule::Winding, true, self.t);
        }
        self.clip = Some(m);
    }
    pub fn unclip(&mut self) { self.clip = None; }
    pub fn texture(&self) -> Texture2D {
        let mut rgba = Vec::with_capacity(self.pix.data().len());
        for p in self.pix.pixels() {
            let c = p.demultiply();
            rgba.extend_from_slice(&[c.red(), c.green(), c.blue(), c.alpha()]);
        }
        let t = Texture2D::from_rgba8(self.pix.width() as u16, self.pix.height() as u16, &rgba);
        t.set_filter(FilterMode::Linear);
        t
    }
}

// ---------- Фрукты. Координаты: центр (0,0), клетка 128×128 ----------

fn polish(c: &mut Canvas, x: f32, y: f32, s: f32) {
    c.circle(x, y, 14.0, Radial(x, y, 14.0, 0xFFFFE5, 115.0 * s, 0xFFFFFF, 0.0));
    c.shape(&[&[x - 8., y + 5.], &[x - 7., y - 4., x + 4., y - 9., x + 9., y - 6.], &[x + 4., y - 2., x - 2., y, x - 8., y + 5.]],
        Solid(0xFFFFFF, 169.0 * s));
    c.dot(x - 7.5, y + 7.0, 1.65, 0xFFFFED, 188.0 * s);
    c.dot(x + 4.0, y - 4.0, 1.35, 0xFFFFFF, 215.0 * s);
}

fn leaf(c: &mut Canvas, x: f32, y: f32, tilt: f32) {
    let old = c.t;
    c.t = c.t.pre_translate(x, y).pre_concat(Transform::from_rotate(tilt));
    c.curve(&[&[-2., 4.], &[-1., -5., 4., -13.]], 0x4C2915, 5.0, 255.0);
    c.line(-2.0, -0.5, 2.0, -11.0, 0xCB8547, 1.4, 255.0);
    c.shape(&[&[0., -7.], &[6., -24., 24., -19., 33., -15.], &[23., -10., 17., 4., 0., -7.]],
        Radial(12., -16., 21., 0xCDF755, 255., 0x0F672B, 255.));
    c.curve(&[&[1., -7.], &[13., -12., 27., -14.]], 0xE2FA75, 1.1, 200.0);
    c.t = old;
}

fn grain(c: &mut Canvas, n: usize, rx: f32, ry: f32, light: u32, dark: u32, seed: f32) {
    for i in 0..n {
        let a = i as f32 * 2.39996 + seed;
        let rr = ((i as f32 + 0.4) / n as f32).sqrt();
        let (x, y) = (rx * rr * a.cos(), ry * rr * a.sin());
        let radius = 0.43 + 0.19 * (i % 4) as f32;
        c.dot(x, y + 0.7, radius, light, 103.0);
        c.dot(x - 0.3, y - 0.3, radius, dark, 83.0);
    }
}

fn melon(c: &mut Canvas) {
    c.oval(-40., -41., 40., 41., Radial(-17., -21., 64., 0xD4EE5C, 255., 0x103F25, 255.));
    for k in -3i32..=3 {
        let kf = k as f32;
        let mut pts: Vec<[f32; 2]> = vec![];
        for sign in [-1.0f32, 1.0] {
            for i in 0..13 {
                let t = sign * (1.45 - i as f32 * 0.241667);
                let x = (kf * 11.25 + sign * (3.25 + 1.1 * (10. * t + kf).cos()) + 1.4 * (13. * t + 2. * kf).sin()) * t.cos();
                pts.push([x, 40.3 * t.sin()]);
            }
        }
        let segs: Vec<&[f32]> = pts.iter().map(|p| &p[..]).collect();
        c.shape(&segs, Solid(0x07482E, if k < 0 { 130. } else { 175. }));
    }
    c.curve(&[&[34., -19.], &[43., 3., 33., 27., 14., 35.]], 0xAFF978, 1.7, 151.);
    grain(c, 23, 36., 37., 0xF5FF75, 0x184319, 0.45);
    c.dot(0., -38.5, 2.6, 0x87521F, 255.);
    polish(c, -18., -22., 0.93);
}

fn citrus(c: &mut Canvas, lemon: bool) {
    if lemon {
        c.shape(&[&[-46., 0.], &[-46., -6., -39., -5., -34., -13.], &[-22., -38., 17., -42., 33., -14.],
            &[41., -5., 46., -7., 46., 0.], &[46., 4., 39., 5., 34., 14.], &[18., 39., -21., 39., -35., 13.],
            &[-38., 6., -46., 5., -46., 0.]], Radial(-16., -14., 58., 0xFFFDC0, 255., 0xE79A00, 255.));
        c.curve(&[&[36., 7.], &[23., 28., 2., 34., -14., 29.]], 0xFFF3A1, 1.7, 200.);
        c.dot(43., -0.3, 1.6, 0x865219, 255.);
    } else {
        c.oval(-39., -38., 39., 39., Radial(-15., -21., 61., 0xFFE56D, 255., 0xC74007, 255.));
        c.curve(&[&[35., -13.], &[42., 12., 23., 35., 2., 37.]], 0xFFD56E, 1.7, 208.);
        leaf(c, -2., -34., 7.);
    }
    grain(c, 71, 35., if lemon { 28. } else { 34. }, 0xFFFFAA, 0x984000, 0.17);
    polish(c, -18., -16., 0.65);
}

fn apple(c: &mut Canvas) {
    c.shape(&[&[0., -29.], &[-15., -42., -37., -35., -39., -15.], &[-44., 5., -28., 39., -13., 39.],
        &[-7., 39., -4., 35., 0., 35.], &[8., 35., 14., 44., 23., 34.], &[36., 22., 46., -9., 36., -24.],
        &[29., -37., 14., -38., 0., -29.]], Radial(-17., -17., 59., 0xFF9964, 255., 0x950A21, 255.));
    c.shape(&[&[-11., -27.], &[7., -4., -1., 24., -8., 30.], &[-9., 31., -21., 23., -22., 11.], &[-27., -6., -19., -22., -11., -27.]],
        Solid(0xFFAC60, 53.));
    c.curve(&[&[37., -15.], &[41., 1., 26., 33., 16., 36.]], 0xFFA790, 1.9, 164.);
    c.curve(&[&[-14., -29.], &[0., -21., 11., -30.]], 0x730E1D, 3., 183.);
    grain(c, 30, 34., 29., 0xFFDA8C, 0xB9291A, 4.);
    leaf(c, 0., -29., -3.);
    polish(c, -21., -17., 1.);
}

fn hairy(c: &mut Canvas, kiwi: bool) {
    if kiwi { c.oval(-35., -41., 35., 41., Radial(-17., -19., 59., 0xE1BD6B, 255., 0x613418, 255.)); }
    else { c.oval(-39., -39., 39., 40., Radial(-16., -18., 60., 0x996543, 255., 0x2C1513, 255.)); }
    let (rx, ry) = if kiwi { (33., 39.) } else { (37., 38.) };
    for i in 0..61 {
        let t = i as f32 * 2.39996;
        let s = ((i as f32 + 1.) / 61.).sqrt();
        let (x, y) = (rx * t.cos() * s, ry * t.sin() * s);
        let len = if kiwi { 2.4 } else { 7. } * (1. + 0.24 * (i % 3) as f32);
        c.line(x, y, x + (x / rx) * len * 0.5, y + len * (0.55 - y / ry * 0.7),
            if i % 2 == 1 { 0xF4C981 } else { 0x441A10 }, if kiwi { 0.93 } else { 1.3 }, 127.);
    }
    if !kiwi {
        for (x, y) in [(10., -15.), (20., -3.), (3., 0.)] {
            c.dot(x, y + 1.6, 5.2, 0xBB8751, 255.);
            c.dot(x, y, 5.1, 0x341B13, 255.);
            c.dot(x + 0.5, y + 0.8, 3.4, 0x1C0C0D, 255.);
        }
    } else {
        c.oval(-5., -40., 6., -34., Solid(0x6C3D19, 255.));
    }
    polish(c, -17., -18., 0.42);
    c.curve(&[&[rx - 0.5, 9.], &[rx * 0.82, 27., 14., ry - 1.]], 0xFFCD84, 1.6, 168.);
}

fn pineapple(c: &mut Canvas) {
    c.oval(-33., -31., 33., 43., Radial(-13., -16., 61., 0xFFE869, 255., 0x9E4612, 255.));
    for row in -3i32..4 {
        let y = 6. + row as f32 * 9.4;
        for k in -3i32..4 {
            let x = k as f32 * 13. + row.rem_euclid(2) as f32 * 6.5;
            if (x / 29.).powi(2) + ((y - 6.) / 34.).powi(2) > 0.97 { continue; }
            c.shape(&[&[x - 6., y], &[x, y - 8.5], &[x + 6., y], &[x, y + 8.5]], Solid(0x783712, 97.));
            c.shape(&[&[x - 5.8, y - 0.5], &[x, y - 7.], &[x + 5.8, y - 0.5], &[x, y + 4.]], Solid(0xFFF458, if x < 0. { 119. } else { 76. }));
            c.shape(&[&[x - 3.4, y], &[x, y + 1.], &[x + 3.4, y], &[x, y - 2.7]], Solid(0x7C541B, 165.));
            c.dot(x - 2., y - 3., 1., 0xFFFFAE, 164.);
        }
    }
    c.curve(&[&[30., 5.], &[31., 18., 21., 34., 10., 38.]], 0xFFC44C, 1.8, 201.);
    for (i, d) in [0.0f32, -15., 19., -32., 34., -23., 27., -9., 10.].into_iter().enumerate() {
        let (tx, ty) = (d, -61. + d.abs() * 0.7 + if i > 4 { 7. } else { 0. });
        let x0 = d * 0.29;
        c.shape(&[&[x0 - 6., -23.], &[d * 0.5 - 10., -38., tx, ty], &[d * 0.8 + 12., -42., x0 + 6., -22.], &[x0, -18.]],
            Radial(tx, ty + 4., 39., if d <= 0. { 0xB6EE3A } else { 0x68C455 }, 255., 0x155430, 255.));
        c.line(x0, -23., tx * 0.85, ty + 7., 0xD6EC7C, 1.1, 150.);
    }
    polish(c, -17., -6., 0.54);
}

fn arils(c: &mut Canvas, x: f32, y: f32, rx: f32, ry: f32, n: usize) {
    for i in 0..n {
        let t = 2.4 * i as f32;
        let d = ((i as f32 + 0.5) / n as f32).sqrt();
        let (xx, yy) = (x + d * rx * t.cos(), y + d * ry * t.sin());
        let r = if n > 18 { 2.6 } else { 2.1 } + 0.33 * (i % 3) as f32;
        c.dot(xx, yy, r, 0x870325, 255.);
        c.dot(xx - 0.6, yy - 0.6, r * 0.8, if i % 2 == 1 { 0xFF3153 } else { 0xDD0845 }, 255.);
        c.dot(xx - 1., yy - 1.6, r * 0.32, 0xFFD8B2, 199.);
    }
}

fn garnet(c: &mut Canvas) {
    c.oval(-39., -37., 39., 40., Radial(-17., -24., 68., 0xFF6867, 255., 0x68052D, 255.));
    c.shape(&[&[-11., -32.], &[-16., -51.], &[-7., -44.], &[0., -55.], &[6., -44.], &[16., -51.], &[10., -32.]],
        Stripe(-54., -31., 0xFFAB64, 0x970834));
    c.curve(&[&[-7., -43.], &[-2., -35., 7., -43.]], 0x680617, 2., 194.);
    grain(c, 23, 33., 32., 0xFBBA59, 0x5E0729, 3.);
    c.curve(&[&[35., -11.], &[44., 9., 19., 40., 1., 37.]], 0xFFABA0, 2., 179.);
    c.shape(&[&[0., -3.], &[11., -12., 22., -2., 26., 7.], &[25., 24., 17., 25., 6., 23.], &[-2., 17., -6., 3., 0., -3.]],
        Solid(0xFFE6AC, 231.));
    arils(c, 11., 9., 12., 13., 15);
    polish(c, -18., -17., 1.13);
}

fn banana(c: &mut Canvas, kind: Kind, half: bool) {
    let (top, bottom) = match kind {
        Kind::Freeze => (0xA0FFFF, 0x3287FD), Kind::Frenzy => (0xFF988B, 0xEE2667), Kind::Double => (0xFFF374, 0xFF8E1E),
        _ => (0xFFFBA5, 0xDB8410),
    };
    let curve: [Seg; 7] = [&[-45., -17.], &[-37., -19.], &[-20., 9., 21., 1., 35., -29.], &[43., -27.],
        &[48., 5., 24., 39., -10., 32.], &[-33., 28., -46., 6., -45., -17.], &[-45., -17.]];
    c.shape(&curve, Radial(-13., -6., 59., top, 255., bottom, 255.));
    c.outline(&curve, bottom, 2., 255.);
    c.shape(&[&[-37., 3.], &[-18., 32., 24., 21., 41., -13.], &[37., 13., 11., 34., -10., 30.], &[-23., 28., -37., 12., -37., 3.]],
        Solid(bottom, 186.));
    c.curve(&[&[-36., -6.], &[-22., 14., 11., 24., 34., -13.]], 0xFFFBD4, 3.6, 201.);
    c.curve(&[&[-30., 11.], &[-14., 26., 19., 21., 33., 0.]], 0xFFFC82, 1.6, 169.);
    c.line(38., -26., 41., -33., 0x866130, 7., 255.);
    c.line(40., -33., 43., -36., 0x49301D, 5., 255.);
    c.line(-44., -18., -41., -20., 0x553320, 6., 255.);
    for (x, y) in [(-32., 3.), (-25., 16.), (-22., 14.), (11., 26.), (32., -2.), (3., 19.)] { c.dot(x, y, 1.1, 0x754116, 121.); }
    if half || kind == Kind::Banana { return; }
    c.circle(0., -7., 27., Radial(0., -7., 27., top, 177., bottom, 0.));
    c.circle(0., -7., 22., Radial(-7., -16., 32., 0x395265, 255., 0x0B1928, 255.));
    match kind {
        Kind::Freeze => for j in 0..3 {
            let a = j as f32 * std::f32::consts::FRAC_PI_3;
            let (u, v) = (a.cos(), a.sin());
            c.line(-u * 14., -7. - v * 14., u * 14., -7. + v * 14., top, 3., 255.);
        },
        Kind::Frenzy => c.shape(&[&[2., -21.], &[-11., -4.], &[-1., -4.], &[-5., 8.], &[12., -10.], &[4., -10.], &[9., -21.]], Solid(top, 255.)),
        _ => {
            // «×2» штрихами, чтобы не тащить растеризацию шрифта
            c.line(-13., -11., -4., -2., top, 3., 255.);
            c.line(-13., -2., -4., -11., top, 3., 255.);
            c.curve(&[&[2., -12.], &[4., -17., 14., -17., 13., -11.], &[2., 1.], &[14., 1.]], top, 3., 255.);
        }
    }
}

fn bomb(c: &mut Canvas) {
    c.circle(0., 0., 39., Radial(-17., -21., 57., 0x788898, 255., 0x080D17, 255.));
    c.curve(&[&[-38., 1.], &[-37., -26., -13., -41., 9., -36.]], 0xDAEAFC, 1.5, 180.);
    c.curve(&[&[35., -10.], &[44., 5., 25., 35., 4., 36.]], 0xFF9372, 2.1, 178.);
    grain(c, 29, 34., 34., 0xAEC3CC, 0x080B15, 0.12);
    c.rect(-10.5, -44.5, 10.5, -31.5, Solid(0x10121C, 255.));
    c.rect(-9.5, -44., 5.5, -36., Solid(0x475161, 255.));
    c.line(-1., -43., 8.8, -50.8, 0x723719, 5., 255.);
    c.dot(8.8, -50.8, 3.6, 0xFFE779, 255.);
    c.dot(8.8, -50.8, 1.9, 0xFFFFFF, 255.);
    for (off, w, color) in [(2., 11., 0x401322), (0., 10., 0xAA1622), (-1., 8., 0xFF3943), (-3., 1.6, 0xFF988B)] {
        for s in [-1.0f32, 1.0] { c.line(-13., 3. + off - 13. * s, 13., 3. + off + 13. * s, color, w, 255.); }
    }
    polish(c, -19., -22., 0.74);
}

fn cut_face(c: &mut Canvas, kind: Kind) {
    use Kind::*;
    if matches!(kind, Banana | Freeze | Frenzy | Double) {
        c.oval(-10., -0.5, 10., 32., Solid(0xFFD870, 255.));
        c.oval(-8., 2., 8., 30., Radial(-3., 7., 25., 0xFFFFEE, 255., 0xF9D990, 255.));
        for i in [-1.0f32, 0., 1.] { c.dot(i * 3., 16. + i * 2., 0.9, 0x925723, 255.); }
        return;
    }
    let y = if kind == Pineapple { 5. } else { 0. };
    let h = match kind { Lemon => 31., Apple | Pomegranate => 35., _ => 38. };
    let old = c.t;
    c.t = c.t.pre_translate(-1., y).pre_scale(0.49, h / 38.);
    match kind {
        Coconut => {
            c.dot(0., 0., 39., 0x5B331D, 255.);
            c.dot(0., 0., 36., 0xFFFDF2, 255.);
            c.circle(0., 0., 24., Radial(6., 16., 33., 0xB9AA80, 255., 0x39211C, 255.));
        }
        Orange | Lemon => {
            let l = kind == Lemon;
            c.dot(0., 0., 39., if l { 0xFFDC50 } else { 0xFF8118 }, 255.);
            c.dot(0., 0., 36., 0xFFF2C9, 255.);
            c.circle(0., 0., 32., Radial(-7., -15., 49., if l { 0xFFF986 } else { 0xFFDE60 }, 255., if l { 0xEFB716 } else { 0xE95C00 }, 255.));
            for i in 0..9 {
                let a = 0.16 + i as f32 * std::f32::consts::TAU / 9.;
                c.line(0., 0., 33. * a.cos(), 33. * a.sin(), 0xFFFDE9, 2.1, 221.);
            }
            c.dot(0., 0., 4., 0xFFF5D0, 255.);
        }
        Watermelon => {
            c.dot(0., 0., 40., 0x13442A, 255.);
            c.dot(0., 0., 38., 0xC6E977, 255.);
            c.dot(0., 0., 35., 0xFFF7CB, 255.);
            c.circle(0., 0., 32., Radial(-15., -16., 52., 0xFF7165, 255., 0xD61041, 255.));
            grain(c, 17, 26., 24., 0xFED3AA, 0xAB0A24, 0.33);
            for i in 0..9 {
                let t = i as f32 * 0.698;
                let (x, y) = (21. * t.cos(), 21. * t.sin());
                c.oval(x - 2.6, y - 3.4, x + 2.6, y + 3.4, Solid(0x301825, 255.));
            }
        }
        Kiwi => {
            c.dot(0., 0., 39., 0x8B541D, 255.);
            c.circle(0., 0., 36., Radial(-7., -11., 45., 0xE6F579, 255., 0x69AB08, 255.));
            for i in 0..19 {
                let t = i as f32 * 0.3307;
                let (x, y) = (t.cos(), t.sin());
                c.line(7. * x, 7. * y, 30. * x, 30. * y, 0xFFF7BE, 1.3, 129.);
                let d = 17. + (i % 3) as f32;
                c.line(d * x, d * y, (d + 2.7) * x, (d + 2.7) * y, 0x1B2614, 2.5, 255.);
            }
            c.oval(-9., -13., 9., 13., Solid(0xFFFCBC, 255.));
        }
        Apple => {
            c.dot(0., 0., 37., 0xDC223A, 255.);
            c.oval(-33., -34., 33., 34., Radial(-7., -11., 41., 0xFFFFFF, 255., 0xFFE29A, 255.));
            c.curve(&[&[-3., -27.], &[1., -2., 0., 25.]], 0xCEA164, 3.2, 173.);
            for s in [-1.0f32, 1.0] { c.oval(s * 8. - 3., -1., s * 8. + 3., 7., Solid(0x56301F, 255.)); }
        }
        Pineapple => {
            c.dot(0., 0., 38., 0xAA6316, 255.);
            c.circle(0., 0., 35., Radial(-12., -16., 53., 0xFFF8A6, 255., 0xF4A01C, 255.));
            for j in 0..14 {
                let t = j as f32 * 0.4488;
                c.line(11. * t.cos(), 11. * t.sin(), 32. * t.cos(), 32. * t.sin(), 0xFFD33F, 2.4, 255.);
            }
            c.dot(0., 0., 10., 0xFFF6BF, 255.);
        }
        _ => {
            c.circle(0., 0., 38., Radial(-7., -16., 46., 0xFFFAD9, 255., 0xF2B68B, 255.));
            for i in 0..5 {
                let a = 1.2566 * i as f32;
                arils(c, 20. * a.cos(), 20. * a.sin(), 11., 11., 11);
            }
            arils(c, 0., 0., 7., 7., 7);
        }
    }
    c.curve(&[&[-28., -11.], &[-21., -29., 1., -35.]], 0xFFFFFD, 1.8, 154.);
    c.t = old;
}

/// half: 0 — целый; -1/1 — половинки (для фруктов левая срезается, правая зеркалится при выводе).
fn fruit(kind: Kind, half: i8) -> Texture2D {
    use Kind::*;
    let mut c = Canvas::new(256, 256);
    c.t = Transform::from_row(2., 0., 0., 2., 128., 128.);
    if half != 0 { c.clip_rect(-63., -63., 0., 63.); }
    match kind {
        Watermelon => melon(&mut c),
        Orange | Lemon => citrus(&mut c, kind == Lemon),
        Apple => apple(&mut c),
        Banana | Freeze | Frenzy | Double => banana(&mut c, kind, half != 0),
        Kiwi | Coconut => hairy(&mut c, kind == Kiwi),
        Pineapple => pineapple(&mut c),
        Pomegranate => garnet(&mut c),
        _ => bomb(&mut c),
    }
    c.unclip();
    if half != 0 { cut_face(&mut c, kind); }
    c.texture()
}

fn soft(rgb: u32, inner: f32) -> Texture2D {
    let mut c = Canvas::new(64, 64);
    c.circle(32., 32., 32., Radial(32., 32., 32., rgb, inner, rgb, 0.));
    c.texture()
}

fn splat(seed: u64) -> Texture2D {
    let mut c = Canvas::new(128, 128);
    let mut r = Rng::new(seed);
    let mut pts: Vec<[f32; 2]> = vec![];
    for i in 0..30 {
        let a = i as f32 / 30. * std::f32::consts::TAU;
        let d = if i % 3 == 0 { r.range(36., 48.) } else { r.range(24., 33.) };
        pts.push([64. + d * a.cos(), 64. + d * 0.85 * a.sin()]);
    }
    let segs: Vec<&[f32]> = pts.iter().map(|p| &p[..]).collect();
    c.shape(&segs, Solid(0xFFFFFF, 205.));
    for _ in 0..14 {
        let (a, d) = (r.range(0., 6.28), r.range(40., 60.));
        c.dot(64. + d * a.cos(), 64. + d * a.sin(), r.range(1.5, 4.5), 0xFFFFFF, 200.);
    }
    c.texture()
}

pub struct Sprites {
    whole: Vec<Texture2D>,
    left: Vec<Texture2D>,
    pub splats: [Texture2D; 3],
    pub glow: Texture2D,
    pub shadow: Texture2D,
}

impl Sprites {
    pub fn new() -> Self {
        Sprites {
            whole: Kind::ALL.iter().map(|&k| fruit(k, 0)).collect(),
            left: Kind::ALL.iter().map(|&k| fruit(k, if k == Kind::Bomb { 0 } else { -1 })).collect(),
            splats: [splat(11), splat(23), splat(47)],
            glow: soft(0xFFFFFF, 255.),
            shadow: soft(0x120710, 185.),
        }
    }
    /// Возвращает текстуру и нужно ли зеркалить её по X.
    pub fn get(&self, kind: Kind, side: i8) -> (&Texture2D, bool) {
        match side {
            0 => (&self.whole[kind as usize], false),
            s => (&self.left[kind as usize], s > 0),
        }
    }
}

/// Фон: кедровые доски или обожжённое дерево (ночная доска).
pub fn board(w: f32, h: f32, night: bool) -> Texture2D {
    let scale = (1400.0 / w.max(h)).min(1.5);
    let mut c = Canvas::new((w * scale) as u32, (h * scale) as u32);
    c.t = Transform::from_scale(scale, scale);
    let mut r = Rng::new(if night { 18376 } else { 105197 });
    let rows = ((h / 130.).round() as i32).clamp(4, 15);
    let dh = h / rows as f32;
    let day = [(0xA6643C, 0x824522), (0xAC7047, 0x8B492B), (0x8D4F2A, 0x70381E), (0xA76238, 0x7B4025), (0x91512F, 0x7E4429)];
    let dark = [(0x252A2D, 0x141519), (0x252426, 0x131417), (0x28282A, 0x17181B), (0x202326, 0x121418)];
    for i in 0..rows {
        let top = i as f32 * dh;
        let (a, b) = if night { dark[r.int(0, 3)] } else { day[r.int(0, 4)] };
        c.rect(0., top, w, top + dh + 1., Stripe(top, top + dh, a, b));
        // волокна и сучок
        let knot = (r.range(0.15, 0.85) * w, top + r.range(0.3, 0.7) * dh);
        for j in 0..16 {
            let y = top + dh * (j as f32 + r.range(0.1, 0.9)) / 16.;
            let push = if (y - knot.1).abs() < 26. { (26. - (y - knot.1).abs()) * (y - knot.1).signum() } else { 0. };
            let color = if night { if j % 2 == 0 { 0x020307 } else { 0x9AB1C8 } } else if j % 2 == 0 { 0x3A1605 } else { 0xFFC985 };
            let a = if j % 2 == 0 { r.range(30., 75.) } else { r.range(14., 38.) };
            c.curve(&[&[-5., y + r.range(-5., 5.)], &[knot.0 * 0.6, y, knot.0 - 60., y, knot.0, y + push],
                &[knot.0 + 60., y, knot.0 + (w - knot.0) * 0.4, y, w + 5., y + r.range(-5., 5.)]], color, r.range(0.8, 2.6), a);
        }
        for (k, al) in [(1.0f32, 110.), (0.55, 160.)] {
            c.oval(knot.0 - 16. * k, knot.1 - 7. * k, knot.0 + 16. * k, knot.1 + 7. * k, Solid(if night { 0x05070B } else { 0x351406 }, al));
        }
        c.line(0., top, w, top, if night { 0x020304 } else { 0x1A0904 }, 3.5, 235.);
        c.line(0., top + 3., w, top + 3., if night { 0x718298 } else { 0xFFD69C }, 1.4, 70.);
        if !night {
            for x in [19., w - 19.] {
                c.dot(x, top + dh * 0.53, 4.6, 0x381906, 235.);
                c.circle(x, top + dh * 0.53, 3.6, Radial(x - 1.2, top + dh * 0.53 - 1.6, 5., 0xD6BCA0, 255., 0x252127, 255.));
            }
        }
    }
    let d = w.hypot(h);
    if night {
        c.rect(0., 0., w, h, Radial(w * 0.73, h * 0.08, d * 0.64, 0x83B4E9, 47., 0x415584, 0.));
        c.rect(0., 0., w, h, Radial(w * 0.5, h * 0.35, d * 0.66, 0x070D1E, 0., 0x010310, 150.));
    } else {
        c.rect(0., 0., w, h, Radial(w * 0.22, h * 0.14, d * 0.74, 0xFFE5AB, 30., 0xEB8F45, 0.));
        c.rect(0., 0., w, h, Radial(w * 0.46, h * 0.42, d * 0.65, 0x2B1306, 0., 0x150807, 135.));
    }
    c.texture()
}
