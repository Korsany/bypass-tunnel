//! Minimal zero-dependency OpenGL ES 2.0 SDF UI renderer with native Android system-font glyph atlas.
use std::collections::HashMap;
use std::ffi::{c_char, c_float, c_int, c_uint, c_void, CString};

type GLenum = c_uint;
type GLuint = c_uint;
type GLint = c_int;
type GLsizei = c_int;
type GLfloat = c_float;
type GLboolean = u8;
type GLbitfield = c_uint;

const GL_COLOR_BUFFER_BIT: GLbitfield = 0x00004000;
const GL_BLEND: GLenum = 0x0BE2;
const GL_SRC_ALPHA: GLenum = 0x0302;
const GL_ONE_MINUS_SRC_ALPHA: GLenum = 0x0303;
const GL_SCISSOR_TEST: GLenum = 0x0C11;
const GL_TEXTURE_2D: GLenum = 0x0DE1;
const GL_TEXTURE0: GLenum = 0x84C0;
const GL_ALPHA: GLenum = 0x1906;
const GL_RGBA: GLenum = 0x1908;
const GL_UNSIGNED_BYTE: GLenum = 0x1401;
const GL_FLOAT: GLenum = 0x1406;
const GL_LINEAR: GLint = 0x2601;
const GL_CLAMP_TO_EDGE: GLint = 0x812F;
const GL_TEXTURE_MIN_FILTER: GLenum = 0x2801;
const GL_TEXTURE_MAG_FILTER: GLenum = 0x2800;
const GL_TEXTURE_WRAP_S: GLenum = 0x2802;
const GL_TEXTURE_WRAP_T: GLenum = 0x2803;
const GL_UNPACK_ALIGNMENT: GLenum = 0x0CF5;
const GL_VERTEX_SHADER: GLenum = 0x8B31;
const GL_FRAGMENT_SHADER: GLenum = 0x8B30;
const GL_COMPILE_STATUS: GLenum = 0x8B81;
const GL_LINK_STATUS: GLenum = 0x8B82;
const GL_TRIANGLES: GLenum = 0x0004;
const GL_TRIANGLE_STRIP: GLenum = 0x0005;

#[link(name = "GLESv2")]
extern "C" {
    fn glClearColor(r: GLfloat, g: GLfloat, b: GLfloat, a: GLfloat);
    fn glClear(mask: GLbitfield);
    fn glViewport(x: GLint, y: GLint, w: GLsizei, h: GLsizei);
    fn glEnable(cap: GLenum);
    fn glDisable(cap: GLenum);
    fn glBlendFunc(sfactor: GLenum, dfactor: GLenum);
    fn glScissor(x: GLint, y: GLint, w: GLsizei, h: GLsizei);
    fn glCreateShader(ty: GLenum) -> GLuint;
    fn glShaderSource(shader: GLuint, count: GLsizei, string: *const *const c_char, length: *const GLint);
    fn glCompileShader(shader: GLuint);
    fn glGetShaderiv(shader: GLuint, pname: GLenum, params: *mut GLint);
    fn glDeleteShader(shader: GLuint);
    fn glCreateProgram() -> GLuint;
    fn glAttachShader(program: GLuint, shader: GLuint);
    fn glLinkProgram(program: GLuint);
    fn glGetProgramiv(program: GLuint, pname: GLenum, params: *mut GLint);
    fn glUseProgram(program: GLuint);
    fn glDeleteProgram(program: GLuint);
    fn glGetUniformLocation(program: GLuint, name: *const c_char) -> GLint;
    fn glGetAttribLocation(program: GLuint, name: *const c_char) -> GLint;
    fn glEnableVertexAttribArray(index: GLuint);
    fn glVertexAttribPointer(index: GLuint, size: GLint, ty: GLenum, normalized: GLboolean, stride: GLsizei, pointer: *const c_void);
    fn glUniform1i(loc: GLint, v0: GLint);
    fn glUniform1f(loc: GLint, v0: GLfloat);
    fn glUniform2f(loc: GLint, v0: GLfloat, v1: GLfloat);
    fn glUniform4f(loc: GLint, v0: GLfloat, v1: GLfloat, v2: GLfloat, v3: GLfloat);
    fn glDrawArrays(mode: GLenum, first: GLint, count: GLsizei);
    fn glGenTextures(n: GLsizei, textures: *mut GLuint);
    fn glDeleteTextures(n: GLsizei, textures: *const GLuint);
    fn glActiveTexture(texture: GLenum);
    fn glBindTexture(target: GLenum, texture: GLuint);
    fn glTexParameteri(target: GLenum, pname: GLenum, param: GLint);
    fn glPixelStorei(pname: GLenum, param: GLint);
    fn glTexImage2D(target: GLenum, level: GLint, internal: GLint, w: GLsizei, h: GLsizei, border: GLint, format: GLenum, ty: GLenum, data: *const c_void);
    fn glTexSubImage2D(target: GLenum, level: GLint, xoff: GLint, yoff: GLint, w: GLsizei, h: GLsizei, format: GLenum, ty: GLenum, data: *const c_void);
}

#[derive(Clone, Copy)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Color {
    pub const fn hex(v: u32) -> Self {
        Self {
            r: ((v >> 16) & 0xFF) as f32 / 255.0,
            g: ((v >> 8) & 0xFF) as f32 / 255.0,
            b: (v & 0xFF) as f32 / 255.0,
            a: 1.0,
        }
    }
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self {
            r: r as f32 / 255.0,
            g: g as f32 / 255.0,
            b: b as f32 / 255.0,
            a: a as f32 / 255.0,
        }
    }
}

const RECT_VS: &str = "
attribute vec2 aPos;
attribute vec2 aLocal;
uniform vec2 uScreen;
varying vec2 vLocal;
void main() {
    vLocal = aLocal;
    vec2 ndc = vec2(aPos.x / uScreen.x * 2.0 - 1.0, 1.0 - aPos.y / uScreen.y * 2.0);
    gl_Position = vec4(ndc, 0.0, 1.0);
}";

const RECT_FS: &str = "
#ifdef GL_FRAGMENT_PRECISION_HIGH
precision highp float;
#else
precision mediump float;
#endif
varying vec2 vLocal;
uniform vec2 uSize;
uniform float uRadius;
uniform float uBorder;
uniform vec4 uColor;
uniform vec4 uBorderColor;
void main() {
    vec2 hsz = uSize * 0.5;
    vec2 p = vLocal - hsz;
    float r = min(uRadius, min(hsz.x, hsz.y));
    vec2 q = abs(p) - hsz + vec2(r, r);
    float d = length(max(q, vec2(0.0, 0.0))) + min(max(q.x, q.y), 0.0) - r;
    float fillA = 1.0 - smoothstep(-0.7, 0.7, d);
    if (uBorder > 0.0) {
        float innerA = 1.0 - smoothstep(-0.7, 0.7, d + uBorder);
        float borderA = max(fillA - innerA, 0.0);
        vec4 col = mix(uColor, uBorderColor, clamp(borderA / max(fillA, 0.001), 0.0, 1.0));
        gl_FragColor = vec4(col.rgb, col.a * fillA);
    } else {
        gl_FragColor = vec4(uColor.rgb, uColor.a * fillA);
    }
}";

const TEX_VS: &str = "
attribute vec2 aPos;
attribute vec2 aUv;
uniform vec2 uScreen;
varying vec2 vUv;
void main() {
    vUv = aUv;
    vec2 ndc = vec2(aPos.x / uScreen.x * 2.0 - 1.0, 1.0 - aPos.y / uScreen.y * 2.0);
    gl_Position = vec4(ndc, 0.0, 1.0);
}";

const TEX_FS: &str = "
precision mediump float;
varying vec2 vUv;
uniform sampler2D uTex;
uniform vec4 uColor;
void main() {
    float a = texture2D(uTex, vUv).a;
    gl_FragColor = vec4(uColor.rgb, uColor.a * a);
}";

const RGBA_FS: &str = "
precision mediump float;
varying vec2 vUv;
uniform sampler2D uTex;
uniform vec4 uColor;
void main() {
    vec4 t = texture2D(uTex, vUv);
    gl_FragColor = vec4(t.rgb * uColor.rgb, t.a * uColor.a);
}";

const ATLAS_SIZE: i32 = 1024;

#[derive(Clone, Copy)]
struct GlyphEntry {
    u0: f32,
    v0: f32,
    u1: f32,
    v1: f32,
    w: f32,
    h: f32,
    xmin: f32,
    ymin: f32,
    adv: f32,
}

#[derive(Hash, Eq, PartialEq, Clone, Copy)]
struct GlyphKey {
    ch: char,
    px: u16,
    bold: bool,
}

#[derive(Clone, Copy)]
struct IconEntry {
    u0: f32,
    v0: f32,
    u1: f32,
    v1: f32,
}

pub struct Renderer {
    rect_prog: GLuint,
    r_pos: GLint,
    r_local: GLint,
    r_screen: GLint,
    r_size: GLint,
    r_radius: GLint,
    r_border: GLint,
    r_color: GLint,
    r_bcolor: GLint,

    tex_prog: GLuint,
    t_pos: GLint,
    t_uv: GLint,
    t_screen: GLint,
    t_tex: GLint,
    t_color: GLint,

    rgba_prog: GLuint,
    g_pos: GLint,
    g_uv: GLint,
    g_screen: GLint,
    g_tex: GLint,
    g_color: GLint,

    atlas_tex: GLuint,
    atlas_x: i32,
    atlas_y: i32,
    atlas_row_h: i32,
    glyphs: HashMap<GlyphKey, GlyphEntry>,
    icons: HashMap<i32, IconEntry>,

    app_atlas_tex: GLuint,
    app_atlas_x: i32,
    app_atlas_y: i32,
    app_atlas_row_h: i32,
    app_icons: HashMap<String, IconEntry>,

    pub w: f32,
    pub h: f32,
    pub scale: f32,
}

fn compile_shader(ty: GLenum, src: &str) -> GLuint {
    unsafe {
        let s = glCreateShader(ty);
        let c = CString::new(src).unwrap();
        let ptr = c.as_ptr();
        glShaderSource(s, 1, &ptr, std::ptr::null());
        glCompileShader(s);
        let mut ok: GLint = 0;
        glGetShaderiv(s, GL_COMPILE_STATUS, &mut ok);
        if ok == 0 {
            glDeleteShader(s);
            return 0;
        }
        s
    }
}

fn link_program(vs_src: &str, fs_src: &str) -> GLuint {
    unsafe {
        let vs = compile_shader(GL_VERTEX_SHADER, vs_src);
        let fs = compile_shader(GL_FRAGMENT_SHADER, fs_src);
        let p = glCreateProgram();
        glAttachShader(p, vs);
        glAttachShader(p, fs);
        glLinkProgram(p);
        glDeleteShader(vs);
        glDeleteShader(fs);
        let mut ok: GLint = 0;
        glGetProgramiv(p, GL_LINK_STATUS, &mut ok);
        if ok == 0 {
            glDeleteProgram(p);
            return 0;
        }
        p
    }
}

fn loc(prog: GLuint, name: &str) -> GLint {
    let c = CString::new(name).unwrap();
    unsafe { glGetUniformLocation(prog, c.as_ptr()) }
}

fn aloc(prog: GLuint, name: &str) -> GLint {
    let c = CString::new(name).unwrap();
    unsafe { glGetAttribLocation(prog, c.as_ptr()) }
}

impl Renderer {
    pub fn new() -> Self {
        let rect_prog = link_program(RECT_VS, RECT_FS);
        let tex_prog = link_program(TEX_VS, TEX_FS);
        let rgba_prog = link_program(TEX_VS, RGBA_FS);

        let mut atlas_tex: GLuint = 0;
        unsafe {
            glGenTextures(1, &mut atlas_tex);
            glBindTexture(GL_TEXTURE_2D, atlas_tex);
            glPixelStorei(GL_UNPACK_ALIGNMENT, 1);
            glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_LINEAR);
            glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_LINEAR);
            glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE);
            glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE);
            let empty = vec![0u8; (ATLAS_SIZE * ATLAS_SIZE) as usize];
            glTexImage2D(
                GL_TEXTURE_2D,
                0,
                GL_ALPHA as GLint,
                ATLAS_SIZE,
                ATLAS_SIZE,
                0,
                GL_ALPHA,
                GL_UNSIGNED_BYTE,
                empty.as_ptr() as *const c_void,
            );
        }

        Self {
            rect_prog,
            r_pos: aloc(rect_prog, "aPos"),
            r_local: aloc(rect_prog, "aLocal"),
            r_screen: loc(rect_prog, "uScreen"),
            r_size: loc(rect_prog, "uSize"),
            r_radius: loc(rect_prog, "uRadius"),
            r_border: loc(rect_prog, "uBorder"),
            r_color: loc(rect_prog, "uColor"),
            r_bcolor: loc(rect_prog, "uBorderColor"),
            tex_prog,
            t_pos: aloc(tex_prog, "aPos"),
            t_uv: aloc(tex_prog, "aUv"),
            t_screen: loc(tex_prog, "uScreen"),
            t_tex: loc(tex_prog, "uTex"),
            t_color: loc(tex_prog, "uColor"),
            rgba_prog,
            g_pos: aloc(rgba_prog, "aPos"),
            g_uv: aloc(rgba_prog, "aUv"),
            g_screen: loc(rgba_prog, "uScreen"),
            g_tex: loc(rgba_prog, "uTex"),
            g_color: loc(rgba_prog, "uColor"),
            atlas_tex,
            atlas_x: 1,
            atlas_y: 1,
            atlas_row_h: 0,
            glyphs: HashMap::new(),
            icons: HashMap::new(),
            app_atlas_tex: 0,
            app_atlas_x: 1,
            app_atlas_y: 1,
            app_atlas_row_h: 0,
            app_icons: HashMap::new(),
            w: 1080.0,
            h: 2400.0,
            scale: 2.75,
        }
    }

    pub fn destroy(&mut self) {
        unsafe {
            if self.app_atlas_tex != 0 {
                glDeleteTextures(1, &self.app_atlas_tex);
                self.app_atlas_tex = 0;
            }
            if self.atlas_tex != 0 {
                glDeleteTextures(1, &self.atlas_tex);
                self.atlas_tex = 0;
            }
            if self.rect_prog != 0 {
                glDeleteProgram(self.rect_prog);
                self.rect_prog = 0;
            }
            if self.tex_prog != 0 {
                glDeleteProgram(self.tex_prog);
                self.tex_prog = 0;
            }
            if self.rgba_prog != 0 {
                glDeleteProgram(self.rgba_prog);
                self.rgba_prog = 0;
            }
        }
    }

    pub fn upload_rgba_texture(&self, w: u32, h: u32, rgba: &[u8]) -> u32 {
        let mut tex: GLuint = 0;
        unsafe {
            glGenTextures(1, &mut tex);
            glBindTexture(GL_TEXTURE_2D, tex);
            glPixelStorei(GL_UNPACK_ALIGNMENT, 1);
            glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_LINEAR);
            glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_LINEAR);
            glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE);
            glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE);
            glTexImage2D(
                GL_TEXTURE_2D,
                0,
                GL_RGBA as GLint,
                w as GLsizei,
                h as GLsizei,
                0,
                GL_RGBA,
                GL_UNSIGNED_BYTE,
                rgba.as_ptr() as *const c_void,
            );
        }
        tex
    }

    pub fn delete_texture(&self, tex: u32) {
        if tex != 0 {
            unsafe { glDeleteTextures(1, &tex); }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_rgba_tex(&self, tex: u32, x: f32, y: f32, w: f32, h: f32, rot: f32, flip_x: bool, tint: Color) {
        if tex == 0 || w <= 0.0 || h <= 0.0 {
            return;
        }
        let s = self.scale;
        let cx = (x + w * 0.5) * s;
        let cy = (y + h * 0.5) * s;
        let hw = w * 0.5 * s;
        let hh = h * 0.5 * s;
        let (sin, cos) = rot.sin_cos();
        let tr = |lx: f32, ly: f32| -> (f32, f32) {
            (cx + lx * cos - ly * sin, cy + lx * sin + ly * cos)
        };
        let (p0x, p0y) = tr(-hw, -hh);
        let (p1x, p1y) = tr(hw, -hh);
        let (p2x, p2y) = tr(-hw, hh);
        let (p3x, p3y) = tr(hw, hh);
        let (u0, u1) = if flip_x { (1.0f32, 0.0f32) } else { (0.0f32, 1.0f32) };
        let verts: [f32; 16] = [
            p0x, p0y, u0, 0.0,
            p1x, p1y, u1, 0.0,
            p2x, p2y, u0, 1.0,
            p3x, p3y, u1, 1.0,
        ];
        unsafe {
            glUseProgram(self.rgba_prog);
            glActiveTexture(GL_TEXTURE0);
            glBindTexture(GL_TEXTURE_2D, tex);
            glUniform1i(self.g_tex, 0);
            glUniform2f(self.g_screen, self.w, self.h);
            glUniform4f(self.g_color, tint.r, tint.g, tint.b, tint.a);
            glEnableVertexAttribArray(self.g_pos as GLuint);
            glEnableVertexAttribArray(self.g_uv as GLuint);
            glVertexAttribPointer(self.g_pos as GLuint, 2, GL_FLOAT, 0, 16, verts.as_ptr() as *const c_void);
            glVertexAttribPointer(self.g_uv as GLuint, 2, GL_FLOAT, 0, 16, verts.as_ptr().add(2) as *const c_void);
            glDrawArrays(GL_TRIANGLE_STRIP, 0, 4);
        }
    }

    pub fn resize(&mut self, w: f32, h: f32, density: f32) {
        self.w = w.max(1.0);
        self.h = h.max(1.0);
        self.scale = density.clamp(1.0, 4.5);
        unsafe {
            glViewport(0, 0, self.w as GLsizei, self.h as GLsizei);
        }
    }

    pub fn dp_w(&self) -> f32 {
        self.w / self.scale
    }
    pub fn dp_h(&self) -> f32 {
        self.h / self.scale
    }

    pub fn clear(&self, c: Color) {
        unsafe {
            glClearColor(c.r, c.g, c.b, c.a);
            glClear(GL_COLOR_BUFFER_BIT);
            glEnable(GL_BLEND);
            glBlendFunc(GL_SRC_ALPHA, GL_ONE_MINUS_SRC_ALPHA);
        }
    }

    pub fn push_clip(&self, x: f32, y: f32, w: f32, h: f32) {
        let s = self.scale;
        let sx = (x * s).max(0.0) as GLint;
        let sy = (self.h - (y + h) * s).max(0.0) as GLint;
        let sw = (w * s).max(0.0) as GLsizei;
        let sh = (h * s).max(0.0) as GLsizei;
        unsafe {
            glEnable(GL_SCISSOR_TEST);
            glScissor(sx, sy, sw, sh);
        }
    }

    pub fn pop_clip(&self) {
        unsafe {
            glDisable(GL_SCISSOR_TEST);
        }
    }

    pub fn rect(&self, x: f32, y: f32, w: f32, h: f32, radius: f32, color: Color) {
        self.rect_bordered(x, y, w, h, radius, color, 0.0, color);
    }

    pub fn rect_bordered(&self, x: f32, y: f32, w: f32, h: f32, radius: f32, color: Color, border: f32, bcolor: Color) {
        let s = self.scale;
        let px = x * s;
        let py = y * s;
        let pw = w * s;
        let ph = h * s;
        let verts: [f32; 16] = [
            px, py, 0.0, 0.0,
            px + pw, py, pw, 0.0,
            px, py + ph, 0.0, ph,
            px + pw, py + ph, pw, ph,
        ];
        unsafe {
            glUseProgram(self.rect_prog);
            glUniform2f(self.r_screen, self.w, self.h);
            glUniform2f(self.r_size, pw, ph);
            glUniform1f(self.r_radius, radius * s);
            glUniform1f(self.r_border, border * s);
            glUniform4f(self.r_color, color.r, color.g, color.b, color.a);
            glUniform4f(self.r_bcolor, bcolor.r, bcolor.g, bcolor.b, bcolor.a);
            glEnableVertexAttribArray(self.r_pos as GLuint);
            glEnableVertexAttribArray(self.r_local as GLuint);
            glVertexAttribPointer(self.r_pos as GLuint, 2, GL_FLOAT, 0, 16, verts.as_ptr() as *const c_void);
            glVertexAttribPointer(self.r_local as GLuint, 2, GL_FLOAT, 0, 16, verts.as_ptr().add(2) as *const c_void);
            glDrawArrays(GL_TRIANGLE_STRIP, 0, 4);
        }
    }

    pub fn circle(&self, cx: f32, cy: f32, r: f32, color: Color) {
        self.rect(cx - r, cy - r, r * 2.0, r * 2.0, r, color);
    }

    pub fn line(&self, x0: f32, y0: f32, x1: f32, y1: f32, thickness: f32, color: Color) {
        let s = self.scale;
        let dx = (x1 - x0) * s;
        let dy = (y1 - y0) * s;
        let len = (dx * dx + dy * dy).sqrt();
        if len < 0.1 {
            return;
        }
        let nx = -dy / len * (thickness * s * 0.5);
        let ny = dx / len * (thickness * s * 0.5);
        let ax = x0 * s;
        let ay = y0 * s;
        let bx = x1 * s;
        let by = y1 * s;
        let verts: [f32; 8] = [
            ax + nx, ay + ny,
            ax - nx, ay - ny,
            bx + nx, by + ny,
            bx - nx, by - ny,
        ];
        unsafe {
            glUseProgram(self.rect_prog);
            glUniform2f(self.r_screen, self.w, self.h);
            glUniform2f(self.r_size, 1000.0, 1000.0);
            glUniform1f(self.r_radius, 0.0);
            glUniform1f(self.r_border, 0.0);
            glUniform4f(self.r_color, color.r, color.g, color.b, color.a);
            glUniform4f(self.r_bcolor, color.r, color.g, color.b, color.a);
            let dummy: [f32; 8] = [500.0; 8];
            glEnableVertexAttribArray(self.r_pos as GLuint);
            glEnableVertexAttribArray(self.r_local as GLuint);
            glVertexAttribPointer(self.r_pos as GLuint, 2, GL_FLOAT, 0, 8, verts.as_ptr() as *const c_void);
            glVertexAttribPointer(self.r_local as GLuint, 2, GL_FLOAT, 0, 8, dummy.as_ptr() as *const c_void);
            glDrawArrays(GL_TRIANGLE_STRIP, 0, 4);
        }
    }

    pub fn triangle(&self, x0: f32, y0: f32, x1: f32, y1: f32, x2: f32, y2: f32, color: Color) {
        let s = self.scale;
        let verts: [f32; 6] = [x0 * s, y0 * s, x1 * s, y1 * s, x2 * s, y2 * s];
        let dummy: [f32; 6] = [500.0; 6];
        unsafe {
            glUseProgram(self.rect_prog);
            glUniform2f(self.r_screen, self.w, self.h);
            glUniform2f(self.r_size, 1000.0, 1000.0);
            glUniform1f(self.r_radius, 0.0);
            glUniform1f(self.r_border, 0.0);
            glUniform4f(self.r_color, color.r, color.g, color.b, color.a);
            glUniform4f(self.r_bcolor, color.r, color.g, color.b, color.a);
            glEnableVertexAttribArray(self.r_pos as GLuint);
            glEnableVertexAttribArray(self.r_local as GLuint);
            glVertexAttribPointer(self.r_pos as GLuint, 2, GL_FLOAT, 0, 8, verts.as_ptr() as *const c_void);
            glVertexAttribPointer(self.r_local as GLuint, 2, GL_FLOAT, 0, 8, dummy.as_ptr() as *const c_void);
            glDrawArrays(GL_TRIANGLES, 0, 3);
        }
    }

    pub fn upload_icon(&mut self, id: i32, w: i32, h: i32, alpha: &[u8]) {
        if w <= 0 || h <= 0 || alpha.len() < (w * h) as usize {
            return;
        }
        if self.atlas_x + w + 2 >= ATLAS_SIZE {
            self.atlas_x = 1;
            self.atlas_y += self.atlas_row_h + 2;
            self.atlas_row_h = 0;
        }
        let ax = self.atlas_x;
        let ay = self.atlas_y;
        unsafe {
            glBindTexture(GL_TEXTURE_2D, self.atlas_tex);
            glPixelStorei(GL_UNPACK_ALIGNMENT, 1);
            glTexSubImage2D(
                GL_TEXTURE_2D,
                0,
                ax,
                ay,
                w,
                h,
                GL_ALPHA,
                GL_UNSIGNED_BYTE,
                alpha.as_ptr() as *const c_void,
            );
        }
        self.atlas_x += w + 2;
        if h > self.atlas_row_h {
            self.atlas_row_h = h;
        }
        self.icons.insert(
            id,
            IconEntry {
                u0: ax as f32 / ATLAS_SIZE as f32,
                v0: ay as f32 / ATLAS_SIZE as f32,
                u1: (ax + w) as f32 / ATLAS_SIZE as f32,
                v1: (ay + h) as f32 / ATLAS_SIZE as f32,
            },
        );
    }

    pub fn draw_icon(&self, id: i32, cx: f32, cy: f32, size_dp: f32, color: Color) -> bool {
        let Some(&ic) = self.icons.get(&id) else {
            return false;
        };
        let half = size_dp * 0.5 * self.scale;
        let x0 = cx * self.scale - half;
        let y0 = cy * self.scale - half;
        let x1 = cx * self.scale + half;
        let y1 = cy * self.scale + half;
        let verts: [f32; 24] = [
            x0, y0, ic.u0, ic.v0,
            x1, y0, ic.u1, ic.v0,
            x0, y1, ic.u0, ic.v1,
            x1, y0, ic.u1, ic.v0,
            x1, y1, ic.u1, ic.v1,
            x0, y1, ic.u0, ic.v1,
        ];
        unsafe {
            glUseProgram(self.tex_prog);
            glActiveTexture(GL_TEXTURE0);
            glBindTexture(GL_TEXTURE_2D, self.atlas_tex);
            glUniform1i(self.t_tex, 0);
            glUniform2f(self.t_screen, self.w, self.h);
            glUniform4f(self.t_color, color.r, color.g, color.b, color.a);
            glEnableVertexAttribArray(self.t_pos as GLuint);
            glEnableVertexAttribArray(self.t_uv as GLuint);
            glVertexAttribPointer(self.t_pos as GLuint, 2, GL_FLOAT, 0, 16, verts.as_ptr() as *const c_void);
            glVertexAttribPointer(self.t_uv as GLuint, 2, GL_FLOAT, 0, 16, verts.as_ptr().add(2) as *const c_void);
            glDrawArrays(GL_TRIANGLES, 0, 6);
        }
        true
    }

    pub fn upload_app_icon(&mut self, pkg: &str, w: i32, h: i32, rgba: &[u8]) {
        if w <= 0 || h <= 0 || rgba.len() < (w * h * 4) as usize || self.app_icons.contains_key(pkg) {
            return;
        }
        if self.app_atlas_tex == 0 {
            let mut tex: GLuint = 0;
            unsafe {
                glGenTextures(1, &mut tex);
                glBindTexture(GL_TEXTURE_2D, tex);
                glPixelStorei(GL_UNPACK_ALIGNMENT, 1);
                glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_LINEAR);
                glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_LINEAR);
                glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE);
                glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE);
                let empty = vec![0u8; (ATLAS_SIZE * ATLAS_SIZE * 4) as usize];
                glTexImage2D(
                    GL_TEXTURE_2D,
                    0,
                    GL_RGBA as GLint,
                    ATLAS_SIZE,
                    ATLAS_SIZE,
                    0,
                    GL_RGBA,
                    GL_UNSIGNED_BYTE,
                    empty.as_ptr() as *const c_void,
                );
            }
            self.app_atlas_tex = tex;
            self.app_atlas_x = 1;
            self.app_atlas_y = 1;
            self.app_atlas_row_h = 0;
        }
        if self.app_atlas_x + w + 2 >= ATLAS_SIZE {
            self.app_atlas_x = 1;
            self.app_atlas_y += self.app_atlas_row_h + 2;
            self.app_atlas_row_h = 0;
        }
        if self.app_atlas_y + h + 2 >= ATLAS_SIZE {
            return;
        }
        let ax = self.app_atlas_x;
        let ay = self.app_atlas_y;
        unsafe {
            glBindTexture(GL_TEXTURE_2D, self.app_atlas_tex);
            glPixelStorei(GL_UNPACK_ALIGNMENT, 1);
            glTexSubImage2D(
                GL_TEXTURE_2D,
                0,
                ax,
                ay,
                w,
                h,
                GL_RGBA,
                GL_UNSIGNED_BYTE,
                rgba.as_ptr() as *const c_void,
            );
        }
        self.app_atlas_x += w + 2;
        if h > self.app_atlas_row_h {
            self.app_atlas_row_h = h;
        }
        self.app_icons.insert(
            pkg.to_string(),
            IconEntry {
                u0: ax as f32 / ATLAS_SIZE as f32,
                v0: ay as f32 / ATLAS_SIZE as f32,
                u1: (ax + w) as f32 / ATLAS_SIZE as f32,
                v1: (ay + h) as f32 / ATLAS_SIZE as f32,
            },
        );
    }

    pub fn draw_app_icon(&self, pkg: &str, x_dp: f32, y_dp: f32, size_dp: f32) -> bool {
        if self.app_atlas_tex == 0 {
            return false;
        }
        let Some(&ic) = self.app_icons.get(pkg) else {
            return false;
        };
        let x0 = x_dp * self.scale;
        let y0 = y_dp * self.scale;
        let x1 = (x_dp + size_dp) * self.scale;
        let y1 = (y_dp + size_dp) * self.scale;
        let verts: [f32; 24] = [
            x0, y0, ic.u0, ic.v0,
            x1, y0, ic.u1, ic.v0,
            x0, y1, ic.u0, ic.v1,
            x1, y0, ic.u1, ic.v0,
            x1, y1, ic.u1, ic.v1,
            x0, y1, ic.u0, ic.v1,
        ];
        unsafe {
            glUseProgram(self.rgba_prog);
            glActiveTexture(GL_TEXTURE0);
            glBindTexture(GL_TEXTURE_2D, self.app_atlas_tex);
            glUniform1i(self.g_tex, 0);
            glUniform2f(self.g_screen, self.w, self.h);
            glUniform4f(self.g_color, 1.0, 1.0, 1.0, 1.0);
            glEnableVertexAttribArray(self.g_pos as GLuint);
            glEnableVertexAttribArray(self.g_uv as GLuint);
            glVertexAttribPointer(self.g_pos as GLuint, 2, GL_FLOAT, 0, 16, verts.as_ptr() as *const c_void);
            glVertexAttribPointer(self.g_uv as GLuint, 2, GL_FLOAT, 0, 16, verts.as_ptr().add(2) as *const c_void);
            glDrawArrays(GL_TRIANGLES, 0, 6);
        }
        true
    }

    fn ensure_glyph(&mut self, ch: char, px: u16, bold: bool) -> Option<GlyphEntry> {
        let key = GlyphKey { ch, px, bold };
        if let Some(&g) = self.glyphs.get(&key) {
            return Some(g);
        }
        let (gw, gh, xmin, ymin, adv, bitmap) = crate::rasterize_system_glyph(ch, px, bold)?;
        if self.atlas_x + gw + 2 >= ATLAS_SIZE {
            self.atlas_x = 1;
            self.atlas_y += self.atlas_row_h + 2;
            self.atlas_row_h = 0;
        }
        if self.atlas_y + gh + 2 >= ATLAS_SIZE {
            // Reset glyph region while preserving uploaded icons in top 96px strip.
            self.glyphs.clear();
            self.atlas_x = 1;
            self.atlas_y = 96;
            self.atlas_row_h = 0;
        }
        let ax = self.atlas_x;
        let ay = self.atlas_y;
        if gw > 0 && gh > 0 {
            unsafe {
                glBindTexture(GL_TEXTURE_2D, self.atlas_tex);
                glPixelStorei(GL_UNPACK_ALIGNMENT, 1);
                glTexSubImage2D(
                    GL_TEXTURE_2D,
                    0,
                    ax,
                    ay,
                    gw,
                    gh,
                    GL_ALPHA,
                    GL_UNSIGNED_BYTE,
                    bitmap.as_ptr() as *const c_void,
                );
            }
        }
        self.atlas_x += gw + 2;
        if gh > self.atlas_row_h {
            self.atlas_row_h = gh;
        }
        let entry = GlyphEntry {
            u0: ax as f32 / ATLAS_SIZE as f32,
            v0: ay as f32 / ATLAS_SIZE as f32,
            u1: (ax + gw) as f32 / ATLAS_SIZE as f32,
            v1: (ay + gh) as f32 / ATLAS_SIZE as f32,
            w: gw as f32,
            h: gh as f32,
            xmin,
            ymin,
            adv,
        };
        self.glyphs.insert(key, entry);
        Some(entry)
    }

    pub fn measure_text(&mut self, text: &str, sp: f32, bold: bool) -> f32 {
        let px = (sp * self.scale).round().clamp(8.0, 96.0) as u16;
        let mut x = 0.0f32;
        for ch in text.chars() {
            if let Some(g) = self.ensure_glyph(ch, px, bold) {
                x += g.adv;
            }
        }
        x / self.scale
    }

    pub fn text(&mut self, text: &str, x: f32, baseline_y: f32, sp: f32, bold: bool, color: Color) {
        let px = (sp * self.scale).round().clamp(8.0, 96.0) as u16;
        let mut cx = x * self.scale;
        let by = baseline_y * self.scale;
        let mut verts: Vec<f32> = Vec::with_capacity(text.len() * 24);
        for ch in text.chars() {
            if let Some(g) = self.ensure_glyph(ch, px, bold) {
                if g.w > 0.0 && g.h > 0.0 {
                    let gx0 = cx + g.xmin;
                    let gy1 = by - g.ymin;
                    let gy0 = gy1 - g.h;
                    let gx1 = gx0 + g.w;
                    verts.extend_from_slice(&[
                        gx0, gy0, g.u0, g.v0,
                        gx1, gy0, g.u1, g.v0,
                        gx0, gy1, g.u0, g.v1,
                        gx1, gy0, g.u1, g.v0,
                        gx1, gy1, g.u1, g.v1,
                        gx0, gy1, g.u0, g.v1,
                    ]);
                }
                cx += g.adv;
            }
        }
        if verts.is_empty() {
            return;
        }
        unsafe {
            glUseProgram(self.tex_prog);
            glActiveTexture(GL_TEXTURE0);
            glBindTexture(GL_TEXTURE_2D, self.atlas_tex);
            glUniform1i(self.t_tex, 0);
            glUniform2f(self.t_screen, self.w, self.h);
            glUniform4f(self.t_color, color.r, color.g, color.b, color.a);
            glEnableVertexAttribArray(self.t_pos as GLuint);
            glEnableVertexAttribArray(self.t_uv as GLuint);
            glVertexAttribPointer(self.t_pos as GLuint, 2, GL_FLOAT, 0, 16, verts.as_ptr() as *const c_void);
            glVertexAttribPointer(self.t_uv as GLuint, 2, GL_FLOAT, 0, 16, verts.as_ptr().add(2) as *const c_void);
            glDrawArrays(GL_TRIANGLES, 0, (verts.len() / 4) as GLsizei);
        }
    }

    pub fn text_ellip(&mut self, text: &str, x: f32, y: f32, max_w: f32, sp: f32, bold: bool, color: Color) {
        if self.measure_text(text, sp, bold) <= max_w {
            self.text(text, x, y, sp, bold, color);
            return;
        }
        let mut s = String::new();
        for ch in text.chars() {
            s.push(ch);
            if self.measure_text(&format!("{s}…"), sp, bold) > max_w {
                s.pop();
                break;
            }
        }
        s.push('…');
        self.text(&s, x, y, sp, bold, color);
    }

    pub fn text_centered(&mut self, text: &str, cx: f32, baseline_y: f32, sp: f32, bold: bool, color: Color) {
        let w = self.measure_text(text, sp, bold);
        self.text(text, cx - w * 0.5, baseline_y, sp, bold, color);
    }

    // Crisp procedural icons matching Kotlin bottom nav
    pub fn icon_home(&self, cx: f32, cy: f32, c: Color) {
        self.triangle(cx, cy - 8.5, cx - 9.0, cy - 0.5, cx + 9.0, cy - 0.5, c);
        self.rect(cx - 6.2, cy - 1.0, 12.4, 9.0, 1.0, c);
    }

    pub fn icon_modules(&self, cx: f32, cy: f32, c: Color, bg: Color) {
        self.circle(cx, cy, 7.6, c);
        self.circle(cx, cy, 5.2, bg);
        self.rect(cx + 2.0, cy - 8.5, 6.5, 5.0, 0.0, bg);
        self.triangle(cx + 7.5, cy - 2.0, cx + 4.0, cy - 6.5, cx + 9.5, cy - 6.0, c);
    }

    pub fn icon_tools(&self, cx: f32, cy: f32, c: Color) {
        for (i, kx) in [-3.5f32, 4.0, -1.5].iter().enumerate() {
            let y = cy - 5.5 + i as f32 * 5.5;
            self.rect(cx - 8.0, y - 1.0, 16.0, 2.0, 1.0, c);
            self.rect(cx + *kx - 1.5, y - 3.0, 3.0, 6.0, 1.2, c);
        }
    }

    pub fn icon_more(&self, cx: f32, cy: f32, c: Color) {
        self.rect(cx - 7.5, cy - 7.5, 6.2, 6.2, 1.4, c);
        self.rect(cx + 1.3, cy - 7.5, 6.2, 6.2, 1.4, c);
        self.rect(cx - 7.5, cy + 1.3, 6.2, 6.2, 1.4, c);
        self.rect(cx + 1.3, cy + 1.3, 6.2, 6.2, 1.4, c);
    }

    pub fn icon_chevron_right(&self, cx: f32, cy: f32, c: Color) {
        self.line(cx - 2.5, cy - 5.0, cx + 2.5, cy, 1.8, c);
        self.line(cx + 2.5, cy, cx - 2.5, cy + 5.0, 1.8, c);
    }

    pub fn icon_chevron_down(&self, cx: f32, cy: f32, c: Color) {
        self.line(cx - 5.0, cy - 2.2, cx, cy + 2.8, 1.8, c);
        self.line(cx, cy + 2.8, cx + 5.0, cy - 2.2, 1.8, c);
    }

    pub fn icon_chevron_up(&self, cx: f32, cy: f32, c: Color) {
        self.line(cx - 5.0, cy + 2.2, cx, cy - 2.8, 1.8, c);
        self.line(cx, cy - 2.8, cx + 5.0, cy + 2.2, 1.8, c);
    }
}
