//! Draws what egui wants to have on the screen, with OpenGL ES.
//!
//! Every phone has that, while one in eleven had no Vulkan in November 2025, and
//! old iPads know little of Metal. The library is a part of the system, and
//! nothing has to be looked up in it by name. How a picture gets from there to
//! the window is in `egl.rs` for Android, and in `eagl.rs` for iOS.
//!
//! Nothing is here twice: a picture is only on the graphics card, and each list
//! of a frame goes there in one piece. Those cards take much longer when a list
//! changes several times in a frame, or when they have to open their memory.

use super::frame::Frame;
use anyhow::{Context as _, Result, bail};
use egui::epaint::{ImageDelta, Vertex};
use egui::{ImageData, TextureId};
use screen::Screen;
use std::collections::HashMap;
use std::ffi::{CStr, c_int, c_uint, c_void};
use std::mem::offset_of;
use system::*;
use winit::window::Window;

#[cfg(target_os = "ios")]
#[path = "eagl.rs"]
mod screen;
#[cfg(target_os = "android")]
#[path = "egl.rs"]
mod screen;

const SHADERS: &str = include_str!("draw.glsl");
/// The same in both versions of the language. Phones that only know the old one
/// are rare, but there are some, and the emulator can be like that.
const OLD: [&str; 2] = [
    "#version 100\n#define CORNER\n#define IN attribute\n#define OUT varying\n",
    "#version 100\n#define IN varying\n#define SAMPLE texture2D\n#define PIXEL gl_FragColor\n",
];
const NEW: [&str; 2] = [
    "#version 300 es\n#define CORNER\n#define IN in\n#define OUT out\n",
    "#version 300 es\n#define IN in\n#define SAMPLE texture\n#define PIXEL pixel\n\
     out mediump vec4 pixel;\n",
];

pub struct Painter {
    /// Everything on the card goes with it.
    screen: Screen,
    /// Where the shader has the size of the window.
    scale: c_int,
    largest: usize,
    pictures: HashMap<TextureId, c_uint>,
}

impl Painter {
    pub fn new(window: &Window) -> Result<Self> {
        let mut painter = Self {
            screen: Screen::new(window)?,
            scale: 0,
            largest: 0,
            pictures: HashMap::new(),
        };
        // SAFETY: the screen has made its context the current one.
        unsafe { painter.prepare()? };
        Ok(painter)
    }

    /// Whatever is the same in every frame.
    unsafe fn prepare(&mut self) -> Result<()> {
        // SAFETY: the card waits for this, and copies what it is given.
        unsafe {
            let version = CStr::from_ptr(glGetString(GL_VERSION));
            let is_old = version.to_bytes().starts_with(b"OpenGL ES 2");
            let heads = if is_old { OLD } else { NEW };
            let program = glCreateProgram();
            for (kind, head) in [GL_VERTEX_SHADER, GL_FRAGMENT_SHADER]
                .into_iter()
                .zip(heads)
            {
                let shader = glCreateShader(kind);
                let parts = [head, SHADERS];
                let lengths = parts.map(|part| part.len() as c_int);
                glShaderSource(shader, 2, parts.map(str::as_ptr).as_ptr(), lengths.as_ptr());
                glCompileShader(shader);
                glAttachShader(program, shader);
                // It goes when the program does.
                glDeleteShader(shader);
            }
            let stride = size_of::<Vertex>() as c_int;
            let mut buffers = [0; 2];
            glGenBuffers(2, buffers.as_mut_ptr());
            glBindBuffer(GL_ARRAY_BUFFER, buffers[0]);
            glBindBuffer(GL_ELEMENT_ARRAY_BUFFER, buffers[1]);
            let corner = [
                (c"place", 2, GL_FLOAT, offset_of!(Vertex, pos)),
                (c"uv", 2, GL_FLOAT, offset_of!(Vertex, uv)),
                (c"color", 4, GL_UNSIGNED_BYTE, offset_of!(Vertex, color)),
            ];
            for (at, (name, count, kind, offset)) in (0..).zip(corner) {
                glBindAttribLocation(program, at, name.as_ptr());
                glEnableVertexAttribArray(at);
                // Whole numbers become parts of one.
                let offset = offset as *const c_void;
                glVertexAttribPointer(at, count, kind, 1, stride, offset);
            }
            glLinkProgram(program);
            let mut linked = 0;
            glGetProgramiv(program, GL_LINK_STATUS, &mut linked);
            if linked == 0 {
                bail!("{version:?} does not know how to draw");
            }
            glUseProgram(program);
            self.scale = glGetUniformLocation(program, c"scale".as_ptr());
            glEnable(GL_BLEND);
            // The colors of egui are multiplied by their alpha already.
            glBlendFuncSeparate(
                GL_ONE,
                GL_ONE_MINUS_SRC_ALPHA,
                GL_ONE_MINUS_DST_ALPHA,
                GL_ONE,
            );
            let mut largest = 0;
            glGetIntegerv(GL_MAX_TEXTURE_SIZE, &mut largest);
            self.largest = largest as usize;
        }
        Ok(())
    }

    /// The longest side of a picture that this card can take.
    pub fn largest(&self) -> usize {
        self.largest
    }

    pub fn draw(&mut self, background: [f32; 4], frame: &Frame) -> Result<()> {
        #[cfg(target_os = "ios")]
        self.screen.fit(frame.size)?;
        let [red, green, blue, alpha] = background;
        let [width, height] = frame.size.map(|side| side as c_int);
        let [x, y] = frame.scale();
        let corners: &[u8] = bytemuck::cast_slice(&frame.mesh.vertices);
        let order: &[u8] = bytemuck::cast_slice(&frame.mesh.indices);
        // SAFETY: the card has its own lists when this returns, and they are as
        // long as the parts need.
        unsafe {
            for (kind, list) in [(GL_ARRAY_BUFFER, corners), (GL_ELEMENT_ARRAY_BUFFER, order)] {
                let size = list.len() as isize;
                glBufferData(kind, size, list.as_ptr().cast(), GL_STREAM_DRAW);
            }
            glViewport(0, 0, width, height);
            glUniform2f(self.scale, x, y);
            // This would only reach as far as the last clip.
            glDisable(GL_SCISSOR_TEST);
            glClearColor(red, green, blue, alpha);
            glClear(GL_COLOR_BUFFER_BIT);
            glEnable(GL_SCISSOR_TEST);
            let mut first = 0;
            for part in &frame.parts {
                if let Some(picture) = self.pictures.get(&part.picture) {
                    let [left, top, right, bottom] = part.clip.map(|side| side as c_int);
                    // The first row is the lowest one here.
                    glScissor(left, height - bottom, right - left, bottom - top);
                    glBindTexture(GL_TEXTURE_2D, *picture);
                    let (count, first) = (part.count as c_int, first as *const c_void);
                    glDrawElements(GL_TRIANGLES, count, GL_UNSIGNED_INT, first);
                }
                first += part.count * size_of::<u32>();
            }
        }
        Ok(())
    }

    /// Have what was drawn on the screen with its next picture. An error means
    /// that the card is gone, with all that it had.
    pub fn show(&mut self) -> Result<()> {
        self.screen.show()
    }

    pub fn let_go(&mut self, id: TextureId) {
        if let Some(picture) = self.pictures.remove(&id) {
            // SAFETY: the card keeps it until the frame is drawn.
            unsafe { glDeleteTextures(1, &picture) };
        }
    }

    /// A new picture, or a part of one that is here already.
    pub fn set_picture(&mut self, id: TextureId, change: &ImageDelta) -> Result<()> {
        let ImageData::Color(image) = &change.image;
        let [width, height] = image.resolution().map(|side| side as c_int);
        if width * height == 0 {
            return Ok(());
        }
        let pixels = image.pixels().as_ptr().cast();
        let shrinks = change.options.mipmap_mode.is_some();
        // SAFETY: there are as many pixels as the sides say. The card has its
        // own when this returns.
        unsafe {
            if let Some(at) = change.pos {
                let picture = self.pictures.get(&id).context("a part of no picture")?;
                glBindTexture(GL_TEXTURE_2D, *picture);
                let [x, y] = at.map(|at| at as c_int);
                glTexSubImage2D(
                    GL_TEXTURE_2D,
                    0,
                    x,
                    y,
                    width,
                    height,
                    GL_RGBA,
                    GL_UNSIGNED_BYTE,
                    pixels,
                );
            } else {
                let mut picture = 0;
                glGenTextures(1, &mut picture);
                if let Some(old) = self.pictures.insert(id, picture) {
                    glDeleteTextures(1, &old);
                }
                glBindTexture(GL_TEXTURE_2D, picture);
                let smaller = if shrinks {
                    GL_LINEAR_MIPMAP_LINEAR
                } else {
                    GL_LINEAR
                };
                for (what, how) in [
                    (GL_TEXTURE_MIN_FILTER, smaller),
                    (GL_TEXTURE_MAG_FILTER, GL_LINEAR),
                    (GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE),
                    (GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE),
                ] {
                    glTexParameteri(GL_TEXTURE_2D, what, how);
                }
                glTexImage2D(
                    GL_TEXTURE_2D,
                    0,
                    GL_RGBA as c_int,
                    width,
                    height,
                    0,
                    GL_RGBA,
                    GL_UNSIGNED_BYTE,
                    pixels,
                );
            }
            // Smaller copies of it, for places where it is much smaller.
            if shrinks {
                glGenerateMipmap(GL_TEXTURE_2D);
            }
        }
        Ok(())
    }
}

/// What is used here of the library, as its headers have it.
mod system {
    use std::ffi::{c_char, c_int, c_uchar, c_uint, c_void};

    pub const GL_ONE: c_uint = 1;
    pub const GL_TRIANGLES: c_uint = 0x0004;
    pub const GL_ONE_MINUS_SRC_ALPHA: c_uint = 0x0303;
    pub const GL_ONE_MINUS_DST_ALPHA: c_uint = 0x0305;
    pub const GL_BLEND: c_uint = 0x0be2;
    pub const GL_SCISSOR_TEST: c_uint = 0x0c11;
    pub const GL_MAX_TEXTURE_SIZE: c_uint = 0x0d33;
    pub const GL_TEXTURE_2D: c_uint = 0x0de1;
    pub const GL_UNSIGNED_BYTE: c_uint = 0x1401;
    pub const GL_UNSIGNED_INT: c_uint = 0x1405;
    pub const GL_FLOAT: c_uint = 0x1406;
    pub const GL_RGBA: c_uint = 0x1908;
    pub const GL_VERSION: c_uint = 0x1f02;
    pub const GL_LINEAR: c_int = 0x2601;
    pub const GL_LINEAR_MIPMAP_LINEAR: c_int = 0x2703;
    pub const GL_TEXTURE_MAG_FILTER: c_uint = 0x2800;
    pub const GL_TEXTURE_MIN_FILTER: c_uint = 0x2801;
    pub const GL_TEXTURE_WRAP_S: c_uint = 0x2802;
    pub const GL_TEXTURE_WRAP_T: c_uint = 0x2803;
    pub const GL_COLOR_BUFFER_BIT: c_uint = 0x4000;
    pub const GL_CLAMP_TO_EDGE: c_int = 0x812f;
    pub const GL_ARRAY_BUFFER: c_uint = 0x8892;
    pub const GL_ELEMENT_ARRAY_BUFFER: c_uint = 0x8893;
    pub const GL_STREAM_DRAW: c_uint = 0x88e0;
    pub const GL_FRAGMENT_SHADER: c_uint = 0x8b30;
    pub const GL_VERTEX_SHADER: c_uint = 0x8b31;
    pub const GL_LINK_STATUS: c_uint = 0x8b82;

    // Android's windows bring what these are about.
    #[cfg(target_os = "ios")]
    pub const GL_COLOR_ATTACHMENT0: c_uint = 0x8ce0;
    #[cfg(target_os = "ios")]
    pub const GL_FRAMEBUFFER_COMPLETE: c_uint = 0x8cd5;
    #[cfg(target_os = "ios")]
    pub const GL_FRAMEBUFFER: c_uint = 0x8d40;
    #[cfg(target_os = "ios")]
    pub const GL_RENDERBUFFER: c_uint = 0x8d41;

    #[cfg_attr(target_os = "android", link(name = "GLESv2"))]
    #[cfg_attr(target_os = "ios", link(name = "OpenGLES", kind = "framework"))]
    unsafe extern "C" {
        pub fn glGetString(what: c_uint) -> *const c_char;
        pub fn glGetIntegerv(what: c_uint, value: *mut c_int);
        pub fn glEnable(what: c_uint);
        pub fn glDisable(what: c_uint);
        pub fn glBlendFuncSeparate(from: c_uint, onto: c_uint, alpha: c_uint, below: c_uint);

        pub fn glCreateProgram() -> c_uint;
        pub fn glCreateShader(kind: c_uint) -> c_uint;
        pub fn glShaderSource(
            shader: c_uint,
            count: c_int,
            parts: *const *const u8,
            lengths: *const c_int,
        );
        pub fn glCompileShader(shader: c_uint);
        pub fn glAttachShader(program: c_uint, shader: c_uint);
        pub fn glDeleteShader(shader: c_uint);
        pub fn glBindAttribLocation(program: c_uint, at: c_uint, name: *const c_char);
        pub fn glLinkProgram(program: c_uint);
        pub fn glGetProgramiv(program: c_uint, what: c_uint, value: *mut c_int);
        pub fn glUseProgram(program: c_uint);
        pub fn glGetUniformLocation(program: c_uint, name: *const c_char) -> c_int;
        pub fn glUniform2f(at: c_int, x: f32, y: f32);

        pub fn glGenBuffers(count: c_int, buffers: *mut c_uint);
        pub fn glBindBuffer(kind: c_uint, buffer: c_uint);
        pub fn glBufferData(kind: c_uint, size: isize, data: *const c_void, usage: c_uint);
        pub fn glEnableVertexAttribArray(at: c_uint);
        pub fn glVertexAttribPointer(
            at: c_uint,
            count: c_int,
            kind: c_uint,
            is_part_of_one: c_uchar,
            stride: c_int,
            offset: *const c_void,
        );

        pub fn glGenTextures(count: c_int, textures: *mut c_uint);
        pub fn glDeleteTextures(count: c_int, textures: *const c_uint);
        pub fn glBindTexture(kind: c_uint, texture: c_uint);
        pub fn glTexParameteri(kind: c_uint, what: c_uint, how: c_int);
        pub fn glTexImage2D(
            kind: c_uint,
            level: c_int,
            format: c_int,
            width: c_int,
            height: c_int,
            border: c_int,
            has: c_uint,
            each: c_uint,
            pixels: *const c_void,
        );
        pub fn glTexSubImage2D(
            kind: c_uint,
            level: c_int,
            x: c_int,
            y: c_int,
            width: c_int,
            height: c_int,
            has: c_uint,
            each: c_uint,
            pixels: *const c_void,
        );
        pub fn glGenerateMipmap(kind: c_uint);

        pub fn glViewport(x: c_int, y: c_int, width: c_int, height: c_int);
        pub fn glScissor(x: c_int, y: c_int, width: c_int, height: c_int);
        pub fn glClearColor(red: f32, green: f32, blue: f32, alpha: f32);
        pub fn glClear(what: c_uint);
        pub fn glDrawElements(shape: c_uint, count: c_int, kind: c_uint, offset: *const c_void);

        #[cfg(target_os = "ios")]
        pub fn glGenFramebuffers(count: c_int, frames: *mut c_uint);
        #[cfg(target_os = "ios")]
        pub fn glBindFramebuffer(kind: c_uint, frame: c_uint);
        #[cfg(target_os = "ios")]
        pub fn glGenRenderbuffers(count: c_int, pictures: *mut c_uint);
        #[cfg(target_os = "ios")]
        pub fn glBindRenderbuffer(kind: c_uint, picture: c_uint);
        #[cfg(target_os = "ios")]
        pub fn glFramebufferRenderbuffer(kind: c_uint, place: c_uint, has: c_uint, picture: c_uint);
        #[cfg(target_os = "ios")]
        pub fn glCheckFramebufferStatus(kind: c_uint) -> c_uint;
        #[cfg(target_os = "ios")]
        pub fn glFinish();
    }
}
