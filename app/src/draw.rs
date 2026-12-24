//! Puts an emulator's picture on the window, without copying it through memory.
use crate::display::{Formats, Picture};
use glow::HasContext;
use std::ffi::{CString, c_char, c_void};
use std::os::fd::AsRawFd;

type Handle = *mut c_void;
#[link(name = "EGL")]
unsafe extern "C" {
    fn eglGetCurrentDisplay() -> Handle;
    fn eglGetProcAddress(name: *const c_char) -> Option<unsafe extern "C" fn()>;
}
type QueryFormats = unsafe extern "C" fn(Handle, i32, *mut i32, *mut i32) -> u32;
type QueryModifiers = unsafe extern "C" fn(Handle, i32, i32, *mut u64, *mut u32, *mut i32) -> u32;
type CreateImage = unsafe extern "C" fn(Handle, Handle, u32, Handle, *const i32) -> Handle;
type DestroyImage = unsafe extern "C" fn(Handle, Handle) -> u32;
type ImageToTexture = unsafe extern "C" fn(u32, Handle);

pub struct Painter {
    display: Handle,
    create: CreateImage,
    destroy: DestroyImage,
    to_texture: ImageToTexture,
    program: glow::Program,
    vao: glow::VertexArray,
    texture: glow::Texture,
    pub formats: Formats,
}

/// SAFETY: `T` must be the function type that EGL documents for `name`.
unsafe fn load<T: Copy>(name: &str) -> Result<T, String> {
    let c = CString::new(name).unwrap();
    let f = unsafe { eglGetProcAddress(c.as_ptr()) }.ok_or_else(|| format!("the graphics driver lacks {name}"))?;
    assert_eq!(size_of::<T>(), size_of_val(&f));
    Ok(unsafe { std::mem::transmute_copy(&f) })
}

impl Painter {
    /// The window's graphics context has to be current, here and in `draw`.
    pub fn new(gl: &glow::Context) -> Result<Painter, String> {
        // SAFETY: plain EGL and GL calls on the current context, with the documented types.
        unsafe {
            let display = eglGetCurrentDisplay();
            if display.is_null() {
                return Err("no EGL display".into());
            }
            let (qf, qm): (QueryFormats, QueryModifiers) = (load("eglQueryDmaBufFormatsEXT")?, load("eglQueryDmaBufModifiersEXT")?);
            let header = if gl.version().is_embedded { "#version 300 es\nprecision highp float;\n" } else { "#version 150\n" };
            let program = gl.create_program()?;
            for (kind, text) in [
                (glow::VERTEX_SHADER, "out vec2 at; void main() { vec2 p = vec2(gl_VertexID & 1, gl_VertexID >> 1) * 2.0; at = vec2(p.x, 1.0 - p.y); gl_Position = vec4(p * 2.0 - 1.0, 0.0, 1.0); }"),
                (glow::FRAGMENT_SHADER, "in vec2 at; out vec4 color; uniform sampler2D picture; void main() { color = vec4(texture(picture, at).rgb, 1.0); }"),
            ] {
                let s = gl.create_shader(kind)?;
                gl.shader_source(s, &format!("{header}{text}"));
                gl.compile_shader(s);
                if !gl.get_shader_compile_status(s) {
                    return Err(gl.get_shader_info_log(s));
                }
                gl.attach_shader(program, s);
                gl.delete_shader(s);
            }
            gl.link_program(program);
            if !gl.get_program_link_status(program) {
                return Err(gl.get_program_info_log(program));
            }
            Ok(Painter {
                display,
                create: load("eglCreateImageKHR")?,
                destroy: load("eglDestroyImageKHR")?,
                to_texture: load("glEGLImageTargetTexture2DOES")?,
                program,
                vao: gl.create_vertex_array()?,
                texture: gl.create_texture()?,
                formats: Formats { list: formats(display, qf, qm), device: device(display) },
            })
        }
    }

    pub fn draw(&self, gl: &glow::Context, picture: &Picture, width: i32, height: i32) -> Result<(), String> {
        const PLANES: [[i32; 5]; 4] = [
            [0x3272, 0x3273, 0x3274, 0x3443, 0x3444],
            [0x3275, 0x3276, 0x3277, 0x3445, 0x3446],
            [0x3278, 0x3279, 0x327A, 0x3447, 0x3448],
            [0x3440, 0x3441, 0x3442, 0x3449, 0x344A],
        ];
        let mut a = vec![0x3057, picture.width, 0x3056, picture.height, 0x3271, picture.fourcc as i32];
        for (p, k) in picture.planes.iter().zip(PLANES) {
            a.extend([k[0], p.fd.as_raw_fd(), k[1], p.offset as i32, k[2], p.stride as i32]);
            if picture.modifier != NO_MODIFIER {
                a.extend([k[3], picture.modifier as u32 as i32, k[4], (picture.modifier >> 32) as i32]);
            }
        }
        a.push(0x3038); // EGL_NONE
        // SAFETY: `a` is a terminated attribute list, its file descriptors stay open during the call,
        // and the image lives until after the texture was drawn.
        unsafe {
            let image = (self.create)(self.display, std::ptr::null_mut(), 0x3270, std::ptr::null_mut(), a.as_ptr());
            if image.is_null() {
                return Err(format!("cannot show a {}x{} picture, format {:#x}, modifier {:#x}", picture.width, picture.height, picture.fourcc, picture.modifier));
            }
            gl.viewport(0, 0, width, height);
            for c in [glow::BLEND, glow::DEPTH_TEST, glow::SCISSOR_TEST, glow::CULL_FACE] {
                gl.disable(c);
            }
            gl.color_mask(true, true, true, true);
            gl.use_program(Some(self.program));
            gl.bind_vertex_array(Some(self.vao));
            gl.active_texture(glow::TEXTURE0);
            gl.bind_sampler(0, None);
            gl.bind_texture(glow::TEXTURE_2D, Some(self.texture));
            (self.to_texture)(glow::TEXTURE_2D, image);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::LINEAR as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, glow::LINEAR as i32);
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
            gl.bind_texture(glow::TEXTURE_2D, None);
            gl.bind_vertex_array(None);
            gl.use_program(None);
            (self.destroy)(self.display, image);
            match gl.get_error() {
                glow::NO_ERROR => Ok(()),
                e => Err(format!("graphics error {e:#x}")),
            }
        }
    }
}

const NO_MODIFIER: u64 = 0x00ff_ffff_ffff_ffff;

/// The number of the graphics card that draws the window.
fn device(display: Handle) -> Option<u64> {
    use std::os::unix::fs::MetadataExt;
    type Attribute = unsafe extern "C" fn(Handle, i32, *mut isize) -> u32;
    type Text = unsafe extern "C" fn(Handle, i32) -> *const c_char;
    // SAFETY: the documented types; the answer is a terminated text that EGL keeps.
    let node = unsafe {
        let (attribute, text): (Attribute, Text) = (load("eglQueryDisplayAttribEXT").ok()?, load("eglQueryDeviceStringEXT").ok()?);
        let mut d = 0isize;
        if attribute(display, 0x322c, &mut d) == 0 || d == 0 {
            return None;
        }
        // The render node, else the main one.
        let name = [0x3377, 0x3233].iter().map(|k| text(d as Handle, *k)).find(|t| !t.is_null())?;
        std::ffi::CStr::from_ptr(name).to_str().ok()?.to_string()
    };
    Some(std::fs::metadata(node).ok()?.rdev())
}
fn formats(display: Handle, qf: QueryFormats, qm: QueryModifiers) -> Vec<(u32, u64)> {
    // XRGB, ARGB, XBGR, ABGR with 8 and with 10 bits.
    let wanted: Vec<u32> = [b"XR24", b"AR24", b"XB24", b"AB24", b"XR30", b"AR30", b"XB30", b"AB30"].iter().map(|f| u32::from_le_bytes(**f)).collect();
    let mut out = vec![];
    // SAFETY: asks for the count first, then passes arrays of that size.
    unsafe {
        let mut n = 0;
        qf(display, 0, std::ptr::null_mut(), &mut n);
        let mut all = vec![0; n.max(0) as usize];
        qf(display, n, all.as_mut_ptr(), &mut n);
        for f in wanted.into_iter().filter(|f| all.contains(&(*f as i32))) {
            let mut n = 0;
            qm(display, f as i32, 0, std::ptr::null_mut(), std::ptr::null_mut(), &mut n);
            let (mut mods, mut external) = (vec![0u64; n.max(0) as usize], vec![0u32; n.max(0) as usize]);
            qm(display, f as i32, n, mods.as_mut_ptr(), external.as_mut_ptr(), &mut n);
            out.extend(mods.into_iter().zip(external).filter(|(_, e)| *e == 0).map(|(m, _)| (f, m)));
            out.push((f, NO_MODIFIER));
        }
    }
    out
}
