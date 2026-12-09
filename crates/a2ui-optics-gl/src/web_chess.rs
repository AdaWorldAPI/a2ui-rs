//! Raw WebGL2 driver for the chess scene (wasm32 only).
//!
//! Two fixed views ([`crate::chess::View`]); the shader is fed the same camera
//! that [`crate::chess::pick`] projects through, so a click and the picture
//! agree by construction. Pieces are ray-marched from the SDF solids unless a
//! mesh was supplied for that kind ([`ChessRenderer::load_piece_mesh`]); a
//! supplied mesh is uploaded unchanged and only placed by uniforms.

use std::rc::Rc;

use a2ui_solid::chess::Kind;
use a2ui_solid::gltf::{Gltf, GltfError, GltfImage, GltfNodeMesh, parse_glb, parse_gltf};
use a2ui_solid::stl::parse_binary_stl;
use wasm_bindgen::prelude::*;
use web_sys::{
    HtmlCanvasElement, WebGl2RenderingContext as Gl, WebGlBuffer, WebGlFramebuffer, WebGlProgram,
    WebGlRenderbuffer, WebGlShader, WebGlSync, WebGlTexture, WebGlVertexArrayObject,
};

use crate::chess::{
    Board, Material, START_FEN, View, Viewport, board_from_bytes, camera, gpu_tier, lod_scale,
    mesh_placement, packed_knight, packed_profiles, parse_fen, pick, piece_materials,
    square_center, stand_fit, traced_pieces, yup_bounds_to_zup,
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

/// `COMPLETION_STATUS_KHR` of `KHR_parallel_shader_compile`.
const COMPLETION_STATUS: u32 = 0x91B1;

/// Links a program. With `deferred` (the context compiles in parallel) the link
/// status is not asked for here: asking waits for the compile, which is what
/// froze the page; [`ChessRenderer::ready`] asks once the compile is done.
fn link_program(
    gl: &Gl,
    vs: &str,
    fs: &str,
    attribs: &[&str],
    deferred: bool,
) -> Result<WebGlProgram, JsValue> {
    if !deferred {
        return link(gl, vs, fs, attribs);
    }
    let v = shader(gl, Gl::VERTEX_SHADER, vs)?;
    let f = shader(gl, Gl::FRAGMENT_SHADER, fs)?;
    let p = gl.create_program().ok_or_else(|| err("create_program"))?;
    gl.attach_shader(&p, &v);
    gl.attach_shader(&p, &f);
    for (i, a) in attribs.iter().enumerate() {
        gl.bind_attrib_location(&p, i as u32, a);
    }
    gl.link_program(&p);
    Ok(p)
}

/// A shader handed to the compiler, its status not asked for.
fn shader(gl: &Gl, kind: u32, src: &str) -> Result<WebGlShader, JsValue> {
    let s = gl.create_shader(kind).ok_or_else(|| err("create_shader"))?;
    gl.shader_source(&s, src);
    gl.compile_shader(&s);
    Ok(s)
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

/// One uploaded mesh part. Shared (`Rc`) when both colours use it.
struct GpuMesh {
    vao: WebGlVertexArrayObject,
    buffers: Vec<WebGlBuffer>,
    /// Vertices, or indices when `indexed`.
    count: i32,
    indexed: bool,
    /// Y-up (glTF): the shader turns it to the scene's axes.
    yup: bool,
    /// In the scene's Z-up axes (what [`mesh_placement`] takes).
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
/// The glTF material maps a piece mesh can carry; the discriminant is the
/// `map` code of `ChessRenderer::set_piece_map` and the order of the samplers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PieceMap {
    Base = 0,
    Normal = 1,
    MetalRough = 2,
    Occlusion = 3,
}

impl PieceMap {
    const COUNT: usize = 4;
    /// Sampler name prefixes in the mesh shader, one per map; the colour index
    /// is appended.
    const SAMPLERS: [&'static str; Self::COUNT] = crate::PIECE_MAP_SAMPLERS;

    fn from_code(code: u8) -> Option<Self> {
        Some(match code {
            0 => Self::Base,
            1 => Self::Normal,
            2 => Self::MetalRough,
            3 => Self::Occlusion,
            _ => return None,
        })
    }

    /// Only the base colour is colour data; the others are linear values.
    fn is_srgb(self) -> bool {
        self == Self::Base
    }
}

/// `(metallic, roughness, normal scale, occlusion strength)` for a colour with
/// no glTF material (an STL set): a polished dielectric. A glTF material that
/// omits a factor gets glTF's own default from the reader instead.
const DEFAULT_PBR: [f32; 4] = [0.0, 0.3, 1.0, 1.0];

#[wasm_bindgen]
pub struct ChessRenderer {
    gl: Gl,
    canvas: HtmlCanvasElement,
    scene: WebGlProgram,
    mesh: WebGlProgram,
    blit: WebGlProgram,
    empty_vao: WebGlVertexArrayObject,
    /// `[colour][kind - 1]`; colour 0 white, 1 black.
    meshes: [[Vec<Rc<GpuMesh>>; 6]; 2],
    /// Base-colour factor of the last glTF mesh loaded for each colour.
    base_color: [Option<[f32; 4]>; 2],
    /// `(metallic, roughness, normal scale, occlusion strength)` of the last
    /// glTF material loaded for each colour.
    pbr: [Option<[f32; 4]>; 2],
    /// `[colour][map]`: the glTF maps per colour (see [`PieceMap`]); a 1x1
    /// white stands in where none is set, and the shader skips that map.
    textures: [[Option<WebGlTexture>; PieceMap::COUNT]; 2],
    white: WebGlTexture,
    target: Option<Target>,
    float_target: bool,
    board: Board,
    view: View,
    material: Material,
    steps: i32,
    reflections: bool,
    dirty: bool,
    frames: u32,
    init_ms: f64,
    /// The fence after the last frame submitted without `sync`, and when it was
    /// submitted: [`ChessRenderer::gpu_ms`] reads it without blocking.
    fence: Option<(WebGlSync, f64)>,
    /// Programs handed to a parallel compile whose link status is not read yet.
    pending: bool,
    parallel: bool,
}

/// March steps at full quality; [`ChessRenderer::render`] lowers it after a slow frame.
const FULL_STEPS: i32 = 160;
const MIN_STEPS: i32 = 48;
/// A frame slower than this (ms, measured with `sync`) lowers the step budget.
const SLOW_FRAME_MS: f64 = 40.0;

/// What the page should know about `canvas`'s GPU before it builds a renderer
/// on it: the [`GpuTier`](crate::chess::GpuTier) in the low byte, and `0x100`
/// when the context compiles shaders in parallel. Creates the canvas's WebGL2
/// context, which [`ChessRenderer::new`] then reuses; errors without WebGL2.
#[wasm_bindgen]
pub fn chess_gpu_probe(canvas: &HtmlCanvasElement) -> Result<u32, JsValue> {
    let gl: Gl = canvas
        .get_context("webgl2")?
        .ok_or_else(|| err("WebGL2 is not available"))?
        .dyn_into()?;
    const UNMASKED_RENDERER: u32 = 0x9246;
    let unmasked = gl
        .get_extension("WEBGL_debug_renderer_info")
        .ok()
        .flatten()
        .is_some();
    let name = gl
        .get_parameter(if unmasked {
            UNMASKED_RENDERER
        } else {
            Gl::RENDERER
        })?
        .as_string()
        .unwrap_or_default();
    let parallel = gl
        .get_extension("KHR_parallel_shader_compile")
        .ok()
        .flatten()
        .is_some();
    Ok(u32::from(gpu_tier(&name) as u8) | if parallel { 0x100 } else { 0 })
}

/// The render scale after a frame of `ms` at `scale` (see
/// [`lod_scale`](crate::chess::lod_scale)).
#[wasm_bindgen]
pub fn chess_lod_scale(scale: f32, ms: f32, ceiling: f32) -> f32 {
    lod_scale(scale, ms, ceiling)
}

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
        // With parallel compilation the browser compiles off the page's thread
        // and `ready` reports when it is done; without it the first use waits.
        let parallel = gl
            .get_extension("KHR_parallel_shader_compile")
            .ok()
            .flatten()
            .is_some();
        let scene = link_program(&gl, VERTEX_SHADER, CHESS_FRAGMENT, &[], parallel)?;
        let mesh = link_program(
            &gl,
            CHESS_MESH_VERTEX,
            CHESS_MESH_FRAGMENT,
            &["a_pos", "a_nrm", "a_uv"],
            parallel,
        )?;
        let blit = link_program(&gl, VERTEX_SHADER, CHESS_BLIT, &[], parallel)?;
        let empty_vao = gl
            .create_vertex_array()
            .ok_or_else(|| err("create_vertex_array"))?;
        let white = gl.create_texture().ok_or_else(|| err("create_texture"))?;
        gl.bind_texture(Gl::TEXTURE_2D, Some(&white));
        gl.tex_image_2d_with_i32_and_i32_and_i32_and_format_and_type_and_opt_u8_array(
            Gl::TEXTURE_2D,
            0,
            Gl::RGBA8 as i32,
            1,
            1,
            0,
            Gl::RGBA,
            Gl::UNSIGNED_BYTE,
            Some(&[255, 255, 255, 255]),
        )?;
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
            base_color: [None; 2],
            pbr: [None; 2],
            textures: Default::default(),
            white,
            target: None,
            float_target,
            board: parse_fen(START_FEN).unwrap_or([0; 64]),
            view: View::Top,
            material: Material::Metal,
            steps: FULL_STEPS,
            reflections: true,
            dirty: true,
            frames: 0,
            init_ms: now() - t0,
            fence: None,
            pending: parallel,
            parallel,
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

    /// `"top"`, `"iso"` or `"side"`; false (and no change) otherwise.
    pub fn set_view(&mut self, view: &str) -> bool {
        View::parse(view).is_some_and(|v| {
            self.set(|s| s.view = v);
            true
        })
    }

    /// `"metal"`, `"glass"`, `"stone"` or `"model"` (supplied meshes as authored);
    /// false (and no change) otherwise.
    pub fn set_material(&mut self, preset: &str) -> bool {
        Material::parse(preset).is_some_and(|m| {
            self.set(|s| s.material = m);
            true
        })
    }

    /// Whether the board mirrors the pieces (on by default). Off, the board is
    /// lit but traces no reflection and the mirrored pass is skipped: the
    /// cheapest frame, for slow GPUs.
    pub fn set_reflections(&mut self, on: bool) {
        self.set(|s| s.reflections = on);
    }

    /// Mark the scene changed (e.g. after the caller resized the canvas).
    pub fn invalidate(&mut self) {
        self.dirty = true;
    }

    /// Replace the mesh of piece `role` (`1..=6`, pawn knight bishop rook queen
    /// king), for both colours, with a binary STL. Returns its triangle count.
    pub fn load_piece_mesh(&mut self, role: u8, stl: &[u8]) -> Result<u32, JsValue> {
        let k = Kind::from_code(role).ok_or_else(|| err("role must be 1..=6"))?;
        let part = Rc::new(self.upload_stl(stl)?);
        let n = part.count as u32 / 3;
        self.release_slot(k, 2);
        for colour in &mut self.meshes {
            colour[k as usize - 1] = vec![part.clone()];
        }
        self.dirty = true;
        Ok(n)
    }

    /// Add one more part to piece `role` (the king's cross, for a set that ships
    /// it separately), for both colours. All parts of a role are placed together.
    pub fn load_piece_mesh_part(&mut self, role: u8, stl: &[u8]) -> Result<u32, JsValue> {
        let k = Kind::from_code(role).ok_or_else(|| err("role must be 1..=6"))?;
        let part = Rc::new(self.upload_stl(stl)?);
        let n = part.count as u32 / 3;
        for colour in &mut self.meshes {
            colour[k as usize - 1].push(part.clone());
        }
        self.dirty = true;
        Ok(n)
    }

    /// Replace the mesh of piece `role` for `color` (`0` white, `1` black, `2` both)
    /// with the glTF node `node` of `doc` (an empty name: the first node that has
    /// a mesh, for a one-piece file). The mesh is Y-up and re-centred by the
    /// reader; its base-colour factor is remembered for the "model" material.
    /// Returns its triangle count.
    pub fn load_piece_gltf(
        &mut self,
        role: u8,
        color: u8,
        doc: &GltfDoc,
        node: &str,
    ) -> Result<u32, JsValue> {
        let k = Kind::from_code(role).ok_or_else(|| err("role must be 1..=6"))?;
        if color > 2 {
            return Err(err("color must be 0 (white), 1 (black) or 2 (both)"));
        }
        let m = doc.mesh(node).map_err(|e| err(e.to_string()))?;
        let part = Rc::new(self.upload_gltf(&m)?);
        let n = m.tri_count() as u32;
        self.release_slot(k, color);
        let colours: &[usize] = match color {
            0 => &[0],
            1 => &[1],
            _ => &[0, 1],
        };
        for &c in colours {
            self.meshes[c][k as usize - 1] = vec![part.clone()];
            let mat = &m.material;
            self.base_color[c] = Some(mat.base_color);
            self.pbr[c] = Some([
                mat.metallic,
                mat.roughness,
                mat.normal_scale,
                mat.occlusion_strength,
            ]);
        }
        self.dirty = true;
        Ok(n)
    }

    /// The base-colour texture of `color`'s glTF meshes (`0` white, `1` black,
    /// `2` both): `rgba` is `w * h * 4` bytes, top row first, sRGB-encoded, as
    /// `getImageData` returns it. Same as `set_piece_map(color, 0, ...)`.
    pub fn set_piece_texture(
        &mut self,
        color: u8,
        rgba: &[u8],
        w: u32,
        h: u32,
    ) -> Result<(), JsValue> {
        self.set_piece_map(color, 0, rgba, w, h)
    }

    /// One glTF map of `color`'s meshes (`0` white, `1` black, `2` both):
    /// `map` 0 base colour (sRGB), 1 normal, 2 metallic-roughness (green =
    /// roughness, blue = metal), 3 occlusion (red); 1..=3 are linear data.
    /// `rgba` is `w * h * 4` bytes, top row first. Mip-mapped and trilinear.
    pub fn set_piece_map(
        &mut self,
        color: u8,
        map: u8,
        rgba: &[u8],
        w: u32,
        h: u32,
    ) -> Result<(), JsValue> {
        if color > 2 {
            return Err(err("color must be 0 (white), 1 (black) or 2 (both)"));
        }
        let map = PieceMap::from_code(map).ok_or_else(|| err("map must be 0..=3"))?;
        if w == 0 || h == 0 || rgba.len() != w as usize * h as usize * 4 {
            return Err(err("rgba must be w * h * 4 bytes"));
        }
        let gl = &self.gl;
        let tex = gl.create_texture().ok_or_else(|| err("create_texture"))?;
        gl.bind_texture(Gl::TEXTURE_2D, Some(&tex));
        gl.pixel_storei(Gl::UNPACK_ALIGNMENT, 1);
        let internal = if map.is_srgb() {
            Gl::SRGB8_ALPHA8
        } else {
            Gl::RGBA8
        };
        gl.tex_image_2d_with_i32_and_i32_and_i32_and_format_and_type_and_opt_u8_array(
            Gl::TEXTURE_2D,
            0,
            internal as i32,
            w as i32,
            h as i32,
            0,
            Gl::RGBA,
            Gl::UNSIGNED_BYTE,
            Some(rgba),
        )?;
        gl.generate_mipmap(Gl::TEXTURE_2D);
        gl.tex_parameteri(
            Gl::TEXTURE_2D,
            Gl::TEXTURE_MIN_FILTER,
            Gl::LINEAR_MIPMAP_LINEAR as i32,
        );
        gl.tex_parameteri(Gl::TEXTURE_2D, Gl::TEXTURE_MAG_FILTER, Gl::LINEAR as i32);
        let m = map as usize;
        for c in 0..2usize {
            if (color == 2 || usize::from(color) == c)
                && let Some(old) = self.textures[c][m].replace(tex.clone())
                // both colours may hold one texture: delete it once
                && self.textures[1 - c][m].as_ref() != Some(&old)
            {
                self.gl.delete_texture(Some(&old));
            }
        }
        self.dirty = true;
        Ok(())
    }

    /// Back to the SDF pieces for every kind and colour (textures dropped too).
    pub fn clear_piece_meshes(&mut self) {
        for c in 0..2 {
            for k in 0..6 {
                for p in std::mem::take(&mut self.meshes[c][k]) {
                    self.free_mesh(p);
                }
            }
        }
        self.base_color = [None; 2];
        self.pbr = [None; 2];
        let [t0, t1] = std::mem::take(&mut self.textures);
        for (a, b) in t0.into_iter().zip(t1) {
            // a texture shared by both colours is deleted once
            for t in [a.clone(), b.filter(|t| Some(t) != a.as_ref())]
                .into_iter()
                .flatten()
            {
                self.gl.delete_texture(Some(&t));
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
        if sync {
            self.after_frame(ms);
        } else if self.fence.is_none() {
            // timed without stalling the page: the fence signals when the GPU is
            // done, and `gpu_ms` polls it from a later animation frame
            if let Some(f) = self.gl.fence_sync(Gl::SYNC_GPU_COMMANDS_COMPLETE, 0) {
                self.gl.flush();
                self.fence = Some((f, t0));
            }
        }
        Ok(ms)
    }

    /// How long the GPU took for the last frame drawn without `sync`, in ms from
    /// its submission until the GPU finished, or `-1` while it is still running
    /// (or nothing is being timed). Never waits: call it once per animation
    /// frame. The resolution is that of the polling, about one display frame.
    /// A slow frame lowers the step budget, as a `sync` frame does.
    pub fn gpu_ms(&mut self) -> f64 {
        let Some((fence, t0)) = &self.fence else {
            return -1.0;
        };
        let status = self.gl.get_sync_parameter(fence, Gl::SYNC_STATUS);
        if status.as_f64() != Some(f64::from(Gl::SIGNALED)) {
            return -1.0;
        }
        let ms = now() - t0;
        self.gl.delete_sync(Some(fence));
        self.fence = None;
        self.after_frame(ms);
        ms
    }

    /// Whether the context compiles shaders off the page's thread
    /// (`KHR_parallel_shader_compile`). Without it the first frame waits for the
    /// compile, which on a weak or software GPU takes seconds.
    #[wasm_bindgen(getter)]
    pub fn parallel_compile(&self) -> bool {
        self.parallel
    }

    /// Whether the programs are compiled and linked, so drawing will not wait
    /// for the compiler. Never waits: poll it once per animation frame before
    /// the first [`render`](Self::render). Errors with the compiler's log if a
    /// program failed. Without parallel compilation it is always `true` (the
    /// compile then happens at the first draw).
    pub fn ready(&mut self) -> Result<bool, JsValue> {
        if !self.pending {
            return Ok(true);
        }
        let gl = &self.gl;
        for p in [&self.scene, &self.mesh, &self.blit] {
            if gl.get_program_parameter(p, COMPLETION_STATUS).as_bool() == Some(false) {
                return Ok(false);
            }
        }
        for p in [&self.scene, &self.mesh, &self.blit] {
            if gl.get_program_parameter(p, Gl::LINK_STATUS).as_bool() != Some(true) {
                return Err(err(gl.get_program_info_log(p).unwrap_or_default()));
            }
        }
        self.pending = false;
        Ok(true)
    }

    /// Whether the browser took the WebGL context away (a GPU reset, or a
    /// frame the driver's watchdog killed). Nothing is drawn after that.
    pub fn context_lost(&self) -> bool {
        self.gl.is_context_lost()
    }
}

impl ChessRenderer {
    /// A slow frame lowers the march-step budget for the next one: in proportion
    /// to how slow it was (cost grows about linearly with steps), at least a
    /// quarter, never below `MIN_STEPS`.
    fn after_frame(&mut self, ms: f64) {
        if ms > SLOW_FRAME_MS && self.steps > MIN_STEPS {
            let k = (SLOW_FRAME_MS / ms).clamp(0.25, 0.75);
            self.steps = ((f64::from(self.steps) * k) as i32).max(MIN_STEPS);
        }
    }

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

    fn upload_stl(&self, stl: &[u8]) -> Result<GpuMesh, JsValue> {
        let m = parse_binary_stl(stl).map_err(|e| err(e.to_string()))?;
        let bounds = m.bounds().ok_or_else(|| err("empty mesh"))?;
        self.upload(&m.positions, &m.normals, &[], None, false, bounds)
    }

    fn upload_gltf(&self, m: &GltfNodeMesh) -> Result<GpuMesh, JsValue> {
        let bounds = m.bounds().ok_or_else(|| err("empty mesh"))?;
        self.upload(
            &m.positions,
            &m.normals,
            &m.uvs,
            Some(&m.indices),
            true,
            yup_bounds_to_zup(bounds),
        )
    }

    /// Positions and normals (and uvs, when present) as attributes 0, 1, 2; an
    /// index list makes the draw indexed. Nothing is changed on the way in.
    fn upload(
        &self,
        positions: &[[f32; 3]],
        normals: &[[f32; 3]],
        uvs: &[[f32; 2]],
        indices: Option<&[u32]>,
        yup: bool,
        bounds: ([f32; 3], [f32; 3]),
    ) -> Result<GpuMesh, JsValue> {
        let gl = &self.gl;
        let vao = gl
            .create_vertex_array()
            .ok_or_else(|| err("create_vertex_array"))?;
        gl.bind_vertex_array(Some(&vao));
        let mut buffers = Vec::new();
        let flat3 = |d: &[[f32; 3]]| d.iter().flatten().copied().collect::<Vec<f32>>();
        let flat2 = |d: &[[f32; 2]]| d.iter().flatten().copied().collect::<Vec<f32>>();
        let mut attrs: Vec<(u32, i32, Vec<f32>)> =
            vec![(0, 3, flat3(positions)), (1, 3, flat3(normals))];
        if !uvs.is_empty() {
            attrs.push((2, 2, flat2(uvs)));
        }
        for (loc, size, flat) in attrs {
            let buf = gl.create_buffer().ok_or_else(|| err("create_buffer"))?;
            gl.bind_buffer(Gl::ARRAY_BUFFER, Some(&buf));
            let arr = js_sys::Float32Array::from(flat.as_slice());
            gl.buffer_data_with_array_buffer_view(Gl::ARRAY_BUFFER, &arr, Gl::STATIC_DRAW);
            gl.enable_vertex_attrib_array(loc);
            gl.vertex_attrib_pointer_with_i32(loc, size, Gl::FLOAT, false, 0, 0);
            buffers.push(buf);
        }
        let count = match indices {
            Some(ix) => {
                let buf = gl.create_buffer().ok_or_else(|| err("create_buffer"))?;
                gl.bind_buffer(Gl::ELEMENT_ARRAY_BUFFER, Some(&buf));
                let arr = js_sys::Uint32Array::from(ix);
                gl.buffer_data_with_array_buffer_view(
                    Gl::ELEMENT_ARRAY_BUFFER,
                    &arr,
                    Gl::STATIC_DRAW,
                );
                buffers.push(buf);
                ix.len()
            }
            None => positions.len(),
        };
        gl.bind_vertex_array(None);
        Ok(GpuMesh {
            vao,
            buffers,
            count: count as i32,
            indexed: indices.is_some(),
            yup,
            bounds,
        })
    }

    /// Drop the GPU side of a mesh part nobody else holds.
    fn free_mesh(&self, part: Rc<GpuMesh>) {
        if let Ok(p) = Rc::try_unwrap(part) {
            self.gl.delete_vertex_array(Some(&p.vao));
            for b in &p.buffers {
                self.gl.delete_buffer(Some(b));
            }
        }
    }

    /// Free what a load into `(kind, color)` replaces (`color` 2: both).
    fn release_slot(&mut self, k: Kind, color: u8) {
        for c in 0..2usize {
            if color == 2 || usize::from(color) == c {
                for p in std::mem::take(&mut self.meshes[c][k as usize - 1]) {
                    self.free_mesh(p);
                }
            }
        }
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
        gl.uniform1i(l("u_inner").as_ref(), 64);
        gl.uniform1i(l("u_six").as_ref(), 6);
        gl.uniform1i(l("u_blobs").as_ref(), a.len() as i32);
        let meshed: Vec<i32> = self
            .meshes
            .iter()
            .flatten()
            .map(|m| i32::from(!m.is_empty()))
            .collect();
        gl.uniform1iv_with_i32_array(l("u_meshed").as_ref(), &meshed);
        gl.uniform1i(
            l("u_traced").as_ref(),
            i32::from(traced_pieces(&self.board, &meshed)),
        );
        gl.uniform1i(l("u_pass").as_ref(), pass);
        gl.uniform1i(l("u_reflect").as_ref(), i32::from(self.reflections));
        gl.draw_arrays(Gl::TRIANGLES, 0, 3);
    }

    fn draw_meshes(&self, size: [u32; 2], mirror: f32) {
        let gl = &self.gl;
        let p = &self.mesh;
        gl.use_program(Some(p));
        self.common(p, size);
        let l = |n: &str| gl.get_uniform_location(p, n);
        gl.uniform1f(l("u_mirror").as_ref(), mirror);
        let stand = if self.view.stands_pieces() {
            stand_fit()
        } else {
            (0.0, 0.0)
        };
        gl.uniform2f(l("u_stand").as_ref(), stand.0, stand.1);
        let model = self.material == Material::Model;
        gl.uniform1i(l("u_model").as_ref(), i32::from(model));
        // the fallback albedo (stone) where no glTF material was loaded
        let [w, b] = piece_materials(self.material);
        let base = |c: usize, fallback: [f32; 3]| {
            self.base_color[c].unwrap_or([fallback[0], fallback[1], fallback[2], 1.0])
        };
        let (bw, bb) = (base(0, w.color), base(1, b.color));
        gl.uniform4fv_with_f32_array(
            l("u_base").as_ref(),
            &[bw[0], bw[1], bw[2], bw[3], bb[0], bb[1], bb[2], bb[3]],
        );
        // per colour: which maps are set, and the material's factors
        let has: Vec<i32> = (0..2)
            .flat_map(|c| (0..PieceMap::COUNT).map(move |m| (c, m)))
            .map(|(c, m)| i32::from(self.textures[c][m].is_some()))
            .collect();
        gl.uniform4iv_with_i32_array(l("u_has").as_ref(), &has);
        let pbr = |c: usize| self.pbr[c].unwrap_or(DEFAULT_PBR);
        let (pw, pb) = (pbr(0), pbr(1));
        gl.uniform4fv_with_f32_array(
            l("u_pbr").as_ref(),
            &[pw[0], pw[1], pw[2], pw[3], pb[0], pb[1], pb[2], pb[3]],
        );
        for c in 0..2usize {
            for (m, name) in PieceMap::SAMPLERS.iter().enumerate() {
                let unit = (c * PieceMap::COUNT + m) as u32;
                gl.active_texture(Gl::TEXTURE0 + unit);
                let t = self.textures[c][m].as_ref().unwrap_or(&self.white);
                gl.bind_texture(Gl::TEXTURE_2D, Some(t));
                gl.uniform1i(l(&format!("{name}{c}")).as_ref(), unit as i32);
            }
        }
        gl.active_texture(Gl::TEXTURE0);
        for (sq, &code) in self.board.iter().enumerate() {
            let Some(kind) = Kind::from_code(code & 7) else {
                continue;
            };
            let black = code >= 8;
            let parts = &self.meshes[usize::from(black)][kind as usize - 1];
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
            gl.uniform3fv_with_f32_array(l("u_origin").as_ref(), &pl.origin);
            gl.uniform1f(l("u_scale").as_ref(), pl.scale);
            gl.uniform3fv_with_f32_array(l("u_place").as_ref(), &square_center(sq as u8));
            // one mesh for both colours: the black knight turns to face the other way;
            // a set with its own black mesh is drawn as authored
            let shared = self.meshes[0][kind as usize - 1]
                .first()
                .is_some_and(|w| Rc::ptr_eq(first, w));
            let flip = if black && kind == Kind::Knight && shared {
                -1.0
            } else {
                1.0
            };
            gl.uniform1f(l("u_flip").as_ref(), flip);
            gl.uniform1i(l("u_side").as_ref(), i32::from(black));
            for m in parts {
                gl.uniform1i(l("u_yup").as_ref(), i32::from(m.yup));
                gl.bind_vertex_array(Some(&m.vao));
                if m.indexed {
                    gl.draw_elements_with_i32(Gl::TRIANGLES, m.count, Gl::UNSIGNED_INT, 0);
                } else {
                    gl.draw_arrays(Gl::TRIANGLES, 0, m.count);
                }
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
        let any_mesh = self.meshes.iter().flatten().any(|m| !m.is_empty());
        if any_mesh {
            // 1. the meshes mirrored through the board's top (the reflection)
            gl.clear_color(0.0, 0.0, 0.0, 0.0);
            gl.clear_depth(1.0);
            gl.clear(Gl::COLOR_BUFFER_BIT | Gl::DEPTH_BUFFER_BIT);
            gl.enable(Gl::DEPTH_TEST);
            gl.depth_func(Gl::LESS);
            // pieces stood up in profile have no reflection in the board
            if self.reflections && !self.view.stands_pieces() {
                self.draw_meshes(size, -1.0);
            }
            gl.disable(Gl::DEPTH_TEST);
            // 2. board reflection term: refl * (mirrored mesh where one was drawn,
            //    else the traced reflection); everything that is not the board's
            //    top clears to zero
            //    A matte board has no reflection term: pass 1 would trace every
            //    pixel only to write the zeros the clear above already wrote,
            //    so it is skipped (on a weak GPU that is half the frame).
            gl.enable(Gl::BLEND);
            if self.reflections {
                gl.blend_func_separate(Gl::ONE_MINUS_DST_ALPHA, Gl::SRC_ALPHA, Gl::ZERO, Gl::ZERO);
                self.draw_scene(size, 1);
            }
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

/// A parsed glTF document (a `.glb`, or a `.gltf` with its `.bin`), kept so each
/// piece is read from it by node name without parsing again.
#[wasm_bindgen]
pub struct GltfDoc {
    inner: Gltf,
}

impl GltfDoc {
    /// The node's mesh; an empty name is the first node that has one.
    fn mesh(&self, node: &str) -> Result<GltfNodeMesh, GltfError> {
        if node.is_empty() {
            self.inner.first_mesh_node()
        } else {
            self.inner.node(node)
        }
    }
}

#[wasm_bindgen]
impl GltfDoc {
    /// Read a binary glTF. Refuses anything the reader does not understand.
    pub fn from_glb(bytes: &[u8]) -> Result<GltfDoc, JsValue> {
        parse_glb(bytes)
            .map(|inner| Self { inner })
            .map_err(|e| err(e.to_string()))
    }

    /// Read a `.gltf` from its JSON text and its `.bin` bytes.
    pub fn from_gltf(json: &str, bin: &[u8]) -> Result<GltfDoc, JsValue> {
        parse_gltf(json, bin)
            .map(|inner| Self { inner })
            .map_err(|e| err(e.to_string()))
    }

    /// The node names, document order.
    pub fn nodes(&self) -> Vec<String> {
        self.inner
            .node_names()
            .into_iter()
            .map(String::from)
            .collect()
    }

    /// The URI of one of the node's material maps (`map` as in
    /// `ChessRenderer::set_piece_map`), if it is a file reference.
    pub fn map_uri(&self, node: &str, map: u8) -> Option<String> {
        match self.map_image(node, map)? {
            GltfImage::Uri(u) => Some(u),
            GltfImage::Embedded { .. } => None,
        }
    }

    /// The encoded bytes of one of the node's maps, if embedded in the file.
    pub fn map_bytes(&self, node: &str, map: u8) -> Option<Vec<u8>> {
        let img = self.map_image(node, map)?;
        self.inner.image_bytes(&img).map(<[u8]>::to_vec)
    }

    fn map_image(&self, node: &str, map: u8) -> Option<GltfImage> {
        let m = self.mesh(node).ok()?.material;
        match PieceMap::from_code(map)? {
            PieceMap::Base => m.texture,
            PieceMap::Normal => m.normal,
            PieceMap::MetalRough => m.metal_rough,
            PieceMap::Occlusion => m.occlusion,
        }
    }

    /// The URI of the node's base-colour texture, if it is a file reference.
    pub fn texture_uri(&self, node: &str) -> Option<String> {
        match self.mesh(node).ok()?.material.texture? {
            GltfImage::Uri(u) => Some(u),
            GltfImage::Embedded { .. } => None,
        }
    }

    /// The encoded bytes of the node's base-colour texture, if embedded in the file.
    pub fn texture_bytes(&self, node: &str) -> Option<Vec<u8>> {
        let img = self.mesh(node).ok()?.material.texture?;
        self.inner.image_bytes(&img).map(<[u8]>::to_vec)
    }

    /// The MIME type of an embedded texture (`image/png`, `image/jpeg`), if declared.
    pub fn texture_mime(&self, node: &str) -> Option<String> {
        match self.mesh(node).ok()?.material.texture? {
            GltfImage::Embedded { mime, .. } => mime,
            GltfImage::Uri(_) => None,
        }
    }
}
