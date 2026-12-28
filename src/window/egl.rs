//! The window of Android for `opengl.rs`. EGL connects both.

use anyhow::{Context as _, Result, bail};
use std::ffi::{c_int, c_uint, c_void};
use std::ptr::{null, null_mut};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

pub struct Screen {
    display: Handle,
    context: Handle,
    surface: Handle,
}

impl Screen {
    pub fn new(window: &Window) -> Result<Self> {
        let RawWindowHandle::AndroidNdk(window) = window.window_handle()?.as_raw() else {
            bail!("no window of Android");
        };
        let window = window.a_native_window.as_ptr();
        // SAFETY: Android keeps the window until this is dropped, see
        // `suspended`, and every list ends as it should.
        unsafe {
            let display = eglGetDisplay(null_mut());
            done(eglInitialize(display, null_mut(), null_mut())).context("find the card")?;
            let mut screen = Self {
                display,
                context: null_mut(),
                surface: null_mut(),
            };
            let format = plainest(display)?;
            let version = [EGL_CONTEXT_CLIENT_VERSION, 2, EGL_NONE];
            screen.context = eglCreateContext(display, format, null_mut(), version.as_ptr());
            screen.surface = eglCreateWindowSurface(display, format, window, null());
            let (surface, context) = (screen.surface, screen.context);
            done(eglMakeCurrent(display, surface, surface, context))
                .context("open the window for drawing")?;
            Ok(screen)
        }
    }

    /// An error means that the card is gone, with all that it had.
    pub fn show(&mut self) -> Result<()> {
        // SAFETY: the frame is complete.
        done(unsafe { eglSwapBuffers(self.display, self.surface) }).context("show a frame")
    }
}

impl Drop for Screen {
    /// Everything on the card goes with the context, and what the driver keeps
    /// for itself as well.
    fn drop(&mut self) {
        // SAFETY: nothing is drawn after this.
        unsafe {
            eglMakeCurrent(self.display, null_mut(), null_mut(), null_mut());
            eglDestroySurface(self.display, self.surface);
            eglDestroyContext(self.display, self.context);
            eglTerminate(self.display);
            eglReleaseThread();
        }
    }
}

/// The least that can hold a picture with eight bits for each color. Asked for
/// that, Android names those with more of them first.
unsafe fn plainest(display: Handle) -> Result<Handle> {
    let wanted = [
        EGL_SURFACE_TYPE,
        EGL_WINDOW_BIT,
        EGL_RENDERABLE_TYPE,
        EGL_OPENGL_ES2_BIT,
        EGL_RED_SIZE,
        8,
        EGL_GREEN_SIZE,
        8,
        EGL_BLUE_SIZE,
        8,
        EGL_NONE,
    ];
    // SAFETY: the list ends as it should, and has room for as many as it says.
    let formats = unsafe {
        let mut count = 0;
        done(eglChooseConfig(
            display,
            wanted.as_ptr(),
            null_mut(),
            0,
            &mut count,
        ))?;
        let mut formats = vec![null_mut(); count as usize];
        let room = formats.as_mut_ptr();
        done(eglChooseConfig(
            display,
            wanted.as_ptr(),
            room,
            count,
            &mut count,
        ))?;
        formats
    };
    let has = |format, what| {
        let mut has = 0;
        // SAFETY: the format is one of those.
        unsafe { eglGetConfigAttrib(display, format, what, &mut has) };
        has
    };
    let plain = formats.into_iter().min_by_key(|format| {
        let is_slow = has(*format, EGL_CONFIG_CAVEAT) != EGL_NONE;
        let colors = [EGL_RED_SIZE, EGL_GREEN_SIZE, EGL_BLUE_SIZE, EGL_ALPHA_SIZE];
        let more = [EGL_DEPTH_SIZE, EGL_STENCIL_SIZE, EGL_SAMPLES];
        let bits = colors.iter().chain(&more).map(|what| has(*format, *what));
        (is_slow, bits.sum::<c_int>())
    });
    plain.context("no picture has the colors")
}

/// What Android says after each step.
fn done(answer: c_uint) -> Result<()> {
    if answer == 0 {
        // SAFETY: this only reads a number.
        bail!("EGL says {:#x}", unsafe { eglGetError() });
    }
    Ok(())
}

// What is used here of the library, as its headers in the NDK have it.

type Handle = *mut c_void;

const EGL_ALPHA_SIZE: c_int = 0x3021;
const EGL_BLUE_SIZE: c_int = 0x3022;
const EGL_GREEN_SIZE: c_int = 0x3023;
const EGL_RED_SIZE: c_int = 0x3024;
const EGL_DEPTH_SIZE: c_int = 0x3025;
const EGL_STENCIL_SIZE: c_int = 0x3026;
const EGL_CONFIG_CAVEAT: c_int = 0x3027;
const EGL_SAMPLES: c_int = 0x3031;
const EGL_SURFACE_TYPE: c_int = 0x3033;
const EGL_NONE: c_int = 0x3038;
const EGL_RENDERABLE_TYPE: c_int = 0x3040;
const EGL_CONTEXT_CLIENT_VERSION: c_int = 0x3098;
const EGL_WINDOW_BIT: c_int = 0x0004;
const EGL_OPENGL_ES2_BIT: c_int = 0x0004;

#[link(name = "EGL")]
unsafe extern "C" {
    fn eglGetError() -> c_int;
    fn eglGetDisplay(id: *mut c_void) -> Handle;
    fn eglInitialize(display: Handle, major: *mut c_int, minor: *mut c_int) -> c_uint;
    fn eglTerminate(display: Handle) -> c_uint;
    fn eglReleaseThread() -> c_uint;
    fn eglChooseConfig(
        display: Handle,
        wanted: *const c_int,
        configs: *mut Handle,
        room: c_int,
        count: *mut c_int,
    ) -> c_uint;
    fn eglGetConfigAttrib(
        display: Handle,
        config: Handle,
        what: c_int,
        value: *mut c_int,
    ) -> c_uint;
    fn eglCreateContext(
        display: Handle,
        config: Handle,
        share: Handle,
        wanted: *const c_int,
    ) -> Handle;
    fn eglDestroyContext(display: Handle, context: Handle) -> c_uint;
    fn eglCreateWindowSurface(
        display: Handle,
        config: Handle,
        window: *mut c_void,
        wanted: *const c_int,
    ) -> Handle;
    fn eglDestroySurface(display: Handle, surface: Handle) -> c_uint;
    fn eglMakeCurrent(display: Handle, draw: Handle, read: Handle, context: Handle) -> c_uint;
    fn eglSwapBuffers(display: Handle, surface: Handle) -> c_uint;
}
