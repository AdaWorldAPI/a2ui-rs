//! glTF 2.0 — a minimal, strict reader for piece meshes, written by hand.
//!
//! Same posture as [`crate::stl`]: no dependency (the crate stays at zero), and
//! anything this reader does not understand is **refused with an error rather
//! than read partially**. A `.glb` or a `.gltf` plus its external `.bin` is read
//! into plain triangle data per node: positions, normals, optional `TEXCOORD_0`,
//! and indices, with the node's own transform applied.
//!
//! What is accepted: triangle primitives (`mode` 4), `POSITION` and `NORMAL`
//! as `FLOAT` `VEC3`, `TEXCOORD_0` as `FLOAT` `VEC2`, indices as unsigned
//! 8/16/32-bit, one buffer, strided or tightly packed views, node `matrix` or
//! translation/rotation/scale, composed through parent nodes.
//!
//! What is refused: sparse accessors, normalised or quantised attributes, other
//! component types, several buffers, a required extension (`extensionsRequired`
//! non-empty: Draco, mesh quantisation, …), out-of-range indices, any range that
//! leaves its buffer, non-finite numbers, primitives of one node that disagree
//! on material or on having texture coordinates.
//!
//! The data stays **Y-up** exactly as authored: converting to a renderer's axes
//! is the renderer's placement, not the reader's. [`GltfNodeMesh`] is, however,
//! re-centred: its base sits at `y = 0` and its footprint is centred on the
//! origin, so a piece taken from a set laid out on its own board arrives at the
//! origin of its own square.

use std::ops::Range;

// ---------------------------------------------------------------- errors

/// Why a buffer is not a glTF this reader accepts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GltfError {
    /// The JSON text is malformed.
    Json {
        /// Byte offset of the problem.
        offset: usize,
        /// What was wrong.
        what: &'static str,
    },
    /// A GLB shorter than its 12-byte header, or a chunk running past the end.
    Truncated,
    /// The first four bytes are not `glTF`.
    BadMagic,
    /// A GLB version other than 2.
    Version(u32),
    /// The GLB header's length is not the number of bytes given.
    Length {
        /// Bytes the header declares.
        declared: u32,
        /// Bytes present.
        actual: usize,
    },
    /// A GLB chunk problem (missing JSON chunk, length not a multiple of four, …).
    Chunk(&'static str),
    /// `asset.version` is not 2.x.
    AssetVersion,
    /// A required key is missing or has the wrong type.
    Field(&'static str),
    /// A reference (`mesh`, `accessor`, `bufferView`, …) names nothing.
    Reference(&'static str),
    /// `extensionsRequired` names an extension this reader does not implement.
    Extension(String),
    /// More than one buffer, a data-URI buffer, or a GLB with no BIN chunk.
    Buffers(&'static str),
    /// A buffer or view reaches past the bytes supplied.
    Overrun(&'static str),
    /// A sparse accessor.
    Sparse,
    /// A normalised accessor.
    Normalized,
    /// An accessor component type this reader does not read for that attribute.
    ComponentType(u32),
    /// An accessor whose `type` is not the one the attribute needs.
    AccessorType(String),
    /// An accessor with no elements.
    EmptyAccessor,
    /// An index at or beyond the vertex count.
    IndexOutOfRange {
        /// The index.
        index: u32,
        /// Vertices in the primitive.
        vertices: usize,
    },
    /// A primitive whose index (or vertex) count is not a multiple of three.
    TriangleCount(usize),
    /// A primitive `mode` other than triangles.
    Mode(u32),
    /// A primitive without `POSITION` or `NORMAL`.
    MissingAttribute(&'static str),
    /// Primitives of one node with different materials or mixed texture coordinates.
    MixedPrimitives,
    /// A coordinate or matrix entry is NaN or infinite.
    NonFinite,
    /// A node transform that cannot be inverted or whose rotation is zero.
    Degenerate,
    /// Node parents form a cycle, or a node has two parents.
    NodeGraph,
    /// No node of that name.
    NodeNotFound(String),
    /// The node has no mesh.
    NoMesh(String),
    /// No node of the document has a mesh.
    NoMeshNode,
    /// A texture this reader cannot resolve (extension-only source, `texCoord` ≠ 0, …).
    Texture(&'static str),
}

impl std::fmt::Display for GltfError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Json { offset, what } => write!(f, "JSON error at byte {offset}: {what}"),
            Self::Truncated => write!(f, "truncated glTF binary"),
            Self::BadMagic => write!(f, "not a glTF binary (magic is not `glTF`)"),
            Self::Version(v) => write!(f, "GLB version {v}, only 2 is read"),
            Self::Length { declared, actual } => {
                write!(f, "GLB header declares {declared} bytes, {actual} given")
            }
            Self::Chunk(w) => write!(f, "GLB chunk: {w}"),
            Self::AssetVersion => write!(f, "asset.version is not 2.x"),
            Self::Field(k) => write!(f, "missing or malformed `{k}`"),
            Self::Reference(k) => write!(f, "`{k}` refers to nothing"),
            Self::Extension(e) => write!(f, "required extension `{e}` is not supported"),
            Self::Buffers(w) => write!(f, "buffers: {w}"),
            Self::Overrun(w) => write!(f, "{w} reaches past its buffer"),
            Self::Sparse => write!(f, "sparse accessors are not read"),
            Self::Normalized => write!(f, "normalised accessors are not read"),
            Self::ComponentType(c) => write!(f, "component type {c} is not read here"),
            Self::AccessorType(t) => {
                write!(f, "accessor type `{t}` is not what the attribute needs")
            }
            Self::EmptyAccessor => write!(f, "accessor with no elements"),
            Self::IndexOutOfRange { index, vertices } => {
                write!(f, "index {index} with only {vertices} vertices")
            }
            Self::TriangleCount(n) => write!(f, "{n} is not a multiple of three"),
            Self::Mode(m) => write!(f, "primitive mode {m}, only triangles (4) are read"),
            Self::MissingAttribute(a) => write!(f, "primitive has no {a}"),
            Self::MixedPrimitives => write!(
                f,
                "primitives of one node differ in material or texture coordinates"
            ),
            Self::NonFinite => write!(f, "a value is not finite"),
            Self::Degenerate => write!(f, "degenerate node transform"),
            Self::NodeGraph => write!(f, "node hierarchy is not a forest"),
            Self::NodeNotFound(n) => write!(f, "no node named `{n}`"),
            Self::NoMesh(n) => write!(f, "node `{n}` has no mesh"),
            Self::NoMeshNode => write!(f, "no node has a mesh"),
            Self::Texture(w) => write!(f, "texture: {w}"),
        }
    }
}

impl std::error::Error for GltfError {}

type Res<T> = Result<T, GltfError>;

// ---------------------------------------------------------------- JSON

#[derive(Debug, Clone, PartialEq)]
enum Json {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

const MAX_DEPTH: usize = 64;

struct Parser<'a> {
    src: &'a str,
    i: usize,
}

impl<'a> Parser<'a> {
    fn err<T>(&self, what: &'static str) -> Res<T> {
        Err(GltfError::Json {
            offset: self.i,
            what,
        })
    }

    fn peek(&self) -> Option<u8> {
        self.src.as_bytes().get(self.i).copied()
    }

    fn ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.i += 1;
        }
    }

    fn eat(&mut self, b: u8, what: &'static str) -> Res<()> {
        if self.peek() == Some(b) {
            self.i += 1;
            Ok(())
        } else {
            self.err(what)
        }
    }

    fn word(&mut self, w: &str, v: Json) -> Res<Json> {
        if self.src[self.i..].starts_with(w) {
            self.i += w.len();
            Ok(v)
        } else {
            self.err("unknown literal")
        }
    }

    fn value(&mut self, depth: usize) -> Res<Json> {
        if depth > MAX_DEPTH {
            return self.err("nested too deeply");
        }
        self.ws();
        match self.peek() {
            Some(b'{') => self.object(depth),
            Some(b'[') => self.array(depth),
            Some(b'"') => Ok(Json::Str(self.string()?)),
            Some(b't') => self.word("true", Json::Bool(true)),
            Some(b'f') => self.word("false", Json::Bool(false)),
            Some(b'n') => self.word("null", Json::Null),
            Some(b'-' | b'0'..=b'9') => self.number(),
            _ => self.err("unexpected character"),
        }
    }

    fn number(&mut self) -> Res<Json> {
        let start = self.i;
        while matches!(
            self.peek(),
            Some(b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9')
        ) {
            self.i += 1;
        }
        match self.src[start..self.i].parse::<f64>() {
            Ok(v) if v.is_finite() => Ok(Json::Num(v)),
            _ => {
                self.i = start;
                self.err("bad number")
            }
        }
    }

    fn string(&mut self) -> Res<String> {
        self.eat(b'"', "expected a string")?;
        let mut out = String::new();
        loop {
            let Some(c) = self.src[self.i..].chars().next() else {
                return self.err("unterminated string");
            };
            self.i += c.len_utf8();
            match c {
                '"' => return Ok(out),
                '\\' => {
                    let Some(e) = self.peek() else {
                        return self.err("unterminated escape");
                    };
                    self.i += 1;
                    match e {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{8}'),
                        b'f' => out.push('\u{c}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => out.push(self.unicode()?),
                        _ => return self.err("unknown escape"),
                    }
                }
                c if (c as u32) < 0x20 => return self.err("control character in string"),
                c => out.push(c),
            }
        }
    }

    fn hex4(&mut self) -> Res<u32> {
        let Some(h) = self.src.get(self.i..self.i + 4) else {
            return self.err("short \\u escape");
        };
        let Ok(v) = u32::from_str_radix(h, 16) else {
            return self.err("bad \\u escape");
        };
        self.i += 4;
        Ok(v)
    }

    fn unicode(&mut self) -> Res<char> {
        let hi = self.hex4()?;
        let code = if (0xD800..0xDC00).contains(&hi) {
            if !self.src[self.i..].starts_with("\\u") {
                return self.err("lone surrogate");
            }
            self.i += 2;
            let lo = self.hex4()?;
            if !(0xDC00..0xE000).contains(&lo) {
                return self.err("lone surrogate");
            }
            0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00)
        } else {
            hi
        };
        match char::from_u32(code) {
            Some(c) => Ok(c),
            None => self.err("lone surrogate"),
        }
    }

    fn array(&mut self, depth: usize) -> Res<Json> {
        self.eat(b'[', "expected [")?;
        let mut v = Vec::new();
        self.ws();
        if self.peek() == Some(b']') {
            self.i += 1;
            return Ok(Json::Arr(v));
        }
        loop {
            v.push(self.value(depth + 1)?);
            self.ws();
            match self.peek() {
                Some(b',') => self.i += 1,
                Some(b']') => {
                    self.i += 1;
                    return Ok(Json::Arr(v));
                }
                _ => return self.err("expected , or ]"),
            }
        }
    }

    fn object(&mut self, depth: usize) -> Res<Json> {
        self.eat(b'{', "expected {")?;
        let mut v: Vec<(String, Json)> = Vec::new();
        self.ws();
        if self.peek() == Some(b'}') {
            self.i += 1;
            return Ok(Json::Obj(v));
        }
        loop {
            self.ws();
            let k = self.string()?;
            if v.iter().any(|(e, _)| *e == k) {
                return self.err("duplicate key");
            }
            self.ws();
            self.eat(b':', "expected :")?;
            let val = self.value(depth + 1)?;
            v.push((k, val));
            self.ws();
            match self.peek() {
                Some(b',') => self.i += 1,
                Some(b'}') => {
                    self.i += 1;
                    return Ok(Json::Obj(v));
                }
                _ => return self.err("expected , or }"),
            }
        }
    }
}

fn parse_json(src: &str) -> Res<Json> {
    let mut p = Parser { src, i: 0 };
    let v = p.value(0)?;
    p.ws();
    if p.i != src.len() {
        return p.err("trailing characters");
    }
    Ok(v)
}

impl Json {
    fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Obj(o) => o.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    fn as_arr(&self) -> Option<&[Json]> {
        match self {
            Json::Arr(a) => Some(a),
            _ => None,
        }
    }

    fn as_str(&self) -> Option<&str> {
        match self {
            Json::Str(s) => Some(s),
            _ => None,
        }
    }

    fn as_f64(&self) -> Option<f64> {
        match self {
            Json::Num(n) => Some(*n),
            _ => None,
        }
    }

    /// A non-negative integer that fits `u32`.
    fn as_index(&self) -> Option<usize> {
        let n = self.as_f64()?;
        (n >= 0.0 && n.fract() == 0.0 && n <= f64::from(u32::MAX)).then_some(n as usize)
    }

    /// `key` as an index: `Ok(None)` when absent, an error when present but not one.
    fn opt_index(&self, key: &'static str) -> Res<Option<usize>> {
        match self.get(key) {
            None => Ok(None),
            Some(v) => v.as_index().map(Some).ok_or(GltfError::Field(key)),
        }
    }

    fn req_index(&self, key: &'static str) -> Res<usize> {
        self.opt_index(key)?.ok_or(GltfError::Field(key))
    }

    /// A finite number under `key`, if present.
    fn number(&self, key: &'static str) -> Res<Option<f32>> {
        match self.get(key) {
            None => Ok(None),
            Some(v) => v
                .as_f64()
                .filter(|n| n.is_finite())
                .map(|n| Some(n as f32))
                .ok_or(GltfError::Field(key)),
        }
    }

    /// A number in `[0, 1]` under `key`, if present (glTF's factor range).
    fn unit(&self, key: &'static str) -> Res<Option<f32>> {
        match self.number(key)? {
            Some(n) if !(0.0..=1.0).contains(&n) => Err(GltfError::Field(key)),
            n => Ok(n),
        }
    }

    fn floats<const N: usize>(&self, key: &'static str) -> Res<Option<[f64; N]>> {
        let Some(v) = self.get(key) else {
            return Ok(None);
        };
        let a = v.as_arr().ok_or(GltfError::Field(key))?;
        if a.len() != N {
            return Err(GltfError::Field(key));
        }
        let mut out = [0.0; N];
        for (o, x) in out.iter_mut().zip(a) {
            *o = x.as_f64().ok_or(GltfError::Field(key))?;
        }
        Ok(Some(out))
    }
}

// ---------------------------------------------------------------- the document

const GLB_MAGIC: &[u8; 4] = b"glTF";
const CHUNK_JSON: u32 = 0x4E4F_534A;
const CHUNK_BIN: u32 = 0x004E_4942;

/// A parsed, validated glTF document and its single binary buffer.
#[derive(Debug, Clone)]
pub struct Gltf {
    root: Json,
    bin: Vec<u8>,
    /// Declared `byteLength` of buffer 0 (every view is bounded by it).
    buf_len: usize,
    parents: Vec<Option<usize>>,
}

/// Where a base-colour texture's pixels are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GltfImage {
    /// A URI as written (relative file name, or a `data:` URI): the caller
    /// resolves and decodes it.
    Uri(String),
    /// Encoded image bytes inside the binary buffer ([`Gltf::image_bytes`]).
    Embedded {
        /// MIME type (`image/png`, `image/jpeg`), if declared.
        mime: Option<String>,
        /// Byte range in the binary buffer.
        range: Range<usize>,
    },
}

/// The metallic-roughness material: factors and the four texture slots a
/// renderer needs. Every texture is read from `TEXCOORD_0`.
#[derive(Debug, Clone, PartialEq)]
pub struct GltfMaterial {
    /// `baseColorFactor` (linear RGBA), `[1; 4]` when absent.
    pub base_color: [f32; 4],
    /// The `baseColorTexture` image, if any (sRGB-encoded).
    pub texture: Option<GltfImage>,
    /// `metallicFactor`, `1` when absent (multiplies the texture's blue).
    pub metallic: f32,
    /// `roughnessFactor`, `1` when absent (multiplies the texture's green).
    pub roughness: f32,
    /// `metallicRoughnessTexture` (linear: green = roughness, blue = metal).
    pub metal_rough: Option<GltfImage>,
    /// `normalTexture` (linear, tangent space, +Y up as glTF defines it).
    pub normal: Option<GltfImage>,
    /// `normalTexture.scale`, `1` when absent.
    pub normal_scale: f32,
    /// `occlusionTexture` (linear: red = ambient occlusion).
    pub occlusion: Option<GltfImage>,
    /// `occlusionTexture.strength`, `1` when absent.
    pub occlusion_strength: f32,
}

impl Default for GltfMaterial {
    fn default() -> Self {
        Self {
            base_color: [1.0; 4],
            texture: None,
            metallic: 1.0,
            roughness: 1.0,
            metal_rough: None,
            normal: None,
            normal_scale: 1.0,
            occlusion: None,
            occlusion_strength: 1.0,
        }
    }
}

/// One node's mesh as plain triangle data: Y-up, the node's transform applied,
/// re-centred (base at `y = 0`, footprint centred on `x = z = 0`).
#[derive(Debug, Clone, PartialEq)]
pub struct GltfNodeMesh {
    /// The node's name (empty if it has none).
    pub name: String,
    /// Vertex positions.
    pub positions: Vec<[f32; 3]>,
    /// Unit vertex normals.
    pub normals: Vec<[f32; 3]>,
    /// `TEXCOORD_0`, one per vertex; empty when the mesh has none.
    pub uvs: Vec<[f32; 2]>,
    /// Triangle indices into the vertex arrays, three per triangle.
    pub indices: Vec<u32>,
    /// The material (the same for every primitive of the node).
    pub material: GltfMaterial,
}

impl GltfNodeMesh {
    /// Triangle count.
    #[must_use]
    pub fn tri_count(&self) -> usize {
        self.indices.len() / 3
    }

    /// Axis-aligned bounds of the positions.
    #[must_use]
    pub fn bounds(&self) -> Option<([f32; 3], [f32; 3])> {
        let first = *self.positions.first()?;
        Some(self.positions.iter().fold((first, first), |(lo, hi), p| {
            (
                [0, 1, 2].map(|i| lo[i].min(p[i])),
                [0, 1, 2].map(|i| hi[i].max(p[i])),
            )
        }))
    }
}

/// Read a binary glTF (`.glb`). The header's length must be exactly the bytes
/// given; the first chunk must be JSON; a BIN chunk is required when the first
/// buffer has no `uri`.
pub fn parse_glb(bytes: &[u8]) -> Res<Gltf> {
    if bytes.len() < 12 {
        return Err(GltfError::Truncated);
    }
    if &bytes[..4] != GLB_MAGIC {
        return Err(GltfError::BadMagic);
    }
    let u32_at =
        |o: usize| u32::from_le_bytes([bytes[o], bytes[o + 1], bytes[o + 2], bytes[o + 3]]);
    let version = u32_at(4);
    if version != 2 {
        return Err(GltfError::Version(version));
    }
    let declared = u32_at(8);
    if declared as usize != bytes.len() {
        return Err(GltfError::Length {
            declared,
            actual: bytes.len(),
        });
    }
    let mut json: Option<&[u8]> = None;
    let mut bin: Option<&[u8]> = None;
    let mut at = 12;
    let mut first = true;
    while at < bytes.len() {
        if bytes.len() - at < 8 {
            return Err(GltfError::Truncated);
        }
        let len = u32_at(at) as usize;
        let ty = u32_at(at + 4);
        let start = at + 8;
        let end = start.checked_add(len).ok_or(GltfError::Truncated)?;
        if end > bytes.len() {
            return Err(GltfError::Truncated);
        }
        if !len.is_multiple_of(4) {
            return Err(GltfError::Chunk("length is not a multiple of four"));
        }
        if first && ty != CHUNK_JSON {
            return Err(GltfError::Chunk("the first chunk is not JSON"));
        }
        match ty {
            CHUNK_JSON if json.is_none() => json = Some(&bytes[start..end]),
            CHUNK_JSON => return Err(GltfError::Chunk("two JSON chunks")),
            CHUNK_BIN if bin.is_none() => bin = Some(&bytes[start..end]),
            CHUNK_BIN => return Err(GltfError::Chunk("two BIN chunks")),
            _ => {} // unknown chunk types are skipped, as the format requires
        }
        first = false;
        at = end;
    }
    let json = json.ok_or(GltfError::Chunk("no JSON chunk"))?;
    let text = std::str::from_utf8(json).map_err(|_| GltfError::Chunk("JSON is not UTF-8"))?;
    Gltf::build(text, bin.map(<[u8]>::to_vec), true)
}

/// Read a `.gltf`: its JSON text and the bytes of its one external `.bin`
/// (buffer 0; the file name in the JSON is not consulted).
pub fn parse_gltf(json: &str, bin: &[u8]) -> Res<Gltf> {
    Gltf::build(json, Some(bin.to_vec()), false)
}

impl Gltf {
    fn build(text: &str, bin: Option<Vec<u8>>, glb: bool) -> Res<Self> {
        let root = parse_json(text)?;
        if !matches!(root, Json::Obj(_)) {
            return Err(GltfError::Field("root"));
        }
        let version = root
            .get("asset")
            .and_then(|a| a.get("version"))
            .and_then(Json::as_str)
            .ok_or(GltfError::Field("asset.version"))?;
        if !version.starts_with("2.") && version != "2" {
            return Err(GltfError::AssetVersion);
        }
        if let Some(req) = root.get("extensionsRequired") {
            let req = req.as_arr().ok_or(GltfError::Field("extensionsRequired"))?;
            if let Some(first) = req.first() {
                return Err(GltfError::Extension(
                    first.as_str().unwrap_or("?").to_string(),
                ));
            }
        }
        let buffers = match root.get("buffers") {
            None => &[][..],
            Some(b) => b.as_arr().ok_or(GltfError::Field("buffers"))?,
        };
        if buffers.len() > 1 {
            return Err(GltfError::Buffers("only one buffer is read"));
        }
        let bin = bin.unwrap_or_default();
        let mut buf_len = 0;
        if let Some(b) = buffers.first() {
            buf_len = b.req_index("byteLength")?;
            match b.get("uri") {
                None if !glb => return Err(GltfError::Buffers("buffer 0 has no uri")),
                None if bin.is_empty() => return Err(GltfError::Buffers("GLB has no BIN chunk")),
                Some(u) if glb => {
                    let _ = u;
                    return Err(GltfError::Buffers(
                        "a GLB's buffer 0 must use the BIN chunk",
                    ));
                }
                Some(u) if u.as_str().is_some_and(|s| s.starts_with("data:")) => {
                    return Err(GltfError::Buffers("data-URI buffers are not read"));
                }
                _ => {}
            }
            if buf_len > bin.len() {
                return Err(GltfError::Overrun("buffer 0"));
            }
        }
        let nodes = match root.get("nodes") {
            None => &[][..],
            Some(n) => n.as_arr().ok_or(GltfError::Field("nodes"))?,
        };
        let mut parents = vec![None; nodes.len()];
        for (i, n) in nodes.iter().enumerate() {
            let Some(ch) = n.get("children") else {
                continue;
            };
            for c in ch.as_arr().ok_or(GltfError::Field("children"))? {
                let c = c.as_index().ok_or(GltfError::Field("children"))?;
                if c >= nodes.len() {
                    return Err(GltfError::Reference("children"));
                }
                if parents[c].replace(i).is_some() {
                    return Err(GltfError::NodeGraph);
                }
            }
        }
        for start in 0..nodes.len() {
            let (mut at, mut steps) = (start, 0);
            while let Some(p) = parents[at] {
                at = p;
                steps += 1;
                if steps > nodes.len() {
                    return Err(GltfError::NodeGraph);
                }
            }
        }
        Ok(Self {
            root,
            bin,
            buf_len,
            parents,
        })
    }

    fn list(&self, key: &'static str) -> Res<&[Json]> {
        match self.root.get(key) {
            None => Ok(&[]),
            Some(v) => v.as_arr().ok_or(GltfError::Field(key)),
        }
    }

    /// The node names in document order (`""` for an unnamed node).
    #[must_use]
    pub fn node_names(&self) -> Vec<&str> {
        self.list("nodes")
            .unwrap_or(&[])
            .iter()
            .map(|n| n.get("name").and_then(Json::as_str).unwrap_or(""))
            .collect()
    }

    /// The triangles of the node called `name` (the first, if several share it).
    pub fn node(&self, name: &str) -> Res<GltfNodeMesh> {
        let nodes = self.list("nodes")?;
        let i = nodes
            .iter()
            .position(|n| n.get("name").and_then(Json::as_str) == Some(name))
            .ok_or_else(|| GltfError::NodeNotFound(name.to_string()))?;
        self.node_mesh(i)
    }

    /// The triangles of the first node (document order) that has a mesh: for a
    /// single-piece file.
    pub fn first_mesh_node(&self) -> Res<GltfNodeMesh> {
        let nodes = self.list("nodes")?;
        let i = nodes
            .iter()
            .position(|n| n.get("mesh").is_some())
            .ok_or(GltfError::NoMeshNode)?;
        self.node_mesh(i)
    }

    /// The encoded bytes of an embedded image (`None` for a URI image).
    #[must_use]
    pub fn image_bytes(&self, image: &GltfImage) -> Option<&[u8]> {
        match image {
            GltfImage::Embedded { range, .. } => self.bin.get(range.clone()),
            GltfImage::Uri(_) => None,
        }
    }

    // ---- accessors

    /// Validate accessor `idx` and return `(first byte, stride, count, component type)`.
    fn view(&self, idx: usize, ty: &str, allowed: &[u32]) -> Res<(usize, usize, usize, u32)> {
        let acc = self
            .list("accessors")?
            .get(idx)
            .ok_or(GltfError::Reference("accessor"))?;
        if acc.get("sparse").is_some() {
            return Err(GltfError::Sparse);
        }
        if acc
            .get("normalized")
            .is_some_and(|n| *n != Json::Bool(false))
        {
            return Err(GltfError::Normalized);
        }
        let got = acc
            .get("type")
            .and_then(Json::as_str)
            .ok_or(GltfError::Field("accessor.type"))?;
        let ncomp = match got {
            "SCALAR" => 1,
            "VEC2" => 2,
            "VEC3" => 3,
            other => return Err(GltfError::AccessorType(other.to_string())),
        };
        if got != ty {
            return Err(GltfError::AccessorType(got.to_string()));
        }
        let comp = u32::try_from(acc.req_index("componentType")?)
            .map_err(|_| GltfError::Field("componentType"))?;
        let size = match comp {
            5121 => 1,
            5123 => 2,
            5125 | 5126 => 4,
            _ => return Err(GltfError::ComponentType(comp)),
        };
        if !allowed.contains(&comp) {
            return Err(GltfError::ComponentType(comp));
        }
        let count = acc.req_index("count")?;
        if count == 0 {
            return Err(GltfError::EmptyAccessor);
        }
        let bv_idx = acc
            .opt_index("bufferView")?
            .ok_or(GltfError::Field("accessor.bufferView"))?;
        let bv = self
            .list("bufferViews")?
            .get(bv_idx)
            .ok_or(GltfError::Reference("bufferView"))?;
        if bv.req_index("buffer")? != 0 {
            return Err(GltfError::Reference("bufferView.buffer"));
        }
        let elem = ncomp * size;
        let stride = bv.opt_index("byteStride")?.unwrap_or(elem);
        if stride < elem || !stride.is_multiple_of(size) {
            return Err(GltfError::Field("byteStride"));
        }
        let bv_off = bv.opt_index("byteOffset")?.unwrap_or(0);
        let bv_len = bv.req_index("byteLength")?;
        let acc_off = acc.opt_index("byteOffset")?.unwrap_or(0);
        let overrun = GltfError::Overrun("an accessor");
        let bv_end = bv_off.checked_add(bv_len).ok_or(overrun.clone())?;
        if bv_end > self.buf_len {
            return Err(GltfError::Overrun("a bufferView"));
        }
        let last_end = (count - 1)
            .checked_mul(stride)
            .and_then(|v| v.checked_add(acc_off))
            .and_then(|v| v.checked_add(elem))
            .ok_or(overrun.clone())?;
        if last_end > bv_len {
            return Err(overrun);
        }
        Ok((bv_off + acc_off, stride, count, comp))
    }

    fn read_floats<const N: usize>(&self, idx: usize, ty: &str) -> Res<Vec<[f32; N]>> {
        let (start, stride, count, _) = self.view(idx, ty, &[5126])?;
        let mut out = Vec::with_capacity(count);
        for i in 0..count {
            let at = start + i * stride;
            let mut v = [0.0f32; N];
            for (k, c) in v.iter_mut().enumerate() {
                let o = at + k * 4;
                *c = f32::from_le_bytes([
                    self.bin[o],
                    self.bin[o + 1],
                    self.bin[o + 2],
                    self.bin[o + 3],
                ]);
                if !c.is_finite() {
                    return Err(GltfError::NonFinite);
                }
            }
            out.push(v);
        }
        Ok(out)
    }

    fn read_indices(&self, idx: usize) -> Res<Vec<u32>> {
        let (start, stride, count, comp) = self.view(idx, "SCALAR", &[5121, 5123, 5125])?;
        let b = &self.bin;
        Ok((0..count)
            .map(|i| {
                let o = start + i * stride;
                match comp {
                    5121 => u32::from(b[o]),
                    5123 => u32::from(u16::from_le_bytes([b[o], b[o + 1]])),
                    _ => u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]),
                }
            })
            .collect())
    }

    // ---- nodes

    /// The node's own matrix, column-major (`m[col * 4 + row]`).
    fn local_matrix(node: &Json) -> Res<[f64; 16]> {
        if let Some(m) = node.floats::<16>("matrix")? {
            if node.get("translation").is_some()
                || node.get("rotation").is_some()
                || node.get("scale").is_some()
            {
                return Err(GltfError::Field("matrix with translation/rotation/scale"));
            }
            return Ok(m);
        }
        let t = node.floats::<3>("translation")?.unwrap_or([0.0; 3]);
        let s = node.floats::<3>("scale")?.unwrap_or([1.0; 3]);
        let [x, y, z, w] = node
            .floats::<4>("rotation")?
            .unwrap_or([0.0, 0.0, 0.0, 1.0]);
        let len = (x * x + y * y + z * z + w * w).sqrt();
        if len < 1e-9 {
            return Err(GltfError::Degenerate);
        }
        let (x, y, z, w) = (x / len, y / len, z / len, w / len);
        let r = [
            [
                1.0 - 2.0 * (y * y + z * z),
                2.0 * (x * y - z * w),
                2.0 * (x * z + y * w),
            ],
            [
                2.0 * (x * y + z * w),
                1.0 - 2.0 * (x * x + z * z),
                2.0 * (y * z - x * w),
            ],
            [
                2.0 * (x * z - y * w),
                2.0 * (y * z + x * w),
                1.0 - 2.0 * (x * x + y * y),
            ],
        ];
        let mut m = [0.0; 16];
        for c in 0..3 {
            for row in 0..3 {
                m[c * 4 + row] = r[row][c] * s[c];
            }
        }
        m[12..15].copy_from_slice(&t);
        m[15] = 1.0;
        Ok(m)
    }

    fn world_matrix(&self, node: usize) -> Res<[f64; 16]> {
        let nodes = self.list("nodes")?;
        let mut m = Self::local_matrix(&nodes[node])?;
        let mut at = node;
        while let Some(p) = self.parents[at] {
            let pm = Self::local_matrix(&nodes[p])?;
            let mut out = [0.0; 16];
            for c in 0..4 {
                for r in 0..4 {
                    out[c * 4 + r] = (0..4).map(|k| pm[k * 4 + r] * m[c * 4 + k]).sum();
                }
            }
            m = out;
            at = p;
        }
        if m.iter().any(|v| !v.is_finite()) {
            return Err(GltfError::NonFinite);
        }
        Ok(m)
    }

    fn node_mesh(&self, node: usize) -> Res<GltfNodeMesh> {
        let nodes = self.list("nodes")?;
        let n = &nodes[node];
        let name = n
            .get("name")
            .and_then(Json::as_str)
            .unwrap_or("")
            .to_string();
        let mesh_idx = n
            .req_index("mesh")
            .map_err(|_| GltfError::NoMesh(name.clone()))?;
        let mesh = self
            .list("meshes")?
            .get(mesh_idx)
            .ok_or(GltfError::Reference("mesh"))?;
        let prims = mesh
            .get("primitives")
            .and_then(Json::as_arr)
            .filter(|p| !p.is_empty())
            .ok_or(GltfError::Field("primitives"))?;

        let m = self.world_matrix(node)?;
        // inverse-transpose of the upper 3x3: columns are cross products of columns
        let c = |j: usize| [m[j * 4], m[j * 4 + 1], m[j * 4 + 2]];
        let cross = |a: [f64; 3], b: [f64; 3]| {
            [
                a[1] * b[2] - a[2] * b[1],
                a[2] * b[0] - a[0] * b[2],
                a[0] * b[1] - a[1] * b[0],
            ]
        };
        let (c0, c1, c2) = (c(0), c(1), c(2));
        let n0 = cross(c1, c2);
        let det = c0[0] * n0[0] + c0[1] * n0[1] + c0[2] * n0[2];
        if det.abs() < 1e-12 {
            return Err(GltfError::Degenerate);
        }
        let (n1, n2) = (cross(c2, c0), cross(c0, c1));
        let mirrored = det < 0.0;

        let mut out = GltfNodeMesh {
            name,
            positions: Vec::new(),
            normals: Vec::new(),
            uvs: Vec::new(),
            indices: Vec::new(),
            material: GltfMaterial::default(),
        };
        let mut material: Option<Option<usize>> = None;
        let mut has_uv: Option<bool> = None;
        for p in prims {
            let mode = p.opt_index("mode")?.unwrap_or(4);
            if mode != 4 {
                return Err(GltfError::Mode(mode as u32));
            }
            let attrs = p.get("attributes").ok_or(GltfError::Field("attributes"))?;
            let pos = attrs
                .req_index("POSITION")
                .map_err(|_| GltfError::MissingAttribute("POSITION"))?;
            let nrm = attrs
                .req_index("NORMAL")
                .map_err(|_| GltfError::MissingAttribute("NORMAL"))?;
            let uv = attrs.opt_index("TEXCOORD_0")?;
            let positions = self.read_floats::<3>(pos, "VEC3")?;
            let normals = self.read_floats::<3>(nrm, "VEC3")?;
            if normals.len() != positions.len() {
                return Err(GltfError::Field("NORMAL count"));
            }
            let uvs = match uv {
                Some(i) => {
                    let u = self.read_floats::<2>(i, "VEC2")?;
                    if u.len() != positions.len() {
                        return Err(GltfError::Field("TEXCOORD_0 count"));
                    }
                    u
                }
                None => Vec::new(),
            };
            let mat = p.opt_index("material")?;
            if *material.get_or_insert(mat) != mat
                || *has_uv.get_or_insert(uv.is_some()) != uv.is_some()
            {
                return Err(GltfError::MixedPrimitives);
            }
            let idx = match p.opt_index("indices")? {
                Some(i) => self.read_indices(i)?,
                None => (0..positions.len() as u32).collect(),
            };
            if !idx.len().is_multiple_of(3) {
                return Err(GltfError::TriangleCount(idx.len()));
            }
            if let Some(&bad) = idx.iter().find(|&&i| i as usize >= positions.len()) {
                return Err(GltfError::IndexOutOfRange {
                    index: bad,
                    vertices: positions.len(),
                });
            }
            let base = out.positions.len() as u32;
            for v in &positions {
                let v = v.map(f64::from);
                out.positions.push(
                    [0, 1, 2].map(|r| {
                        (m[r] * v[0] + m[4 + r] * v[1] + m[8 + r] * v[2] + m[12 + r]) as f32
                    }),
                );
            }
            for v in &normals {
                let v = v.map(f64::from);
                let t = [0, 1, 2].map(|r| n0[r] * v[0] + n1[r] * v[1] + n2[r] * v[2]);
                let l = (t[0] * t[0] + t[1] * t[1] + t[2] * t[2]).sqrt();
                out.normals.push(if l < 1e-12 {
                    [0.0; 3]
                } else {
                    t.map(|x| (x / l) as f32)
                });
            }
            out.uvs.extend(uvs);
            for t in idx.as_chunks::<3>().0 {
                // a mirroring transform reverses the winding
                let tri = if mirrored {
                    [t[0], t[2], t[1]]
                } else {
                    [t[0], t[1], t[2]]
                };
                out.indices.extend(tri.map(|i| i + base));
            }
        }
        if out.positions.iter().flatten().any(|v| !v.is_finite()) {
            return Err(GltfError::NonFinite);
        }
        // base at y = 0, footprint centred
        let (lo, hi) = out.bounds().ok_or(GltfError::EmptyAccessor)?;
        let shift = [(lo[0] + hi[0]) * 0.5, lo[1], (lo[2] + hi[2]) * 0.5];
        for p in &mut out.positions {
            for k in 0..3 {
                p[k] -= shift[k];
            }
        }
        out.material = self.material(material.flatten())?;
        Ok(out)
    }

    fn material(&self, idx: Option<usize>) -> Res<GltfMaterial> {
        let Some(idx) = idx else {
            return Ok(GltfMaterial::default());
        };
        let mat = self
            .list("materials")?
            .get(idx)
            .ok_or(GltfError::Reference("material"))?;
        let mut out = GltfMaterial::default();
        if let Some(pbr) = mat.get("pbrMetallicRoughness") {
            out.base_color = pbr
                .floats::<4>("baseColorFactor")?
                .map_or([1.0; 4], |c| c.map(|v| v as f32));
            out.metallic = pbr.unit("metallicFactor")?.unwrap_or(1.0);
            out.roughness = pbr.unit("roughnessFactor")?.unwrap_or(1.0);
            out.texture = self.texture_slot(pbr.get("baseColorTexture"))?;
            out.metal_rough = self.texture_slot(pbr.get("metallicRoughnessTexture"))?;
        }
        if let Some(t) = mat.get("normalTexture") {
            out.normal = self.texture_slot(Some(t))?;
            out.normal_scale = t.number("scale")?.unwrap_or(1.0);
        }
        if let Some(t) = mat.get("occlusionTexture") {
            out.occlusion = self.texture_slot(Some(t))?;
            out.occlusion_strength = t.unit("strength")?.unwrap_or(1.0);
        }
        Ok(out)
    }

    /// One `textureInfo` (`{"index", "texCoord"}`) resolved to its image.
    fn texture_slot(&self, info: Option<&Json>) -> Res<Option<GltfImage>> {
        let Some(t) = info else {
            return Ok(None);
        };
        if t.opt_index("texCoord")?.unwrap_or(0) != 0 {
            return Err(GltfError::Texture("only TEXCOORD_0 is read"));
        }
        let tex = self
            .list("textures")?
            .get(t.req_index("index")?)
            .ok_or(GltfError::Reference("texture"))?;
        let src = tex
            .opt_index("source")?
            .ok_or(GltfError::Texture("no plain image source"))?;
        let img = self
            .list("images")?
            .get(src)
            .ok_or(GltfError::Reference("image"))?;
        Ok(Some(self.image(img)?))
    }

    fn image(&self, img: &Json) -> Res<GltfImage> {
        if let Some(u) = img.get("uri") {
            return Ok(GltfImage::Uri(
                u.as_str().ok_or(GltfError::Field("image.uri"))?.to_string(),
            ));
        }
        let bv = self
            .list("bufferViews")?
            .get(
                img.opt_index("bufferView")?
                    .ok_or(GltfError::Texture("image has no source"))?,
            )
            .ok_or(GltfError::Reference("bufferView"))?;
        if bv.req_index("buffer")? != 0 {
            return Err(GltfError::Reference("bufferView.buffer"));
        }
        let start = bv.opt_index("byteOffset")?.unwrap_or(0);
        let end = start
            .checked_add(bv.req_index("byteLength")?)
            .filter(|&e| e <= self.buf_len)
            .ok_or(GltfError::Overrun("an image"))?;
        Ok(GltfImage::Embedded {
            mime: img
                .get("mimeType")
                .and_then(Json::as_str)
                .map(str::to_string),
            range: start..end,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Three vertices, a u16 index list; positions 0..36, normals 36..72,
    /// uvs 72..96, indices 96..102, padded to 104.
    fn tri_bin() -> Vec<u8> {
        let mut b = Vec::new();
        for v in [[0.0f32, 2.0, 0.0], [2.0, 2.0, 0.0], [0.0, 3.0, 2.0]] {
            v.iter().for_each(|c| b.extend_from_slice(&c.to_le_bytes()));
        }
        for _ in 0..3 {
            [0.0f32, 1.0, 0.0]
                .iter()
                .for_each(|c| b.extend_from_slice(&c.to_le_bytes()));
        }
        for v in [[0.0f32, 0.0], [1.0, 0.0], [0.0, 1.0]] {
            v.iter().for_each(|c| b.extend_from_slice(&c.to_le_bytes()));
        }
        for i in [0u16, 1, 2] {
            b.extend_from_slice(&i.to_le_bytes());
        }
        b.extend_from_slice(&[0, 0]);
        b
    }

    fn doc(nodes: &str, buffer_extra: &str) -> String {
        format!(
            r#"{{"asset":{{"version":"2.0"}},"scene":0,"scenes":[{{"nodes":[0]}}],
"nodes":{nodes},
"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0,"NORMAL":1,"TEXCOORD_0":2}},"indices":3,"material":0}}]}}],
"materials":[{{"pbrMetallicRoughness":{{"baseColorFactor":[0.5,0.25,1,1],"baseColorTexture":{{"index":0}}}}}}],
"textures":[{{"source":0}}],"images":[{{"uri":"tex/a.png"}}],
"accessors":[
 {{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}},
 {{"bufferView":1,"componentType":5126,"count":3,"type":"VEC3"}},
 {{"bufferView":2,"componentType":5126,"count":3,"type":"VEC2"}},
 {{"bufferView":3,"componentType":5123,"count":3,"type":"SCALAR"}}],
"bufferViews":[
 {{"buffer":0,"byteOffset":0,"byteLength":36}},
 {{"buffer":0,"byteOffset":36,"byteLength":36}},
 {{"buffer":0,"byteOffset":72,"byteLength":24}},
 {{"buffer":0,"byteOffset":96,"byteLength":6}}],
"buffers":[{{"byteLength":104{buffer_extra}}}]}}"#
        )
    }

    fn glb(json: &str, bin: &[u8]) -> Vec<u8> {
        let mut j = json.as_bytes().to_vec();
        while !j.len().is_multiple_of(4) {
            j.push(b' ');
        }
        let mut b = bin.to_vec();
        while !b.len().is_multiple_of(4) {
            b.push(0);
        }
        let total = 12 + 8 + j.len() + 8 + b.len();
        let mut out = Vec::new();
        out.extend_from_slice(b"glTF");
        out.extend_from_slice(&2u32.to_le_bytes());
        out.extend_from_slice(&(total as u32).to_le_bytes());
        out.extend_from_slice(&(j.len() as u32).to_le_bytes());
        out.extend_from_slice(&CHUNK_JSON.to_le_bytes());
        out.extend_from_slice(&j);
        out.extend_from_slice(&(b.len() as u32).to_le_bytes());
        out.extend_from_slice(&CHUNK_BIN.to_le_bytes());
        out.extend_from_slice(&b);
        out
    }

    /// `from` must occur exactly once, or the mutation would silently not apply.
    fn mutate(json: &str, from: &str, to: &str) -> String {
        assert_eq!(json.matches(from).count(), 1, "anchor `{from}` not unique");
        json.replace(from, to)
    }

    fn close(a: [f32; 3], b: [f32; 3]) -> bool {
        (0..3).all(|i| (a[i] - b[i]).abs() < 1e-5)
    }

    #[test]
    fn a_hand_built_one_triangle_glb_reads_back_recentred() {
        let json = doc(r#"[{"name":"tri","mesh":0}]"#, "");
        let g = parse_glb(&glb(&json, &tri_bin())).unwrap();
        let m = g.first_mesh_node().unwrap();
        assert_eq!(m.name, "tri");
        assert_eq!(m.tri_count(), 1);
        assert_eq!(m.indices, [0, 1, 2]);
        // x 0..2, y 2..3, z 0..2 -> footprint centred, base at y = 0
        assert!(
            close(m.positions[0], [-1.0, 0.0, -1.0]),
            "{:?}",
            m.positions
        );
        assert!(close(m.positions[1], [1.0, 0.0, -1.0]));
        assert!(close(m.positions[2], [-1.0, 1.0, 1.0]));
        assert_eq!(m.normals[0], [0.0, 1.0, 0.0]);
        assert_eq!(m.uvs, [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]]);
        assert_eq!(m.material.base_color, [0.5, 0.25, 1.0, 1.0]);
        assert_eq!(m.material.texture, Some(GltfImage::Uri("tex/a.png".into())));
        assert_eq!(g.node("tri").unwrap(), m);
        assert_eq!(g.node_names(), ["tri"]);
    }

    #[test]
    fn a_two_node_gltf_applies_each_nodes_translation_rotation_and_scale() {
        let json = doc(
            r#"[{"name":"a","mesh":0,"translation":[10,0,0]},
                {"name":"b","mesh":0,"rotation":[0,0.70710678,0,0.70710678],"scale":[2,2,2]}]"#,
            r#","uri":"chess_set.bin""#,
        );
        let g = parse_gltf(&json, &tri_bin()).unwrap();
        // a translation moves the node but the re-centring puts it back
        let a = g.node("a").unwrap();
        assert!(close(a.positions[0], [-1.0, 0.0, -1.0]));
        // b: +90 degrees about Y maps (x, y, z) to (z, y, -x), then x2
        let b = g.node("b").unwrap();
        assert!(close(b.positions[0], [-2.0, 0.0, 2.0]), "{:?}", b.positions);
        assert!(close(b.positions[1], [-2.0, 0.0, -2.0]));
        assert!(close(b.positions[2], [2.0, 2.0, 2.0]));
        assert!(close(b.normals[0], [0.0, 1.0, 0.0]));
        assert_eq!(b.indices, [0, 1, 2], "a rotation keeps the winding");
    }

    #[test]
    fn a_parent_scale_composes_and_a_mirror_reverses_the_winding() {
        let json = doc(
            r#"[{"name":"p","scale":[2,2,2],"children":[1]},{"name":"c","mesh":0},
                {"name":"m","mesh":0,"scale":[-1,1,1]}]"#,
            r#","uri":"x.bin""#,
        );
        let g = parse_gltf(&json, &tri_bin()).unwrap();
        let c = g.node("c").unwrap();
        assert!(close(c.positions[1], [2.0, 0.0, -2.0]), "{:?}", c.positions);
        let m = g.node("m").unwrap();
        assert_eq!(m.indices, [0, 2, 1]);
    }

    #[test]
    fn base_colour_texture_may_live_inside_the_buffer() {
        let json = mutate(
            &doc(r#"[{"name":"tri","mesh":0}]"#, ""),
            r#"{"uri":"tex/a.png"}"#,
            r#"{"bufferView":3,"mimeType":"image/png"}"#,
        );
        let g = parse_glb(&glb(&json, &tri_bin())).unwrap();
        let img = g.first_mesh_node().unwrap().material.texture.unwrap();
        assert_eq!(g.image_bytes(&img).unwrap().len(), 6);
        assert!(matches!(&img, GltfImage::Embedded { mime: Some(m), .. } if m == "image/png"));
        assert_eq!(g.image_bytes(&GltfImage::Uri("x".into())), None);
    }

    #[test]
    fn a_glb_that_is_truncated_misnamed_or_inconsistent_is_refused() {
        let json = doc(r#"[{"name":"tri","mesh":0}]"#, "");
        let ok = glb(&json, &tri_bin());
        assert!(parse_glb(&ok).is_ok());
        assert_eq!(parse_glb(&ok[..8]).unwrap_err(), GltfError::Truncated);
        let cut = &ok[..ok.len() - 4];
        assert!(matches!(parse_glb(cut), Err(GltfError::Length { .. })));
        let mut bad = ok.clone();
        bad[0] = b'X';
        assert_eq!(parse_glb(&bad).unwrap_err(), GltfError::BadMagic);
        let mut v3 = ok.clone();
        v3[4] = 3;
        assert_eq!(parse_glb(&v3).unwrap_err(), GltfError::Version(3));
        // header length right, but a chunk claims more than is there
        let mut over = ok.clone();
        over[12] = 0xFF;
        assert_eq!(parse_glb(&over).unwrap_err(), GltfError::Truncated);
        // first chunk not JSON
        let mut order = ok.clone();
        order[16..20].copy_from_slice(&CHUNK_BIN.to_le_bytes());
        assert!(matches!(parse_glb(&order), Err(GltfError::Chunk(_))));
        // a GLB whose buffer has no BIN chunk
        let mut j = json.clone().into_bytes();
        while !j.len().is_multiple_of(4) {
            j.push(b' ');
        }
        let mut nobin = Vec::new();
        nobin.extend_from_slice(b"glTF");
        nobin.extend_from_slice(&2u32.to_le_bytes());
        nobin.extend_from_slice(&((20 + j.len()) as u32).to_le_bytes());
        nobin.extend_from_slice(&(j.len() as u32).to_le_bytes());
        nobin.extend_from_slice(&CHUNK_JSON.to_le_bytes());
        nobin.extend_from_slice(&j);
        assert!(matches!(parse_glb(&nobin), Err(GltfError::Buffers(_))));
    }

    #[test]
    fn json_errors_are_reported_not_guessed_through() {
        for bad in [
            r#"{"asset":{"version":"2.0"},}"#,
            r#"{"asset":{"version":"2.0"}} x"#,
            r#"{"a":1,"a":2}"#,
            r#"{"a":"\ud800"}"#,
            "[1,2",
        ] {
            assert!(
                matches!(parse_gltf(bad, &[]), Err(GltfError::Json { .. })),
                "{bad}"
            );
        }
        let deep = format!("{}{}", "[".repeat(200), "]".repeat(200));
        assert!(matches!(
            parse_gltf(&deep, &[]),
            Err(GltfError::Json { .. })
        ));
        let esc = parse_json(r#""aé😀\n""#).unwrap();
        assert_eq!(esc, Json::Str("aé😀\n".into()));
    }

    #[test]
    fn an_index_past_the_vertices_is_refused() {
        let json = doc(r#"[{"name":"tri","mesh":0}]"#, r#","uri":"x.bin""#);
        let mut bin = tri_bin();
        bin[100] = 3; // third index = 3, only three vertices
        assert_eq!(
            parse_gltf(&json, &bin).unwrap().node("tri").unwrap_err(),
            GltfError::IndexOutOfRange {
                index: 3,
                vertices: 3
            }
        );
    }

    #[test]
    fn unsupported_or_unsafe_documents_are_refused() {
        let base = doc(r#"[{"name":"tri","mesh":0}]"#, r#","uri":"x.bin""#);
        let bin = tri_bin();
        let read = |j: &str| parse_gltf(j, &bin).and_then(|g| g.node("tri"));
        assert!(read(&base).is_ok());

        // buffer overrun: the accessor claims more vertices than the view holds
        let over = mutate(
            &base,
            r#""count":3,"type":"VEC3"},
 {"bufferView":1"#,
            r#""count":4,"type":"VEC3"},
 {"bufferView":1"#,
        );
        assert!(matches!(read(&over), Err(GltfError::Overrun(_))));
        // a view that leaves the buffer
        let wide = mutate(&base, r#""byteLength":6}"#, r#""byteLength":600}"#);
        assert!(matches!(read(&wide), Err(GltfError::Overrun(_))));
        // declared buffer longer than the bytes given
        assert!(matches!(
            parse_gltf(
                &mutate(&base, r#""byteLength":104"#, r#""byteLength":105"#),
                &bin
            ),
            Err(GltfError::Overrun(_))
        ));
        // sparse accessor
        let sparse = mutate(
            &base,
            r#"{"bufferView":3,"componentType":5123"#,
            r#"{"sparse":{},"bufferView":3,"componentType":5123"#,
        );
        assert_eq!(read(&sparse).unwrap_err(), GltfError::Sparse);
        // 16-bit positions
        let short = mutate(
            &base,
            r#"{"bufferView":0,"componentType":5126"#,
            r#"{"bufferView":0,"componentType":5122"#,
        );
        assert_eq!(read(&short).unwrap_err(), GltfError::ComponentType(5122));
        // signed indices
        let signed = mutate(&base, r#""componentType":5123"#, r#""componentType":5122"#);
        assert_eq!(read(&signed).unwrap_err(), GltfError::ComponentType(5122));
        // normalised floats
        let norm = mutate(
            &base,
            r#"{"bufferView":2,"componentType":5126"#,
            r#"{"normalized":true,"bufferView":2,"componentType":5126"#,
        );
        assert_eq!(read(&norm).unwrap_err(), GltfError::Normalized);
        // wrong accessor type for POSITION
        let ty = mutate(
            &base,
            r#"{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}"#,
            r#"{"bufferView":0,"componentType":5126,"count":3,"type":"VEC2"}"#,
        );
        assert!(matches!(read(&ty), Err(GltfError::AccessorType(_))));
        // lines, not triangles
        let mode = mutate(&base, r#""indices":3,"#, r#""mode":1,"indices":3,"#);
        assert_eq!(read(&mode).unwrap_err(), GltfError::Mode(1));
        // no NORMAL
        let nonormal = mutate(&base, r#""NORMAL":1,"#, "");
        assert_eq!(
            read(&nonormal).unwrap_err(),
            GltfError::MissingAttribute("NORMAL")
        );
        // required extension
        let ext = mutate(
            &base,
            r#""scene":0,"#,
            r#""extensionsRequired":["KHR_draco_mesh_compression"],"scene":0,"#,
        );
        assert!(matches!(
            parse_gltf(&ext, &bin),
            Err(GltfError::Extension(_))
        ));
        // a data-URI buffer, and a second buffer
        let data = mutate(
            &base,
            r#""uri":"x.bin""#,
            r#""uri":"data:application/octet-stream;base64,AA==""#,
        );
        assert!(matches!(
            parse_gltf(&data, &bin),
            Err(GltfError::Buffers(_))
        ));
        let two = mutate(
            &base,
            r#""buffers":[{"#,
            r#""buffers":[{"byteLength":4,"uri":"y.bin"},{"#,
        );
        assert!(matches!(parse_gltf(&two, &bin), Err(GltfError::Buffers(_))));
        // only the first texture coordinate set is read
        let tc = mutate(
            &base,
            r#""baseColorTexture":{"index":0}"#,
            r#""baseColorTexture":{"index":0,"texCoord":1}"#,
        );
        assert!(matches!(read(&tc), Err(GltfError::Texture(_))));
        // a non-finite float in the binary
        let mut nan = bin.clone();
        nan[0..4].copy_from_slice(&f32::NAN.to_le_bytes());
        assert_eq!(
            parse_gltf(&base, &nan).unwrap().node("tri").unwrap_err(),
            GltfError::NonFinite
        );
        // a zero scale cannot be inverted
        let flat = doc(
            r#"[{"name":"tri","mesh":0,"scale":[0,1,1]}]"#,
            r#","uri":"x.bin""#,
        );
        assert_eq!(read(&flat).unwrap_err(), GltfError::Degenerate);
    }

    #[test]
    fn node_lookups_name_what_they_could_not_find() {
        let json = doc(
            r#"[{"name":"empty"},{"name":"tri","mesh":0}]"#,
            r#","uri":"x.bin""#,
        );
        let g = parse_gltf(&json, &tri_bin()).unwrap();
        assert_eq!(
            g.node("nope").unwrap_err(),
            GltfError::NodeNotFound("nope".into())
        );
        assert_eq!(
            g.node("empty").unwrap_err(),
            GltfError::NoMesh("empty".into())
        );
        assert_eq!(g.first_mesh_node().unwrap().name, "tri");
        let cyc = doc(
            r#"[{"name":"a","children":[1]},{"name":"b","children":[0],"mesh":0}]"#,
            r#","uri":"x.bin""#,
        );
        assert_eq!(
            parse_gltf(&cyc, &tri_bin()).unwrap_err(),
            GltfError::NodeGraph
        );
    }

    #[test]
    fn primitives_of_one_node_merge_and_must_agree() {
        let two = r#""meshes":[{"primitives":[{"attributes":{"POSITION":0,"NORMAL":1,"TEXCOORD_0":2},"indices":3,"material":0},{"attributes":{"POSITION":0,"NORMAL":1,"TEXCOORD_0":2},"indices":3,"material":0}]}]"#;
        let base = doc(r#"[{"name":"tri","mesh":0}]"#, r#","uri":"x.bin""#);
        let one = r#""meshes":[{"primitives":[{"attributes":{"POSITION":0,"NORMAL":1,"TEXCOORD_0":2},"indices":3,"material":0}]}]"#;
        let merged = mutate(&base, one, two);
        let m = parse_gltf(&merged, &tri_bin())
            .unwrap()
            .node("tri")
            .unwrap();
        assert_eq!((m.tri_count(), m.positions.len(), m.uvs.len()), (2, 6, 6));
        assert_eq!(m.indices, [0, 1, 2, 3, 4, 5], "second primitive is offset");
        let mixed = mutate(
            &merged,
            r#""indices":3,"material":0}]}]"#,
            r#""indices":3}]}]"#,
        );
        assert_eq!(
            parse_gltf(&mixed, &tri_bin())
                .unwrap()
                .node("tri")
                .unwrap_err(),
            GltfError::MixedPrimitives
        );
    }

    /// Real files, when a copy is at hand (never committed): set
    /// `A2UI_GLTF_CRYSTAL_DIR` (six `.glb` + `manifest.json`) and/or
    /// `A2UI_GLTF_POLYHAVEN_DIR` (`chess_set_1k.gltf` + `chess_set.bin`).
    /// Every material slot is read from its own place: the normal and occlusion
    /// maps sit on the material, the others under `pbrMetallicRoughness`.
    #[test]
    fn the_material_reads_normal_metal_rough_and_occlusion_maps() {
        let with = |mat: &str| {
            let base = doc(r#"[{"name":"tri","mesh":0}]"#, "");
            let old_mat = r#"[{"pbrMetallicRoughness":{"baseColorFactor":[0.5,0.25,1,1],"baseColorTexture":{"index":0}}}]"#;
            let old_tex = r#""textures":[{"source":0}],"images":[{"uri":"tex/a.png"}]"#;
            assert!(
                base.contains(old_mat) && base.contains(old_tex),
                "fixture moved"
            );
            let json = base.replace(old_mat, mat).replace(
                old_tex,
                r#""textures":[{"source":0},{"source":1},{"source":2}],
                "images":[{"uri":"diff.jpg"},{"uri":"arm.jpg"},{"uri":"nor.jpg"}]"#,
            );
            parse_glb(&glb(&json, &tri_bin())).unwrap().node("tri")
        };
        let mat = r#"[{"pbrMetallicRoughness":{"baseColorTexture":{"index":0},
            "metallicFactor":0.25,"roughnessFactor":0.5,"metallicRoughnessTexture":{"index":1}},
            "normalTexture":{"index":2,"scale":0.75},"occlusionTexture":{"index":1,"strength":0.5}}]"#;
        let m = with(mat).unwrap().material;
        let uri = |u: &str| Some(GltfImage::Uri(u.into()));
        assert_eq!(m.texture, uri("diff.jpg"));
        assert_eq!(m.metal_rough, uri("arm.jpg"));
        assert_eq!(m.normal, uri("nor.jpg"));
        assert_eq!(m.occlusion, uri("arm.jpg"));
        assert_eq!(m.base_color, [1.0; 4]);
        assert_eq!(
            (
                m.metallic,
                m.roughness,
                m.normal_scale,
                m.occlusion_strength
            ),
            (0.25, 0.5, 0.75, 0.5)
        );
        // absent slots keep glTF's defaults
        let plain = with(r#"[{"pbrMetallicRoughness":{"baseColorTexture":{"index":0}}}]"#)
            .unwrap()
            .material;
        assert_eq!((plain.metallic, plain.roughness), (1.0, 1.0));
        assert_eq!(
            (plain.normal, plain.metal_rough, plain.occlusion),
            (None, None, None)
        );
        // a factor outside [0, 1] and a map on TEXCOORD_1 are refused
        for bad in [
            mat.replace("0.25", "1.5"),
            mat.replace(r#""index":2,"scale""#, r#""index":2,"texCoord":1,"scale""#),
        ] {
            assert_ne!(bad, mat);
            assert!(with(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn real_sets_load_when_present() {
        if let Ok(dir) = std::env::var("A2UI_GLTF_CRYSTAL_DIR") {
            for (name, h) in [("pawn", 1.05), ("knight", 1.503), ("king", 1.9)] {
                let g = parse_glb(&std::fs::read(format!("{dir}/{name}.glb")).unwrap()).unwrap();
                let m = g.first_mesh_node().unwrap();
                assert_eq!(m.tri_count(), 10_000, "{name}");
                let (lo, hi) = m.bounds().unwrap();
                assert!(lo[1].abs() < 1e-6, "{name}: base at 0");
                if name != "king" {
                    assert!((hi[1] - h).abs() < 0.01, "{name}: {hi:?}");
                }
                assert!(m.material.texture.is_none());
                assert!(m.uvs.is_empty());
            }
        }
        if let Ok(dir) = std::env::var("A2UI_GLTF_POLYHAVEN_DIR") {
            let json = std::fs::read_to_string(format!("{dir}/chess_set_1k.gltf")).unwrap();
            let bin = std::fs::read(format!("{dir}/chess_set.bin")).unwrap();
            let g = parse_gltf(&json, &bin).unwrap();
            assert_eq!(g.node_names().len(), 33);
            // the accessor count of the rook's index list is 8928 -> 2976 triangles
            let rook = g.node("piece_rook_white_01").unwrap();
            assert_eq!(rook.tri_count(), 2976);
            assert_eq!(rook.positions.len(), 2016);
            assert_eq!(rook.uvs.len(), 2016);
            let (lo, hi) = rook.bounds().unwrap();
            assert!(
                lo[1].abs() < 1e-6 && (hi[1] - 0.0606).abs() < 1e-3,
                "{lo:?} {hi:?}"
            );
            let Some(GltfImage::Uri(u)) = &rook.material.texture else {
                panic!("expected a texture uri")
            };
            assert_eq!(u, "textures/chess_set_pieces_white_diff_1k.jpg");
            let black = g.node("piece_king_black").unwrap();
            assert!(matches!(&black.material.texture,
                Some(GltfImage::Uri(u)) if u == "textures/chess_set_pieces_black_diff_1k.jpg"));
            // normal and metallic-roughness (ARM) maps; the file declares no occlusion
            let m = &rook.material;
            assert_eq!(
                m.normal,
                Some(GltfImage::Uri(
                    "textures/chess_set_pieces_white_nor_gl_1k.jpg".into()
                ))
            );
            assert_eq!(
                m.metal_rough,
                Some(GltfImage::Uri(
                    "textures/chess_set_pieces_white_arm_1k.jpg".into()
                ))
            );
            assert_eq!((m.metallic, m.roughness, m.normal_scale), (0.0, 1.0, 1.0));
            assert_eq!(m.occlusion, None);
            // a bishop has two primitives of one material
            assert!(g.node("piece_bishop_white_01").unwrap().tri_count() > 100);
            assert!(g.node("piece_knight_white_01").unwrap().tri_count() > 100);
        }
    }
}
