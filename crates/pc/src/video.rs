//! Affichage des images NV12 : la conversion en couleurs se fait sur la carte graphique.

use crate::decoder::Picture;
use eframe::{
    egui,
    glow::{self, HasContext},
};
use std::sync::{Arc, Mutex};

const VERTEX: &str = "#version 330 core
uniform int turns;
out vec2 uv;
void main() {
    vec2 p = vec2(gl_VertexID & 1, gl_VertexID >> 1);
    gl_Position = vec4(p * 2.0 - 1.0, 0.0, 1.0);
    vec2 t = vec2(p.x, 1.0 - p.y);
    for (int i = 0; i < turns; i++) t = vec2(t.y, 1.0 - t.x);
    uv = t;
}";

const FRAGMENT: &str = "#version 330 core
uniform sampler2D luma;
uniform sampler2D chroma;
uniform vec2 crop;
uniform bool bt709;
uniform bool full_range;
in vec2 uv;
out vec4 color;
void main() {
    float y = texture(luma, uv * crop).r;
    vec2 c = texture(chroma, uv * crop).rg - vec2(128.0 / 255.0);
    if (!full_range) { y = (y - 16.0 / 255.0) * 255.0 / 219.0; c *= 255.0 / 224.0; }
    vec3 rgb = bt709
        ? vec3(y + 1.5748 * c.y, y - 0.1873 * c.x - 0.4681 * c.y, y + 1.8556 * c.x)
        : vec3(y + 1.402 * c.y, y - 0.3441 * c.x - 0.7141 * c.y, y + 1.772 * c.x);
    color = vec4(clamp(rgb, 0.0, 1.0), 1.0);
}";

struct Gl {
    program: glow::Program,
    vao: glow::VertexArray,
    textures: [glow::Texture; 2],
    crop: [f32; 2],
    bt709: bool,
    full_range: bool,
    filled: bool,
}

/// La dernière image décodée, en attente d'affichage. Une image plus récente
/// remplace toujours la précédente : on n'affiche jamais de retard.
pub type Mailbox = Arc<Mutex<Option<Picture>>>;

pub struct VideoView {
    gl: Arc<Mutex<Gl>>,
    mailbox: Mailbox,
}

impl VideoView {
    pub fn new(gl: &glow::Context, mailbox: Mailbox) -> Result<Self, String> {
        unsafe {
            let program = gl.create_program()?;
            for (kind, src) in [(glow::VERTEX_SHADER, VERTEX), (glow::FRAGMENT_SHADER, FRAGMENT)] {
                let s = gl.create_shader(kind)?;
                gl.shader_source(s, src);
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
            let texture = || -> Result<_, String> {
                let t = gl.create_texture()?;
                gl.bind_texture(glow::TEXTURE_2D, Some(t));
                for (k, v) in [
                    (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
                    (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
                    (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
                    (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
                ] {
                    gl.tex_parameter_i32(glow::TEXTURE_2D, k, v as i32);
                }
                Ok(t)
            };
            let state = Gl {
                program,
                vao: gl.create_vertex_array()?,
                textures: [texture()?, texture()?],
                crop: [1.0; 2],
                bt709: true,
                full_range: false,
                filled: false,
            };
            Ok(Self { gl: Arc::new(Mutex::new(state)), mailbox })
        }
    }

    /// Oublie l'image précédente (nouveau téléphone).
    pub fn clear(&self) {
        self.mailbox.lock().unwrap().take();
        self.gl.lock().unwrap().filled = false;
    }

    pub fn paint(&self, ui: &egui::Ui, rect: egui::Rect, quarter_turns: i32) {
        let (state, mailbox) = (self.gl.clone(), self.mailbox.clone());
        let callback = eframe::egui_glow::CallbackFn::new(move |_, painter| {
            let gl = painter.gl();
            let mut s = state.lock().unwrap();
            let picture = mailbox.lock().unwrap().take();
            if let Some(p) = picture {
                unsafe { s.upload(gl, &p) };
            }
            if s.filled {
                unsafe { s.draw(gl, quarter_turns) };
            }
        });
        ui.painter().add(egui::PaintCallback { rect, callback: Arc::new(callback) });
    }
}

impl Gl {
    unsafe fn upload(&mut self, gl: &glow::Context, p: &Picture) {
        let (luma, chroma) = p.data.split_at(p.stride * p.rows);
        unsafe {
            gl.bind_buffer(glow::PIXEL_UNPACK_BUFFER, None);
            gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
            let planes = [
                (self.textures[0], luma, p.stride, p.rows, glow::R8, glow::RED),
                (self.textures[1], chroma, p.stride / 2, p.rows / 2, glow::RG8, glow::RG),
            ];
            for (texture, data, w, h, internal, format) in planes {
                gl.bind_texture(glow::TEXTURE_2D, Some(texture));
                gl.tex_image_2d(
                    glow::TEXTURE_2D,
                    0,
                    internal as i32,
                    w as i32,
                    h as i32,
                    0,
                    format,
                    glow::UNSIGNED_BYTE,
                    glow::PixelUnpackData::Slice(Some(data)),
                );
            }
            gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 4);
        }
        self.crop = [p.width as f32 / p.stride as f32, p.height as f32 / p.rows as f32];
        (self.bt709, self.full_range, self.filled) = (p.bt709, p.full_range, true);
    }

    unsafe fn draw(&self, gl: &glow::Context, turns: i32) {
        unsafe {
            let at = |name| gl.get_uniform_location(self.program, name);
            gl.use_program(Some(self.program));
            gl.disable(glow::BLEND);
            for (i, t) in self.textures.iter().enumerate() {
                gl.active_texture(glow::TEXTURE0 + i as u32);
                gl.bind_texture(glow::TEXTURE_2D, Some(*t));
            }
            gl.active_texture(glow::TEXTURE0);
            gl.uniform_1_i32(at("luma").as_ref(), 0);
            gl.uniform_1_i32(at("chroma").as_ref(), 1);
            gl.uniform_1_i32(at("turns").as_ref(), turns);
            gl.uniform_2_f32(at("crop").as_ref(), self.crop[0], self.crop[1]);
            gl.uniform_1_i32(at("bt709").as_ref(), self.bt709 as i32);
            gl.uniform_1_i32(at("full_range").as_ref(), self.full_range as i32);
            gl.bind_vertex_array(Some(self.vao));
            gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
        }
    }
}
