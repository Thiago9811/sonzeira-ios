//! The window of iOS for `opengl.rs`. EAGL connects both.
//!
//! The first iPads with 64 bits stay with iOS 12. Their system has this, and
//! what is newer than them must not be used here.

use super::system::*;
use anyhow::{Context as _, Result, bail, ensure};
use objc2::rc::{Allocated, Retained};
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use objc2_core_foundation::CGRect;
use std::ffi::c_uint;
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

pub struct Screen {
    context: Retained<AnyObject>,
    view: Retained<AnyObject>,
    /// Lies above the view, which is not made for OpenGL itself.
    layer: Retained<AnyObject>,
    /// What the layer shows next.
    picture: c_uint,
    /// Of that, in pixels.
    size: [u32; 2],
}

impl Screen {
    pub fn new(window: &Window) -> Result<Self> {
        let RawWindowHandle::UiKit(handle) = window.window_handle()?.as_raw() else {
            bail!("no window of iOS");
        };
        // SAFETY: this is the main thread, or there would be no handle. All of
        // these classes and methods are older than iOS 12, and take what they
        // are given here.
        unsafe {
            let view = Retained::retain(handle.ui_view.as_ptr().cast::<AnyObject>());
            let view = view.context("no view")?;
            let context = [3_usize, 2].into_iter().find_map(|version| {
                let new: Allocated<AnyObject> = msg_send![class!(EAGLContext), alloc];
                let context: Option<Retained<AnyObject>> = msg_send![new, initWithAPI: version];
                context
            });
            let context = context.context("no OpenGL ES")?;
            let is_current: bool =
                msg_send![class!(EAGLContext), setCurrentContext: Some(&*context)];
            ensure!(is_current, "no turn for OpenGL ES");

            let layer: Retained<AnyObject> = msg_send![class!(CAEAGLLayer), layer];
            // What is below it never shows, which saves the card some work.
            let _: () = msg_send![&*layer, setOpaque: true];
            let below: Retained<AnyObject> = msg_send![&*view, layer];
            let _: () = msg_send![&*below, addSublayer: &*layer];

            // There is no picture to draw on without these.
            let (mut frame, mut picture) = (0, 0);
            glGenFramebuffers(1, &mut frame);
            glBindFramebuffer(GL_FRAMEBUFFER, frame);
            glGenRenderbuffers(1, &mut picture);
            glBindRenderbuffer(GL_RENDERBUFFER, picture);
            Ok(Self {
                context,
                view,
                layer,
                picture,
                size: [0; 2],
            })
        }
    }

    /// Have a picture that is as large as the window, which may have turned.
    pub fn fit(&mut self, size: [u32; 2]) -> Result<()> {
        if self.size == size {
            return Ok(());
        }
        // SAFETY: as in `new`.
        unsafe {
            let bounds: CGRect = msg_send![&*self.view, bounds];
            let scale: f64 = msg_send![&*self.view, contentScaleFactor];
            // It would grow slowly otherwise.
            let _: () = msg_send![class!(CATransaction), begin];
            let _: () = msg_send![class!(CATransaction), setDisableActions: true];
            let _: () = msg_send![&*self.layer, setFrame: bounds];
            let _: () = msg_send![&*self.layer, setContentsScale: scale];
            let _: () = msg_send![class!(CATransaction), commit];

            let has_room: bool = msg_send![
                &*self.context,
                renderbufferStorage: GL_RENDERBUFFER as usize,
                fromDrawable: Some(&*self.layer)
            ];
            ensure!(has_room, "no room for {size:?} pixels");
            glFramebufferRenderbuffer(
                GL_FRAMEBUFFER,
                GL_COLOR_ATTACHMENT0,
                GL_RENDERBUFFER,
                self.picture,
            );
            let state = glCheckFramebufferStatus(GL_FRAMEBUFFER);
            ensure!(
                state == GL_FRAMEBUFFER_COMPLETE,
                "nothing to draw on: {state:#x}"
            );
        }
        log::info!("the picture has {size:?} pixels");
        self.size = size;
        Ok(())
    }

    pub fn show(&mut self) -> Result<()> {
        // SAFETY: the frame is complete, and its picture is still bound.
        let is_shown: bool =
            unsafe { msg_send![&*self.context, presentRenderbuffer: GL_RENDERBUFFER as usize] };
        ensure!(is_shown, "show a frame");
        Ok(())
    }
}

impl Drop for Screen {
    /// Everything on the card goes with the context. iOS ends an app that still
    /// draws in the background, so nothing may be left to do.
    fn drop(&mut self) {
        // SAFETY: nothing is drawn after this.
        unsafe {
            glFinish();
            let _: () = msg_send![&*self.layer, removeFromSuperlayer];
            let _: bool = msg_send![class!(EAGLContext), setCurrentContext: None::<&AnyObject>];
        }
    }
}
