//! Raw WebGL2 driver for the chess scene (wasm32 only).
//!
//! Two fixed views ([`crate::chess::View`]); the shader is fed the same camera
//! that [`crate::chess::pick`] projects through, so a click and the picture
//! agree by construction. Pieces are ray-marched from the SDF solids unless a
//! mesh was supplied for that kind ([`ChessRenderer::load_piece_mesh`]); a
//! supplied mesh is uploaded unchanged and only placed by uniforms.

use a2ui_solid::chess::Kind;
use a2ui_solid::stl::parse_binary_stl;
use wasm_bindgen::prelude::*;
use web_sys::{
    HtmlCanvasElement, WebGl2RenderingContext as Gl, WebGlFramebuffer, WebGlProgram,
    WebGlRenderbuffer, WebGlShader, WebGlTexture, WebGlVertexArrayObject,
};

use crate::chess::{
    Board, Material, START_FEN, View, Viewport, board_from_bytes, camera, mesh_placement,
    packed_knight, packed_profiles, parse_fen, pick, piece_materials, square_center,
};
use crate::{CHESS_BLIT, CHESS_FRAGMENT, CHESS_MESH_FRAGMENT, CHESS_MESH_VERTEX, VERTEX_SHADER};

fn now() -> f64 {
    web_sys::window()
        .and_then(|w| w.performance())
        .map_or(0.0, |p| p.now())
}

fn err(msg: impl Into<String>) -> JsValue {
    JsValue::from_str(&msg.into())
}

fn compile(gl: &Gl, kind: u32, src: &str) -> Result<WebGlShader, JsValue> {
    let s = gl.create_shader(kind).ok_or_else(|| err("create_shader"))?;
    gl.shader_source(&s, src);
    gl.compile_shader(&s);
    if gl.get_shader_parameter(&s, Gl::COMPILE_STATUS).as_bool() == Some(true) {
        Ok(s)
    } else {
        Err(err(gl.get_shader_info_log(&s).unwrap_or_default()))
    }
}

fn link(gl: &Gl, vs: &str, fs: &str, attribs: &[&str]) -> Result<WebGlProgram, JsValue> {
    let v = compile(gl, Gl::VERTEX_SHADER, vs)?;
    let f = compile(gl, Gl::FRAGMENT_SHADER, fs)?;
    let p = gl.create_program().ok_or_else(|| err("create_program"))?;
    gl.attach_shader(&p, &v);
    gl.attach_shader(&p, &f);
    for (i, a) in attribs.iter().enumerate() {
        gl.bind_attrib_location(&p, i as u32, a);
    }
    gl.link_program(&p);
    if gl.get_program_parameter(&p, Gl::LINK_STATUS).as_bool() != Some(true) {
        return Err(err(gl.get_program_info_log(&p).unwrap_or_default()));
    }
    Ok(p)
}

/// One uploaded mesh part.
struct GpuMesh {
    vao: WebGlVertexArrayObject,
    count: i32,
    bounds: ([f32; 3], [f32; 3]),
}

/// The offscreen linear target (float where the browser renders to float).
struct Target {
    fb: WebGlFramebuffer,
    color: WebGlTexture,
    depth: WebGlRenderbuffer,
    size: [u32; 2],
}

/// The chess scene on its own canvas. Draws only when something changed.
#[wasm_bindgen]
pub struct ChessRenderer {
    gl: Gl,
    canvas: HtmlCanvasElement,
    scene: WebGlProgram,
    mesh: WebGlProgram,
    blit: WebGlProgram,
    empty_vao: WebGlVertexArrayObject,
    meshes: [Vec<GpuMesh>; 6],
    target: Option<Target>,
    float_target: bool,
    board: Board,
    view: View,
    material: Material,
    steps: i32,
    dirty: bool,
    frames: u32,
    init_ms: f64,
}

/// March steps at full quality; [`ChessRenderer::render`] lowers it after a slow frame.
const FULL_STEPS: i32 = 160;
const MIN_STEPS: i32 = 48;
/// A frame slower than this (ms, measured with `sync`) lowers the step budget.
const SLOW_FRAME_MS: f64 = 40.0;

#[wasm_bindgen]
impl ChessRenderer {
    /// Creates the WebGL2 context on `canvas` and compiles the programs. Starts
    /// on the start position, top view, metal. No frame is drawn.
    #[wasm_bindgen(constructor)]
    pub fn new(canvas: HtmlCanvasElement) -> Result<ChessRenderer, JsValue> {
        let t0 = now();
        let gl: Gl = canvas
            .get_context("webgl2")?
            .ok_or_else(|| err("WebGL2 is not available"))?
            .dyn_into()?;
        let scene = link(&gl, VERTEX_SHADER, CHESS_FRAGMENT, &[])?;
        let mesh = link(
            &gl,
            CHESS_MESH_VERTEX,
            CHESS_MESH_FRAGMENT,
            &["a_pos", "a_nrm"],
        )?;
        let blit = link(&gl, VERTEX_SHADER, CHESS_BLIT, &[])?;
        let empty_vao = gl
            .create_vertex_array()
            .ok_or_else(|| err("create_vertex_array"))?;
        let float_target = gl
            .get_extension("EXT_color_buffer_float")
            .ok()
            .flatten()
            .is_some();
        Ok(Self {
            gl,
            canvas,
            scene,
            mesh,
            blit,
            empty_vao,
            meshes: Default::default(),
            target: None,
            float_target,
            board: parse_fen(START_FEN).unwrap_or([0; 64]),
            view: View::Top,
            material: Material::Metal,
            steps: FULL_STEPS,
            dirty: true,
            frames: 0,
            init_ms: now() - t0,
        })
    }

    /// Milliseconds spent creating the context and compiling the programs.
    #[wasm_bindgen(getter)]
    pub fn init_ms(&self) -> f64 {
        self.init_ms
    }

    /// Frames drawn so far (must not grow without a change).
    #[wasm_bindgen(getter)]
    pub fn frames(&self) -> u32 {
        self.frames
    }

    /// The current march-step budget (lowered after slow frames).
    #[wasm_bindgen(getter)]
    pub fn steps(&self) -> i32 {
        self.steps
    }

    /// Whether the scene renders into a float target (else 8-bit linear).
    #[wasm_bindgen(getter)]
    pub fn float_target(&self) -> bool {
        self.float_target
    }

    /// The GPU's own name for itself, unmasked where the browser allows.
    pub fn backend(&self) -> String {
        const UNMASKED_RENDERER: u32 = 0x9246;
        let gl = &self.gl;
        gl.get_extension("WEBGL_debug_renderer_info")
            .ok()
            .flatten()
            .and_then(|_| gl.get_parameter(UNMASKED_RENDERER).ok())
            .and_then(|v| v.as_string())
            .or_else(|| {
                gl.get_parameter(Gl::RENDERER)
                    .ok()
                    .and_then(|v| v.as_string())
            })
            .unwrap_or_default()
    }

    /// The position from a FEN (only the placement field is read).
    pub fn set_position(&mut self, fen: &str) -> Result<(), JsValue> {
        let b = parse_fen(fen).ok_or_else(|| err("not a FEN placement"))?;
        self.set(|s| s.board = b);
        Ok(())
    }

    /// The position as 64 bytes, a1 first: `0` empty, kind `1..=6` (P N B R Q K),
    /// `+8` black.
    pub fn set_board(&mut self, bytes: &[u8]) -> Result<(), JsValue> {
        let b = board_from_bytes(bytes).ok_or_else(|| err("not a 64-byte board"))?;
        self.set(|s| s.board = b);
        Ok(())
    }

    /// `"top"` or `"iso"`; false (and no change) otherwise.
    pub fn set_view(&mut self, view: &str) -> bool {
        View::parse(view).is_some_and(|v| {
            self.set(|s| s.view = v);
            true
        })
    }

    /// `"metal"`, `"glass"` or `"stone"`; false (and no change) otherwise.
    pub fn set_material(&mut self, preset: &str) -> bool {
        Material::parse(preset).is_some_and(|m| {
            self.set(|s| s.material = m);
            true
        })
    }

    /// Mark the scene changed (e.g. after the caller resized the canvas).
    pub fn invalidate(&mut self) {
        self.dirty = true;
    }

    /// Replace the mesh of piece `role` (`1..=6`, pawn knight bishop rook queen
    /// king) with a binary STL. Returns its triangle count.
    pub fn load_piece_mesh(&mut self, role: u8, stl: &[u8]) -> Result<u32, JsValue> {
        let k = Kind::from_code(role).ok_or_else(|| err("role must be 1..=6"))?;
        let part = self.upload(stl)?;
        let n = part.count as u32 / 3;
        self.meshes[k as usize - 1] = vec![part];
        self.dirty = true;
        Ok(n)
    }

    /// Add one more part to piece `role` (the king's cross, for a set that ships
    /// it separately). All parts of a role are placed together.
    pub fn load_piece_mesh_part(&mut self, role: u8, stl: &[u8]) -> Result<u32, JsValue> {
        let k = Kind::from_code(role).ok_or_else(|| err("role must be 1..=6"))?;
        let part = self.upload(stl)?;
        let n = part.count as u32 / 3;
        self.meshes[k as usize - 1].push(part);
        self.dirty = true;
        Ok(n)
    }

    /// Back to the SDF pieces for every kind.
    pub fn clear_piece_meshes(&mut self) {
        for parts in &mut self.meshes {
            for p in parts.drain(..) {
                self.gl.delete_vertex_array(Some(&p.vao));
            }
        }
        self.dirty = true;
    }

    /// The square under canvas pixel `(x, y)` (device px, y down), or `-1`.
    pub fn pick(&self, x: f32, y: f32) -> i32 {
        pick(self.view, x, y, self.viewport()).map_or(-1, i32::from)
    }

    /// Draws a frame if anything changed since the last one; returns the elapsed
    /// ms, or `-1` when nothing was drawn. With `sync` a one-pixel readback
    /// waits for the GPU, and a frame slower than 40 ms lowers the step budget
    /// for the next one.
    pub fn render(&mut self, sync: bool) -> Result<f64, JsValue> {
        let size = [self.canvas.width().max(1), self.canvas.height().max(1)];
        if self.target.as_ref().map(|t| t.size) != Some(size) {
            self.dirty = true;
        }
        if !self.dirty {
            return Ok(-1.0);
        }
        let t0 = now();
        self.ensure_target(size)?;
        self.draw(size);
        if sync {
            let mut px = [0u8; 4];
            let _ = self.gl.read_pixels_with_opt_u8_array(
                0,
                0,
                1,
                1,
                Gl::RGBA,
                Gl::UNSIGNED_BYTE,
                Some(&mut px),
            );
        }
        self.frames += 1;
        self.dirty = false;
        let ms = now() - t0;
        if sync && ms > SLOW_FRAME_MS && self.steps > MIN_STEPS {
            self.steps = (self.steps * 3 / 4).max(MIN_STEPS);
        }
        Ok(ms)
    }
}

impl ChessRenderer {
    fn set(&mut self, f: impl FnOnce(&mut Self)) {
        f(self);
        self.dirty = true;
    }

    fn viewport(&self) -> Viewport {
        Viewport {
            w: self.canvas.width() as f32,
            h: self.canvas.height() as f32,
        }
    }

    fn upload(&self, stl: &[u8]) -> Result<GpuMesh, JsValue> {
        let m = parse_binary_stl(stl).map_err(|e| err(e.to_string()))?;
        let bounds = m.bounds().ok_or_else(|| err("empty mesh"))?;
        let gl = &self.gl;
        let vao = gl
            .create_vertex_array()
            .ok_or_else(|| err("create_vertex_array"))?;
        gl.bind_vertex_array(Some(&vao));
        for (loc, data) in [(0u32, &m.positions), (1u32, &m.normals)] {
            let flat: Vec<f32> = data.iter().flatten().copied().collect();
            let buf = gl.create_buffer().ok_or_else(|| err("create_buffer"))?;
            gl.bind_buffer(Gl::ARRAY_BUFFER, Some(&buf));
            let arr = js_sys::Float32Array::from(flat.as_slice());
            gl.buffer_data_with_array_buffer_view(Gl::ARRAY_BUFFER, &arr, Gl::STATIC_DRAW);
            gl.enable_vertex_attrib_array(loc);
            gl.vertex_attrib_pointer_with_i32(loc, 3, Gl::FLOAT, false, 0, 0);
        }
        gl.bind_vertex_array(None);
        Ok(GpuMesh {
            vao,
            count: m.positions.len() as i32,
            bounds,
        })
    }

    fn ensure_target(&mut self, size: [u32; 2]) -> Result<(), JsValue> {
        if self.target.as_ref().map(|t| t.size) == Some(size) {
            return Ok(());
        }
        let gl = &self.gl;
        if let Some(t) = self.target.take() {
            gl.delete_framebuffer(Some(&t.fb));
            gl.delete_texture(Some(&t.color));
            gl.delete_renderbuffer(Some(&t.depth));
        }
        let color = gl.create_texture().ok_or_else(|| err("create_texture"))?;
        gl.bind_texture(Gl::TEXTURE_2D, Some(&color));
        for p in [Gl::TEXTURE_MIN_FILTER, Gl::TEXTURE_MAG_FILTER] {
            gl.tex_parameteri(Gl::TEXTURE_2D, p, Gl::NEAREST as i32);
        }
        let fmt = if self.float_target {
            Gl::RGBA16F
        } else {
            Gl::RGBA8
        };
        gl.tex_storage_2d(Gl::TEXTURE_2D, 1, fmt, size[0] as i32, size[1] as i32);
        let depth = gl
            .create_renderbuffer()
            .ok_or_else(|| err("create_renderbuffer"))?;
        gl.bind_renderbuffer(Gl::RENDERBUFFER, Some(&depth));
        gl.renderbuffer_storage(
            Gl::RENDERBUFFER,
            Gl::DEPTH_COMPONENT24,
            size[0] as i32,
            size[1] as i32,
        );
        let fb = gl
            .create_framebuffer()
            .ok_or_else(|| err("create_framebuffer"))?;
        gl.bind_framebuffer(Gl::FRAMEBUFFER, Some(&fb));
        gl.framebuffer_texture_2d(
            Gl::FRAMEBUFFER,
            Gl::COLOR_ATTACHMENT0,
            Gl::TEXTURE_2D,
            Some(&color),
            0,
        );
        gl.framebuffer_renderbuffer(
            Gl::FRAMEBUFFER,
            Gl::DEPTH_ATTACHMENT,
            Gl::RENDERBUFFER,
            Some(&depth),
        );
        let ok = gl.check_framebuffer_status(Gl::FRAMEBUFFER) == Gl::FRAMEBUFFER_COMPLETE;
        gl.bind_framebuffer(Gl::FRAMEBUFFER, None);
        if !ok {
            return Err(err("framebuffer incomplete"));
        }
        self.target = Some(Target {
            fb,
            color,
            depth,
            size,
        });
        Ok(())
    }

    /// Camera, material and light uniforms shared by the scene and mesh programs.
    fn common(&self, p: &WebGlProgram, size: [u32; 2]) {
        let gl = &self.gl;
        let l = |n: &str| gl.get_uniform_location(p, n);
        let cam = camera(self.view);
        gl.uniform2f(l("u_view").as_ref(), size[0] as f32, size[1] as f32);
        gl.uniform3fv_with_f32_array(l("u_right").as_ref(), &cam.right);
        gl.uniform3fv_with_f32_array(l("u_up").as_ref(), &cam.up);
        gl.uniform3fv_with_f32_array(l("u_fwd").as_ref(), &cam.fwd);
        gl.uniform4fv_with_f32_array(l("u_window").as_ref(), &cam.window);
        let [w, b] = piece_materials(self.material);
        gl.uniform1iv_with_i32_array(l("u_mode").as_ref(), &[w.mode, b.mode]);
        let cat = |x: [f32; 3], y: [f32; 3]| [x[0], x[1], x[2], y[0], y[1], y[2]];
        gl.uniform3fv_with_f32_array(l("u_color").as_ref(), &cat(w.color, b.color));
        gl.uniform1fv_with_f32_array(l("u_f0").as_ref(), &[w.f0, b.f0]);
        gl.uniform1fv_with_f32_array(l("u_ior").as_ref(), &[w.ior, b.ior]);
        gl.uniform3fv_with_f32_array(l("u_absorb").as_ref(), &cat(w.absorb, b.absorb));
        let light = [0.35f32, -0.55, 0.76];
        let n = light.iter().map(|v| v * v).sum::<f32>().sqrt();
        gl.uniform3fv_with_f32_array(l("u_light").as_ref(), &light.map(|v| v / n));
    }

    fn draw_scene(&self, size: [u32; 2], pass: i32) {
        let gl = &self.gl;
        let p = &self.scene;
        gl.use_program(Some(p));
        gl.bind_vertex_array(Some(&self.empty_vao));
        self.common(p, size);
        let l = |n: &str| gl.get_uniform_location(p, n);
        let board: Vec<i32> = self.board.iter().map(|&v| i32::from(v)).collect();
        gl.uniform1iv_with_i32_array(l("u_board").as_ref(), &board);
        let (pts, n) = packed_profiles();
        gl.uniform2fv_with_f32_array(l("u_prof").as_ref(), &pts);
        gl.uniform1iv_with_i32_array(l("u_prof_n").as_ref(), &n);
        let (a, b, k) = packed_knight();
        gl.uniform4fv_with_f32_array(l("u_blob_a").as_ref(), a.as_flattened());
        gl.uniform4fv_with_f32_array(l("u_blob_b").as_ref(), b.as_flattened());
        gl.uniform1f(l("u_blend").as_ref(), k);
        gl.uniform1i(l("u_steps").as_ref(), self.steps);
        let meshed: Vec<i32> = self
            .meshes
            .iter()
            .map(|m| i32::from(!m.is_empty()))
            .collect();
        gl.uniform1iv_with_i32_array(l("u_meshed").as_ref(), &meshed);
        gl.uniform1i(l("u_pass").as_ref(), pass);
        gl.draw_arrays(Gl::TRIANGLES, 0, 3);
    }

    fn draw_meshes(&self, size: [u32; 2], mirror: f32) {
        let gl = &self.gl;
        let p = &self.mesh;
        gl.use_program(Some(p));
        self.common(p, size);
        let l = |n: &str| gl.get_uniform_location(p, n);
        gl.uniform1f(l("u_mirror").as_ref(), mirror);
        for (sq, &code) in self.board.iter().enumerate() {
            let Some(kind) = Kind::from_code(code & 7) else {
                continue;
            };
            let parts = &self.meshes[kind as usize - 1];
            let Some(first) = parts.first() else {
                continue;
            };
            let bounds = parts.iter().fold(first.bounds, |(lo, hi), m| {
                (
                    [0, 1, 2].map(|i| lo[i].min(m.bounds.0[i])),
                    [0, 1, 2].map(|i| hi[i].max(m.bounds.1[i])),
                )
            });
            let Some(pl) = mesh_placement(kind, bounds) else {
                continue;
            };
            let black = code >= 8;
            gl.uniform3fv_with_f32_array(l("u_origin").as_ref(), &pl.origin);
            gl.uniform1f(l("u_scale").as_ref(), pl.scale);
            gl.uniform3fv_with_f32_array(l("u_place").as_ref(), &square_center(sq as u8));
            let flip = if black && kind == Kind::Knight {
                -1.0
            } else {
                1.0
            };
            gl.uniform1f(l("u_flip").as_ref(), flip);
            gl.uniform1i(l("u_side").as_ref(), i32::from(black));
            for m in parts {
                gl.bind_vertex_array(Some(&m.vao));
                gl.draw_arrays(Gl::TRIANGLES, 0, m.count);
            }
        }
    }

    fn draw(&self, size: [u32; 2]) {
        let gl = &self.gl;
        let Some(t) = &self.target else { return };
        gl.bind_framebuffer(Gl::FRAMEBUFFER, Some(&t.fb));
        gl.viewport(0, 0, size[0] as i32, size[1] as i32);
        gl.disable(Gl::CULL_FACE);
        gl.disable(Gl::BLEND);
        let any_mesh = self.meshes.iter().any(|m| !m.is_empty());
        if any_mesh {
            // 1. the meshes mirrored through the board's top (the reflection)
            gl.clear_color(0.0, 0.0, 0.0, 0.0);
            gl.clear_depth(1.0);
            gl.clear(Gl::COLOR_BUFFER_BIT | Gl::DEPTH_BUFFER_BIT);
            gl.enable(Gl::DEPTH_TEST);
            gl.depth_func(Gl::LESS);
            self.draw_meshes(size, -1.0);
            gl.disable(Gl::DEPTH_TEST);
            // 2. board reflection term: refl * (mirrored mesh where one was drawn,
            //    else the traced reflection); everything that is not the board's
            //    top clears to zero
            gl.enable(Gl::BLEND);
            gl.blend_func_separate(Gl::ONE_MINUS_DST_ALPHA, Gl::SRC_ALPHA, Gl::ZERO, Gl::ZERO);
            self.draw_scene(size, 1);
            // 3. everything else, added
            gl.blend_func_separate(Gl::ONE, Gl::ONE, Gl::ONE, Gl::ZERO);
            self.draw_scene(size, 2);
            gl.disable(Gl::BLEND);
            // 4. the meshes themselves, over the board
            gl.clear(Gl::DEPTH_BUFFER_BIT);
            gl.enable(Gl::DEPTH_TEST);
            self.draw_meshes(size, 1.0);
            gl.disable(Gl::DEPTH_TEST);
        } else {
            self.draw_scene(size, 0);
        }
        // linear target -> canvas
        gl.bind_framebuffer(Gl::FRAMEBUFFER, None);
        gl.viewport(0, 0, size[0] as i32, size[1] as i32);
        gl.use_program(Some(&self.blit));
        gl.bind_vertex_array(Some(&self.empty_vao));
        gl.active_texture(Gl::TEXTURE0);
        gl.bind_texture(Gl::TEXTURE_2D, Some(&t.color));
        gl.uniform1i(gl.get_uniform_location(&self.blit, "u_scene").as_ref(), 0);
        gl.draw_arrays(Gl::TRIANGLES, 0, 3);
    }
}
