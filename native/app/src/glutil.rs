//! OpenGL plumbing: the connection to the context GTK made, shader programs, and the
//! off-screen targets the view draws into.
//!
//! GTK decides what the view gets: desktop OpenGL (3.3 core or newer) where there is one,
//! OpenGL ES (3.0 or newer) otherwise. Everything here works on both, and nothing else in the
//! program should need to know which one it is: shaders are written without a `#version` line
//! and get the right one from [`Gl::program`].

use std::ffi::c_void;
use std::ops::Deref;
use std::sync::OnceLock;

use glow::HasContext;
use gtk::{gdk, glib};

/// What the context turned out to be.
#[derive(Clone, Debug)]
pub struct GlInfo {
    /// OpenGL ES rather than desktop OpenGL.
    pub es: bool,
    /// The driver's own description, for the log and the About dialog.
    pub version: String,
    pub renderer: String,
    /// The most samples per pixel a multisampled target can have; 0 without multisampling.
    pub max_samples: i32,
}

/// The OpenGL functions of the context that was current when it was made.
/// Dereferences to `glow::Context`, so `gl.clear(…)` and the like work on it directly.
pub struct Gl {
    context: glow::Context,
    pub info: GlInfo,
}

impl Deref for Gl {
    type Target = glow::Context;
    fn deref(&self) -> &glow::Context {
        &self.context
    }
}

/// GTK talks to OpenGL through libepoxy and has it loaded already; taking the functions from
/// the same library gives the ones that belong to GTK's context, on X11 and Wayland alike.
fn epoxy() -> Result<&'static libloading::Library, String> {
    static LIBRARY: OnceLock<Result<libloading::Library, String>> = OnceLock::new();
    LIBRARY
        .get_or_init(|| unsafe { libloading::Library::new("libepoxy.so.0") }.map_err(|e| format!("libepoxy could not be loaded: {e}")))
        .as_ref()
        .map_err(Clone::clone)
}

impl Gl {
    /// For the context that is current: call it in the view's `realize` handler, after
    /// `make_current`.
    pub fn for_current_context() -> Result<Gl, String> {
        let library = epoxy()?;
        // libepoxy has a variable `epoxy_glClear` for every function `glClear`, holding a
        // pointer to the function. The symbol is the variable's address, so it is read once.
        let context = unsafe {
            glow::Context::from_loader_function(|name| {
                let symbol = format!("epoxy_{name}\0");
                match library.get::<*const *const c_void>(symbol.as_bytes()) {
                    Ok(variable) => **variable,
                    Err(_) => std::ptr::null(),
                }
            })
        };
        let version = context.version().clone();
        let (es, major, minor) = (version.is_embedded, version.major, version.minor);
        if (es && major < 3) || (!es && (major, minor) < (3, 3)) {
            return Err(format!(
                "the 3D view needs OpenGL 3.3 or OpenGL ES 3.0; this machine offers {} {major}.{minor}",
                if es { "OpenGL ES" } else { "OpenGL" }
            ));
        }
        let info = unsafe {
            GlInfo {
                es,
                version: context.get_parameter_string(glow::VERSION),
                renderer: context.get_parameter_string(glow::RENDERER),
                max_samples: context.get_parameter_i32(glow::MAX_SAMPLES).max(0),
            }
        };
        Ok(Gl { context, info })
    }

    /// The first lines of every shader: the language version, and for OpenGL ES the precision.
    pub fn shader_header(&self) -> &'static str {
        if self.info.es {
            "#version 300 es\nprecision highp float;\nprecision highp int;\n"
        } else {
            "#version 330 core\n"
        }
    }

    /// Compiles and links a program. The sources are written in the common subset of GLSL 3.30
    /// and GLSL ES 3.00 (`in`/`out`, `texture()`, an `out vec4` for the colour) and without a
    /// `#version` line. `attributes` gives each vertex attribute its index.
    pub fn program(&self, vertex: &str, fragment: &str, attributes: &[(u32, &str)]) -> Result<glow::Program, String> {
        unsafe {
            let program = self.create_program()?;
            let mut shaders = Vec::new();
            for (kind, label, source) in [(glow::VERTEX_SHADER, "vertex", vertex), (glow::FRAGMENT_SHADER, "fragment", fragment)] {
                let shader = self.create_shader(kind)?;
                self.shader_source(shader, &format!("{}{}", self.shader_header(), source));
                self.compile_shader(shader);
                if !self.get_shader_compile_status(shader) {
                    let log = self.get_shader_info_log(shader);
                    self.delete_shader(shader);
                    for shader in shaders {
                        self.delete_shader(shader);
                    }
                    self.delete_program(program);
                    return Err(format!("the {label} shader does not compile:\n{log}"));
                }
                self.attach_shader(program, shader);
                shaders.push(shader);
            }
            for (index, name) in attributes {
                self.bind_attrib_location(program, *index, name);
            }
            self.link_program(program);
            let linked = self.get_program_link_status(program);
            let log = if linked { String::new() } else { self.get_program_info_log(program) };
            for shader in shaders {
                self.detach_shader(program, shader);
                self.delete_shader(shader);
            }
            if !linked {
                self.delete_program(program);
                return Err(format!("the shader program does not link:\n{log}"));
            }
            Ok(program)
        }
    }

    /// Sets the depth a clear writes. OpenGL ES only has the function that takes a `float`,
    /// and an OpenGL 3.3 without the ES compatibility extension only the one that takes a `double`.
    pub fn clear_depth(&self, depth: f32) {
        unsafe {
            if self.info.es {
                self.clear_depth_f32(depth);
            } else {
                self.clear_depth_f64(depth as f64);
            }
        }
    }

    /// The framebuffer that is being drawn to. In the view's `render` handler, before anything
    /// else is bound, that is the one GTK wants the picture in; it is not framebuffer 0.
    pub fn bound_framebuffer(&self) -> Option<glow::Framebuffer> {
        unsafe { self.get_parameter_framebuffer(glow::DRAW_FRAMEBUFFER_BINDING) }
    }
}

/// An off-screen picture to draw into, with a depth buffer, and multisampled to smooth edges.
///
/// A frame of the view goes: `resize` to the view's size, `bind`, draw, `resolve_to` the
/// framebuffer GTK had bound.
pub struct RenderTarget {
    framebuffer: Option<glow::Framebuffer>,
    color: Option<glow::Renderbuffer>,
    depth: Option<glow::Renderbuffer>,
    wanted_samples: i32,
    width: i32,
    height: i32,
}

impl RenderTarget {
    /// `samples` is the number of samples per pixel to aim for (4 smooths edges well); the
    /// target takes fewer, or none, where the machine cannot do it. 0 gives a plain target.
    pub fn new(samples: i32) -> RenderTarget {
        RenderTarget { framebuffer: None, color: None, depth: None, wanted_samples: samples.max(0), width: 0, height: 0 }
    }

    /// Gives the target this size in pixels, keeping what is there if the size is unchanged.
    pub fn resize(&mut self, gl: &Gl, width: i32, height: i32) -> Result<(), String> {
        let (width, height) = (width.max(1), height.max(1));
        if self.framebuffer.is_some() && (width, height) == (self.width, self.height) {
            return Ok(());
        }
        unsafe {
            let previous = gl.bound_framebuffer();
            let framebuffer = match self.framebuffer {
                Some(framebuffer) => framebuffer,
                None => gl.create_framebuffer()?,
            };
            let color = match self.color {
                Some(color) => color,
                None => gl.create_renderbuffer()?,
            };
            let depth = match self.depth {
                Some(depth) => depth,
                None => gl.create_renderbuffer()?,
            };
            (self.framebuffer, self.color, self.depth) = (Some(framebuffer), Some(color), Some(depth));
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(framebuffer));
            let mut samples = self.wanted_samples.min(gl.info.max_samples);
            let complete = loop {
                while gl.get_error() != glow::NO_ERROR {}
                for (buffer, format, attachment) in [(color, glow::RGBA8, glow::COLOR_ATTACHMENT0), (depth, glow::DEPTH_COMPONENT24, glow::DEPTH_ATTACHMENT)] {
                    gl.bind_renderbuffer(glow::RENDERBUFFER, Some(buffer));
                    if samples > 1 {
                        gl.renderbuffer_storage_multisample(glow::RENDERBUFFER, samples, format, width, height);
                    } else {
                        gl.renderbuffer_storage(glow::RENDERBUFFER, format, width, height);
                    }
                    gl.framebuffer_renderbuffer(glow::FRAMEBUFFER, attachment, glow::RENDERBUFFER, Some(buffer));
                }
                gl.bind_renderbuffer(glow::RENDERBUFFER, None);
                let ok = gl.get_error() == glow::NO_ERROR && gl.check_framebuffer_status(glow::FRAMEBUFFER) == glow::FRAMEBUFFER_COMPLETE;
                if ok || samples <= 1 {
                    break ok;
                }
                samples /= 2;
            };
            gl.bind_framebuffer(glow::FRAMEBUFFER, previous);
            if !complete {
                return Err(format!("no off-screen picture of {width} × {height} could be made"));
            }
            (self.width, self.height) = (width, height);
        }
        Ok(())
    }

    /// Makes this the picture that is drawn to, and the whole of it the viewport.
    pub fn bind(&self, gl: &Gl) {
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, self.framebuffer);
            gl.viewport(0, 0, self.width, self.height);
        }
    }

    /// Copies the picture into `target` (smoothing the samples into pixels on the way) and
    /// leaves `target` bound. The target must have the same size. With `opaque` the copy's
    /// alpha is set to 1 everywhere, whatever blending left in it: GTK treats the view's
    /// alpha as transparency, and the view is not meant to show the window through.
    pub fn resolve_to(&self, gl: &Gl, target: Option<glow::Framebuffer>, opaque: bool) {
        unsafe {
            gl.disable(glow::SCISSOR_TEST);
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, self.framebuffer);
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, target);
            gl.blit_framebuffer(0, 0, self.width, self.height, 0, 0, self.width, self.height, glow::COLOR_BUFFER_BIT, glow::NEAREST);
            gl.bind_framebuffer(glow::FRAMEBUFFER, target);
            if opaque {
                gl.color_mask(false, false, false, true);
                gl.clear_color(0.0, 0.0, 0.0, 1.0);
                gl.clear(glow::COLOR_BUFFER_BIT);
                gl.color_mask(true, true, true, true);
            }
        }
    }

    /// Frees it. The context must be current, so call it in the view's `unrealize` handler.
    pub fn destroy(&mut self, gl: &Gl) {
        unsafe {
            if let Some(framebuffer) = self.framebuffer.take() {
                gl.delete_framebuffer(framebuffer);
            }
            for buffer in [self.color.take(), self.depth.take()].into_iter().flatten() {
                gl.delete_renderbuffer(buffer);
            }
        }
        (self.width, self.height) = (0, 0);
    }
}

/// A picture for GTK from RGBA bytes, top row first, whose colours are *not* yet multiplied
/// by their alpha (as a PNG decoder or a software renderer gives them).
pub fn texture_from_rgba(width: i32, height: i32, pixels: &[u8]) -> gdk::Texture {
    assert_eq!(pixels.len(), width as usize * height as usize * 4, "the picture's bytes must match its size");
    gdk::MemoryTexture::new(width, height, gdk::MemoryFormat::R8g8b8a8, &glib::Bytes::from(pixels), width as usize * 4).into()
}
