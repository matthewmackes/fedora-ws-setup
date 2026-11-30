//! The GTK GL renderer (feature `gtk`): draws a model as a hologram, a faint fill that hides the lines behind it and the feature
//! edges as bright lines, with glow (OpenGL 3.3 core). The function loader is libepoxy's, the same library GTK itself uses.

use crate::gltf1::Model;
use glam::Mat4;
use glow::HasContext;
use std::ffi::{c_void, CString};

/// A loader for glow built on libepoxy. Each GL entry point is exported as a function-pointer *variable* named `epoxy_<name>`
/// (it starts as a resolver that picks the right implementation for the context GTK has current), so the lookup reads that
/// variable's value; the plain name is tried too in case a build exports real functions.
pub fn epoxy_loader() -> Result<impl Fn(&str) -> *const c_void, String> {
    // Kept for the life of the program: the pointers it hands out live in the library.
    let lib: &'static libloading::Library = Box::leak(Box::new(unsafe { libloading::Library::new("libepoxy.so.0") }.map_err(|e| format!("libepoxy: {e}"))?));
    Ok(move |name: &str| {
        let var = CString::new(format!("epoxy_{name}")).ok();
        let plain = CString::new(name).ok();
        unsafe {
            // `lib.get::<*const *const c_void>` yields the address of the variable; one more read gives the pointer inside it.
            if let Some(v) = var.and_then(|c| lib.get::<*const *const c_void>(c.as_bytes_with_nul()).ok().map(|s| **s)) {
                return v;
            }
            plain.and_then(|c| lib.get::<unsafe extern "C" fn()>(c.as_bytes_with_nul()).ok().map(|f| *f as *const c_void)).unwrap_or(std::ptr::null())
        }
    })
}

/// A glow context on the GL context GTK has made current (call from a GLArea's realize or render).
pub fn context_from_epoxy() -> Result<glow::Context, String> {
    let loader = epoxy_loader()?;
    Ok(unsafe { glow::Context::from_loader_function(|s| loader(s)) })
}

const VERT: &str = "#version 330 core\nlayout(location=0) in vec3 pos;\nuniform mat4 mvp;\nvoid main(){ gl_Position = mvp * vec4(pos, 1.0); }\n";
const FRAG: &str = "#version 330 core\nuniform vec4 colour;\nout vec4 frag;\nvoid main(){ frag = colour; }\n";

pub struct Hologram {
    gl: glow::Context,
    program: glow::Program,
    vao: glow::VertexArray,
    buffers: [glow::Buffer; 3],
    tri_count: i32,
    line_count: i32,
    mvp: Option<glow::UniformLocation>,
    colour: Option<glow::UniformLocation>,
}

impl Hologram {
    /// Upload `model` and its feature `edges`. Call with the GLArea's context current.
    pub fn new(gl: glow::Context, model: &Model, edges: &[[u32; 2]]) -> Result<Self, String> {
        unsafe {
            let compile = |kind, src: &str| -> Result<glow::Shader, String> {
                let s = gl.create_shader(kind)?;
                gl.shader_source(s, src);
                gl.compile_shader(s);
                if gl.get_shader_compile_status(s) { Ok(s) } else { Err(format!("shader: {}", gl.get_shader_info_log(s))) }
            };
            let (v, f) = (compile(glow::VERTEX_SHADER, VERT)?, compile(glow::FRAGMENT_SHADER, FRAG)?);
            let program = gl.create_program()?;
            gl.attach_shader(program, v);
            gl.attach_shader(program, f);
            gl.link_program(program);
            if !gl.get_program_link_status(program) {
                return Err(format!("link: {}", gl.get_program_info_log(program)));
            }
            gl.delete_shader(v);
            gl.delete_shader(f);
            let vao = gl.create_vertex_array()?;
            gl.bind_vertex_array(Some(vao));
            let (vbo, tri_ebo, line_ebo) = (gl.create_buffer()?, gl.create_buffer()?, gl.create_buffer()?);
            let flat: Vec<f32> = model.positions.iter().flatten().copied().collect();
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, std::slice::from_raw_parts(flat.as_ptr() as *const u8, flat.len() * 4), glow::STATIC_DRAW);
            gl.enable_vertex_attrib_array(0);
            gl.vertex_attrib_pointer_f32(0, 3, glow::FLOAT, false, 12, 0);
            gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(tri_ebo));
            gl.buffer_data_u8_slice(glow::ELEMENT_ARRAY_BUFFER, std::slice::from_raw_parts(model.indices.as_ptr() as *const u8, model.indices.len() * 4), glow::STATIC_DRAW);
            let lines: Vec<u32> = edges.iter().flatten().copied().collect();
            gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(line_ebo));
            gl.buffer_data_u8_slice(glow::ELEMENT_ARRAY_BUFFER, std::slice::from_raw_parts(lines.as_ptr() as *const u8, lines.len() * 4), glow::STATIC_DRAW);
            gl.bind_vertex_array(None);
            let (mvp, colour) = (gl.get_uniform_location(program, "mvp"), gl.get_uniform_location(program, "colour"));
            Ok(Self { gl, program, vao, buffers: [vbo, tri_ebo, line_ebo], tri_count: model.indices.len() as i32, line_count: lines.len() as i32, mvp, colour })
        }
    }

    pub fn renderer_name(&self) -> String {
        unsafe { format!("{} | {}", self.gl.get_parameter_string(glow::RENDERER), self.gl.get_parameter_string(glow::VERSION)) }
    }

    /// Draw into the framebuffer GTK has bound: clear to transparent, then the fill and the lines. `mvp` is the full transform.
    pub fn draw(&self, mvp: Mat4, rgb: [f32; 3], width: i32, height: i32) {
        unsafe {
            let gl = &self.gl;
            gl.viewport(0, 0, width, height);
            gl.clear_color(0.0, 0.0, 0.0, 0.0);
            gl.clear(glow::COLOR_BUFFER_BIT | glow::DEPTH_BUFFER_BIT);
            gl.use_program(Some(self.program));
            gl.bind_vertex_array(Some(self.vao));
            gl.uniform_matrix_4_f32_slice(self.mvp.as_ref(), false, &mvp.to_cols_array());
            gl.enable(glow::DEPTH_TEST);
            gl.depth_func(glow::LEQUAL);
            gl.enable(glow::BLEND);
            gl.blend_func(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA);
            // The faint body: it also fills the depth buffer so lines behind it are hidden.
            gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(self.buffers[1]));
            gl.uniform_4_f32(self.colour.as_ref(), rgb[0], rgb[1], rgb[2], 0.10);
            gl.enable(glow::POLYGON_OFFSET_FILL);
            gl.polygon_offset(1.0, 1.0);
            gl.draw_elements(glow::TRIANGLES, self.tri_count, glow::UNSIGNED_INT, 0);
            gl.disable(glow::POLYGON_OFFSET_FILL);
            // The edges, bright.
            gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(self.buffers[2]));
            gl.uniform_4_f32(self.colour.as_ref(), rgb[0], rgb[1], rgb[2], 0.95);
            gl.draw_elements(glow::LINES, self.line_count, glow::UNSIGNED_INT, 0);
            gl.bind_vertex_array(None);
        }
    }
}

impl Drop for Hologram {
    fn drop(&mut self) {
        unsafe {
            self.gl.delete_program(self.program);
            self.gl.delete_vertex_array(self.vao);
            for b in self.buffers {
                self.gl.delete_buffer(b);
            }
        }
    }
}
