//! Minimal macroquad compatibility shim backed directly by our OpenGL ES 2.0 `crate::gl::Renderer`.
#![allow(dead_code)]

use crate::gl::{Color as GlColor, Renderer};
use std::cell::RefCell;
use std::ops::{Add, Div, Mul, Sub};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec2 {
    pub x: f32,
    pub y: f32,
}

impl Vec2 {
    pub const ZERO: Self = Self { x: 0.0, y: 0.0 };
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}

pub const fn vec2(x: f32, y: f32) -> Vec2 {
    Vec2 { x, y }
}

impl Add for Vec2 {
    type Output = Self;
    fn add(self, o: Self) -> Self {
        Self { x: self.x + o.x, y: self.y + o.y }
    }
}
impl Sub for Vec2 {
    type Output = Self;
    fn sub(self, o: Self) -> Self {
        Self { x: self.x - o.x, y: self.y - o.y }
    }
}
impl Mul<f32> for Vec2 {
    type Output = Self;
    fn mul(self, s: f32) -> Self {
        Self { x: self.x * s, y: self.y * s }
    }
}
impl Div<f32> for Vec2 {
    type Output = Self;
    fn div(self, s: f32) -> Self {
        Self { x: self.x / s, y: self.y / s }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Vec3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}
pub const fn vec3(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3 { x, y, z }
}

/// 2D affine transform (translation + uniform scale) matching view.rs usage of `Mat4`.
#[derive(Clone, Copy, Debug)]
pub struct Mat4 {
    pub tx: f32,
    pub ty: f32,
    pub sc: f32,
}

impl Mat4 {
    pub fn identity() -> Self {
        Self { tx: 0.0, ty: 0.0, sc: 1.0 }
    }
    pub fn from_scale(v: Vec3) -> Self {
        Self { tx: 0.0, ty: 0.0, sc: v.x }
    }
    pub fn from_translation(v: Vec3) -> Self {
        Self { tx: v.x, ty: v.y, sc: 1.0 }
    }
}

impl Mul for Mat4 {
    type Output = Self;
    fn mul(self, rhs: Self) -> Self {
        Self {
            tx: self.tx + self.sc * rhs.tx,
            ty: self.ty + self.sc * rhs.ty,
            sc: self.sc * rhs.sc,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
    pub fn contains(&self, p: Vec2) -> bool {
        p.x >= self.x && p.x <= self.x + self.w && p.y >= self.y && p.y <= self.y + self.h
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Color {
    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }
    fn to_gl(self) -> GlColor {
        GlColor { r: self.r, g: self.g, b: self.b, a: self.a }
    }
}

pub const WHITE: Color = Color::new(1.0, 1.0, 1.0, 1.0);
pub const BLACK: Color = Color::new(0.0, 0.0, 0.0, 1.0);

#[derive(Clone, Copy, Debug)]
pub enum FilterMode {
    Linear,
    Nearest,
}

#[derive(Clone, Debug)]
pub struct Texture2D {
    pub id: u32,
    pub w: u32,
    pub h: u32,
}

impl Texture2D {
    pub fn from_rgba8(w: u16, h: u16, bytes: &[u8]) -> Self {
        // tiny-skia produces premultiplied RGBA; unpremultiply for standard SRC_ALPHA blending
        let mut unpremul = Vec::with_capacity(bytes.len());
        for px in bytes.chunks_exact(4) {
            let a = px[3];
            if a == 0 {
                unpremul.extend_from_slice(&[0, 0, 0, 0]);
            } else if a == 255 {
                unpremul.extend_from_slice(px);
            } else {
                let af = 255.0 / a as f32;
                unpremul.push(((px[0] as f32 * af).min(255.0)) as u8);
                unpremul.push(((px[1] as f32 * af).min(255.0)) as u8);
                unpremul.push(((px[2] as f32 * af).min(255.0)) as u8);
                unpremul.push(a);
            }
        }
        let id = with_renderer(|r| r.upload_rgba_texture(w as u32, h as u32, &unpremul)).unwrap_or(0);
        Self { id, w: w as u32, h: h as u32 }
    }

    pub fn set_filter(&self, _mode: FilterMode) {}
}

#[derive(Clone, Copy, Default)]
pub struct DrawTextureParams {
    pub dest_size: Option<Vec2>,
    pub rotation: f32,
    pub flip_x: bool,
    pub flip_y: bool,
}

#[derive(Clone, Copy, Default)]
pub struct Font;

#[derive(Clone, Copy)]
pub struct TextParams<'a> {
    pub font: Option<&'a Font>,
    pub font_size: u16,
    pub font_scale: f32,
    pub color: Color,
}

impl Default for TextParams<'_> {
    fn default() -> Self {
        Self { font: None, font_size: 16, font_scale: 1.0, color: WHITE }
    }
}

pub struct TextDimensions {
    pub width: f32,
    pub height: f32,
    pub offset_y: f32,
}

struct Ctx {
    renderer: *mut Renderer,
    stack: Vec<Mat4>,
    time: f64,
    dp_w: f32,
    dp_h: f32,
}

thread_local! {
    static CTX: RefCell<Ctx> = RefCell::new(Ctx {
        renderer: std::ptr::null_mut(),
        stack: vec![Mat4::identity()],
        time: 0.0,
        dp_w: 392.0,
        dp_h: 872.0,
    });
}

pub fn begin_frame(r: &mut Renderer, time: f64) {
    let (dw, dh) = (r.dp_w(), r.dp_h());
    CTX.with(|c| {
        let mut c = c.borrow_mut();
        c.renderer = r as *mut Renderer;
        c.stack.clear();
        c.stack.push(Mat4::identity());
        c.time = time;
        c.dp_w = dw;
        c.dp_h = dh;
    });
}

pub fn set_screen_size(dp_w: f32, dp_h: f32, time: f64) {
    CTX.with(|c| {
        let mut c = c.borrow_mut();
        c.dp_w = dp_w;
        c.dp_h = dp_h;
        c.time = time;
    });
}

pub fn end_frame() {
    CTX.with(|c| {
        let mut c = c.borrow_mut();
        c.renderer = std::ptr::null_mut();
        c.stack.clear();
        c.stack.push(Mat4::identity());
    });
}

fn with_renderer<T>(f: impl FnOnce(&mut Renderer) -> T) -> Option<T> {
    CTX.with(|c| {
        let ptr = c.borrow().renderer;
        if ptr.is_null() {
            None
        } else {
            Some(f(unsafe { &mut *ptr }))
        }
    })
}

fn cur_mat() -> Mat4 {
    CTX.with(|c| *c.borrow().stack.last().unwrap_or(&Mat4::identity()))
}

fn xform(x: f32, y: f32) -> (f32, f32) {
    let m = cur_mat();
    (m.tx + x * m.sc, m.ty + y * m.sc)
}

pub struct QuadGl;
impl QuadGl {
    pub fn push_model_matrix(&mut self, mat: Mat4) {
        CTX.with(|c| {
            let mut c = c.borrow_mut();
            let top = *c.stack.last().unwrap_or(&Mat4::identity());
            c.stack.push(top * mat);
        });
    }
    pub fn pop_model_matrix(&mut self) {
        CTX.with(|c| {
            let mut c = c.borrow_mut();
            if c.stack.len() > 1 {
                c.stack.pop();
            }
        });
    }
}

pub struct InternalGl {
    pub quad_gl: QuadGl,
}

pub unsafe fn get_internal_gl() -> InternalGl {
    InternalGl { quad_gl: QuadGl }
}

pub fn screen_width() -> f32 {
    CTX.with(|c| c.borrow().dp_w)
}

pub fn screen_height() -> f32 {
    CTX.with(|c| c.borrow().dp_h)
}

pub fn get_time() -> f64 {
    CTX.with(|c| c.borrow().time)
}

pub fn clear_background(col: Color) {
    with_renderer(|r| r.clear(col.to_gl()));
}

pub fn draw_rectangle(x: f32, y: f32, w: f32, h: f32, col: Color) {
    let m = cur_mat();
    let (dx, dy) = (m.tx + x * m.sc, m.ty + y * m.sc);
    with_renderer(|r| r.rect(dx, dy, w * m.sc, h * m.sc, 0.0, col.to_gl()));
}

pub fn draw_rectangle_lines(x: f32, y: f32, w: f32, h: f32, thickness: f32, col: Color) {
    let m = cur_mat();
    let (dx, dy) = (m.tx + x * m.sc, m.ty + y * m.sc);
    let dw = w * m.sc;
    let dh = h * m.sc;
    let t = (thickness * m.sc).max(1.0);
    let c = col.to_gl();
    with_renderer(|r| {
        r.rect(dx, dy, dw, t, 0.0, c);
        r.rect(dx, dy + dh - t, dw, t, 0.0, c);
        r.rect(dx, dy + t, t, (dh - 2.0 * t).max(0.0), 0.0, c);
        r.rect(dx + dw - t, dy + t, t, (dh - 2.0 * t).max(0.0), 0.0, c);
    });
}

pub fn draw_circle(x: f32, y: f32, radius: f32, col: Color) {
    let m = cur_mat();
    let (dx, dy) = (m.tx + x * m.sc, m.ty + y * m.sc);
    with_renderer(|r| r.circle(dx, dy, radius * m.sc, col.to_gl()));
}

pub fn draw_line(x1: f32, y1: f32, x2: f32, y2: f32, thickness: f32, col: Color) {
    let m = cur_mat();
    let (ax, ay) = (m.tx + x1 * m.sc, m.ty + y1 * m.sc);
    let (bx, by) = (m.tx + x2 * m.sc, m.ty + y2 * m.sc);
    with_renderer(|r| r.line(ax, ay, bx, by, (thickness * m.sc).max(1.0), col.to_gl()));
}

pub fn draw_triangle(v1: Vec2, v2: Vec2, v3: Vec2, col: Color) {
    let (x1, y1) = xform(v1.x, v1.y);
    let (x2, y2) = xform(v2.x, v2.y);
    let (x3, y3) = xform(v3.x, v3.y);
    with_renderer(|r| r.triangle(x1, y1, x2, y2, x3, y3, col.to_gl()));
}

pub fn draw_poly(x: f32, y: f32, sides: u8, radius: f32, rotation: f32, col: Color) {
    let n = sides.max(3) as usize;
    let rot = rotation.to_radians();
    let c = vec2(x, y);
    for i in 0..n {
        let a0 = rot + std::f32::consts::TAU * (i as f32 / n as f32);
        let a1 = rot + std::f32::consts::TAU * ((i + 1) as f32 / n as f32);
        let p0 = vec2(x + radius * a0.cos(), y + radius * a0.sin());
        let p1 = vec2(x + radius * a1.cos(), y + radius * a1.sin());
        draw_triangle(c, p0, p1, col);
    }
}

pub fn draw_poly_lines(x: f32, y: f32, sides: u8, radius: f32, rotation: f32, thickness: f32, col: Color) {
    let n = sides.max(3) as usize;
    let rot = rotation.to_radians();
    for i in 0..n {
        let a0 = rot + std::f32::consts::TAU * (i as f32 / n as f32);
        let a1 = rot + std::f32::consts::TAU * ((i + 1) as f32 / n as f32);
        draw_line(
            x + radius * a0.cos(),
            y + radius * a0.sin(),
            x + radius * a1.cos(),
            y + radius * a1.sin(),
            thickness,
            col,
        );
    }
}

pub fn draw_texture_ex(tex: &Texture2D, x: f32, y: f32, col: Color, params: DrawTextureParams) {
    let m = cur_mat();
    let sz = params.dest_size.unwrap_or_else(|| vec2(tex.w as f32, tex.h as f32));
    let (dx, dy) = (m.tx + x * m.sc, m.ty + y * m.sc);
    with_renderer(|r| {
        r.draw_rgba_tex(tex.id, dx, dy, sz.x * m.sc, sz.y * m.sc, params.rotation, params.flip_x, col.to_gl());
    });
}

pub fn measure_text(text: &str, _font: Option<&Font>, font_size: u16, font_scale: f32) -> TextDimensions {
    let m = cur_mat();
    let sp = (font_size as f32 * font_scale * m.sc).max(6.0);
    let w_dp = with_renderer(|r| r.measure_text(text, sp, true)).unwrap_or(0.0);
    let w_logical = if m.sc > 0.001 { w_dp / m.sc } else { w_dp };
    let h_logical = font_size as f32 * font_scale;
    TextDimensions { width: w_logical, height: h_logical, offset_y: h_logical * 0.8 }
}

pub fn draw_text_ex(text: &str, x: f32, y: f32, params: TextParams<'_>) {
    let m = cur_mat();
    let (dx, dy) = (m.tx + x * m.sc, m.ty + y * m.sc);
    let sp = (params.font_size as f32 * params.font_scale * m.sc).max(6.0);
    with_renderer(|r| r.text(text, dx, dy, sp, true, params.color.to_gl()));
}

pub fn delete_texture(tex: &Texture2D) {
    with_renderer(|r| r.delete_texture(tex.id));
}
