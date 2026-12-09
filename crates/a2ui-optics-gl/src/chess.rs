//! The chess scene shared by the WebGL2 renderer and the page: three fixed
//! orthographic views, the 3-D square centres, their screen positions, picking
//! by lookup, the position bytes, and the piece materials.
//!
//! World units are squares. The board's top is `z = 0`; file `f` and rank `r`
//! (both `0..8`) put square `r·8 + f` (a1 = 0 … h8 = 63) at
//! `(f − 3.5, r − 3.5, 0)`. White sits at `−y`.
//!
//! Both views are deterministic: no orbit, no camera parameters. The shader is
//! fed [`Camera`] for the active view, so the pixels it draws and the cells
//! [`pick`] tests come from the same projection.

use a2ui_paint::optics::Medium;
use a2ui_solid::chess::{
    Blob, KNIGHT_BLEND, KNIGHT_HEAD, Kind, MAX_FOOTPRINT, MAX_PROFILE, profile,
};

/// The three views.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    /// Straight down (Draufsicht), a1 bottom-left as White sees it.
    Top,
    /// A fixed isometric view from White's a1 corner.
    Iso,
    /// Seitenansicht: from behind White, tilted down by [`SIDE_ELEVATION`]
    /// degrees. Files run left to right, rank 8 recedes to the top, the way
    /// most chess programs show the board.
    Side,
}

impl View {
    /// `"top"`, `"iso"` or `"side"`.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "top" => Some(Self::Top),
            "iso" => Some(Self::Iso),
            "side" => Some(Self::Side),
            _ => None,
        }
    }
}

/// An orthographic camera: screen-right, screen-up and forward (into the
/// scene) as unit vectors, and the window of screen-plane coordinates the
/// viewport shows (`[x_min, x_max, y_min, y_max]`, squares).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Camera {
    /// Screen right.
    pub right: [f32; 3],
    /// Screen up.
    pub up: [f32; 3],
    /// Viewing direction.
    pub fwd: [f32; 3],
    /// Visible window in the screen plane.
    pub window: [f32; 4],
}

const S2: f32 = std::f32::consts::FRAC_1_SQRT_2;
/// `1/√3`, `1/√6`, `2/√6`.
const I3: f32 = 0.577_350_26;
const I6: f32 = 0.408_248_3;

/// How much of a square a stood-up piece's height takes in [`View::Top`]
/// (the tallest piece, the king, fills this; the others keep their proportion).
pub const STAND_HEIGHT: f32 = 0.86;

impl View {
    /// Whether this view shows the pieces in profile. Seen straight down a
    /// lathed piece is a set of circles and the knight is hard to tell apart,
    /// so [`View::Top`] stands each piece up toward the camera, the way 2-D
    /// chess diagrams draw them.
    #[must_use]
    pub fn stands_pieces(self) -> bool {
        self == View::Top
    }
}

/// `(fit, base)` for a stood-up piece: the extra scale applied to a placed
/// mesh and how far below the square's centre its base sits, so the king
/// spans [`STAND_HEIGHT`] centred on the square.
#[must_use]
pub fn stand_fit() -> (f32, f32) {
    (
        STAND_HEIGHT / nominal_height(Kind::King),
        STAND_HEIGHT * 0.5,
    )
}

/// How far [`View::Side`] looks down, in degrees from the horizontal.
pub const SIDE_ELEVATION: f32 = 55.0;
/// `sin` and `cos` of [`SIDE_ELEVATION`].
const SIDE_SIN: f32 = 0.819_152_04;
const SIDE_COS: f32 = 0.573_576_4;

/// The fixed camera of `view`.
#[must_use]
pub fn camera(view: View) -> Camera {
    match view {
        View::Top => Camera {
            right: [1.0, 0.0, 0.0],
            up: [0.0, 1.0, 0.0],
            fwd: [0.0, 0.0, -1.0],
            window: [-4.5, 4.5, -4.5, 4.5],
        },
        // true isometric: looking along (1, 1, −1) from behind a1
        View::Iso => Camera {
            right: [S2, -S2, 0.0],
            up: [I6, I6, 2.0 * I6],
            fwd: [I3, I3, -I3],
            window: [-6.0, 6.0, -3.6, 4.8],
        },
        // from behind White (−y), looking toward +y and down
        View::Side => Camera {
            right: [1.0, 0.0, 0.0],
            up: [0.0, SIDE_SIN, SIDE_COS],
            fwd: [0.0, SIDE_COS, -SIDE_SIN],
            window: [-4.6, 4.6, -3.9, 4.6],
        },
    }
}

/// Viewport size in CSS or device pixels (whichever the caller picks; picks
/// and positions use the same unit).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Viewport {
    /// Width.
    pub w: f32,
    /// Height.
    pub h: f32,
}

impl Camera {
    /// Pixels per square for `vp` (the window fitted, aspect kept, centred).
    #[must_use]
    pub fn scale(&self, vp: Viewport) -> f32 {
        let [x0, x1, y0, y1] = self.window;
        (vp.w / (x1 - x0)).min(vp.h / (y1 - y0))
    }

    /// Screen position (px, y down) of world point `p`.
    #[must_use]
    pub fn project(&self, p: [f32; 3], vp: Viewport) -> (f32, f32) {
        let [x0, x1, y0, y1] = self.window;
        let k = self.scale(vp);
        let sx = dot(self.right, p) - (x0 + x1) * 0.5;
        let sy = dot(self.up, p) - (y0 + y1) * 0.5;
        (vp.w * 0.5 + sx * k, vp.h * 0.5 - sy * k)
    }
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// The 3-D centre of `square` (a1 = 0 … h8 = 63) on the board's top face.
#[must_use]
pub fn square_center(square: u8) -> [f32; 3] {
    let (f, r) = (f32::from(square % 8), f32::from(square / 8));
    [f - 3.5, r - 3.5, 0.0]
}

/// Screen position (px, y down) of `square`'s centre in `view`.
#[must_use]
pub fn square_screen_pos(view: View, square: u8, vp: Viewport) -> (f32, f32) {
    camera(view).project(square_center(square), vp)
}

/// The projected cell of `square`: its four corners on the board's top face,
/// in order around the square.
#[must_use]
pub fn square_cell(view: View, square: u8, vp: Viewport) -> [(f32, f32); 4] {
    let c = square_center(square);
    let cam = camera(view);
    [(-0.5, -0.5), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5)]
        .map(|(dx, dy)| cam.project([c[0] + dx, c[1] + dy, 0.0], vp))
}

/// The square whose projected cell contains `(x, y)` (px, y down), if any.
///
/// A lookup over the 64 cells, not a ray cast: in the isometric view a point on
/// a tall piece picks the square drawn beneath that point, not the piece's own
/// square.
#[must_use]
pub fn pick(view: View, x: f32, y: f32, vp: Viewport) -> Option<u8> {
    (0..64u8).find(|&s| inside(&square_cell(view, s, vp), (x, y)))
}

fn inside(q: &[(f32, f32); 4], p: (f32, f32)) -> bool {
    let mut pos = false;
    let mut neg = false;
    for i in 0..4 {
        let (a, b) = (q[i], q[(i + 1) % 4]);
        let c = (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0);
        pos |= c > 0.0;
        neg |= c < 0.0;
    }
    !(pos && neg)
}

/// A position: 64 bytes, a1 first. `0` is empty; otherwise the piece kind code
/// (`1..=6`, P N B R Q K) plus `8` for black.
pub type Board = [u8; 64];

/// Whether any piece on `board` is drawn by the ray-marched scene rather than
/// from a supplied mesh. `meshed` is indexed `[colour * 6 + kind - 1]`, non-zero
/// where that kind and colour has a mesh. With no such piece the scene shader
/// traces the board alone.
#[must_use]
pub fn traced_pieces(board: &Board, meshed: &[i32]) -> bool {
    board.iter().any(|&code| {
        let kind = usize::from(code & 7);
        kind != 0 && meshed.get(usize::from(code >= 8) * 6 + kind - 1) == Some(&0)
    })
}

/// The start position.
pub const START_FEN: &str = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1";

/// The placement field of a FEN (anything after the first space is ignored).
#[must_use]
pub fn parse_fen(fen: &str) -> Option<Board> {
    let placement = fen.split_whitespace().next()?;
    let ranks: Vec<&str> = placement.split('/').collect();
    if ranks.len() != 8 {
        return None;
    }
    let mut b = [0u8; 64];
    for (i, rank) in ranks.iter().enumerate() {
        let r = 7 - i;
        let mut f = 0usize;
        for ch in rank.chars() {
            if let Some(d) = ch.to_digit(10) {
                f += d as usize;
            } else {
                let code = match ch.to_ascii_lowercase() {
                    'p' => Kind::Pawn,
                    'n' => Kind::Knight,
                    'b' => Kind::Bishop,
                    'r' => Kind::Rook,
                    'q' => Kind::Queen,
                    'k' => Kind::King,
                    _ => return None,
                } as u8;
                if f >= 8 {
                    return None;
                }
                b[r * 8 + f] = code | if ch.is_ascii_lowercase() { 8 } else { 0 };
                f += 1;
            }
            if f > 8 {
                return None;
            }
        }
        if f != 8 {
            return None;
        }
    }
    Some(b)
}

/// A board from 64 bytes, rejecting any byte that is not a piece code.
#[must_use]
pub fn board_from_bytes(bytes: &[u8]) -> Option<Board> {
    let b: Board = bytes.try_into().ok()?;
    b.iter()
        .all(|&v| v == 0 || Kind::from_code(v & 7).is_some() && v < 16)
        .then_some(b)
}

/// The `move` action's arguments for two picks: `[from, to, promotion]`
/// (promotion 0 = none).
#[must_use]
pub fn move_args(from: u8, to: u8) -> [u8; 3] {
    [from, to, 0]
}

/// The selectable piece material.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Material {
    /// Polished metal: silver and gunmetal (conductor reflectance).
    Metal,
    /// Glass: clear and smoked (refraction, Fresnel, absorption).
    Glass,
    /// Polished stone: marble and onyx (diffuse plus specular).
    Stone,
    /// Supplied meshes as authored: their base colour (factor and texture) under
    /// simple lighting, with the board's reflection. Pieces still on the SDF
    /// fall back to the stone look.
    Model,
}

impl Material {
    /// `"metal"`, `"glass"` or `"stone"`.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "metal" => Some(Self::Metal),
            "glass" => Some(Self::Glass),
            "stone" => Some(Self::Stone),
            "model" => Some(Self::Model),
            _ => None,
        }
    }
}

/// What the shader needs for one side's pieces.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PieceMaterial {
    /// `0` conductor, `1` dielectric glass, `2` dielectric stone.
    pub mode: i32,
    /// Base colour: the conductor's F0, or the stone's albedo.
    pub color: [f32; 3],
    /// Normal-incidence reflectance of a dielectric.
    pub f0: f32,
    /// Index of refraction (glass).
    pub ior: f32,
    /// Beer–Lambert absorption per square of path (glass).
    pub absorb: [f32; 3],
}

/// Normal-incidence reflectance of index `n` against air, the same law as
/// `Surface::f0`.
#[must_use]
pub fn f0_of(n: f32) -> f32 {
    ((n - 1.0) / (n + 1.0)).powi(2)
}

/// The white and black piece materials of `m`.
#[must_use]
pub fn piece_materials(m: Material) -> [PieceMaterial; 2] {
    let glass = Medium::CROWN_GLASS.channel_iors(1.0)[1];
    let stone_ior = 1.486; // calcite (ordinary ray), polished marble
    let base = PieceMaterial {
        mode: 0,
        color: [0.0; 3],
        f0: 0.04,
        ior: 1.5,
        absorb: [0.0; 3],
    };
    match m {
        Material::Metal => [
            PieceMaterial {
                color: [0.972, 0.960, 0.915], // silver F0
                ..base
            },
            PieceMaterial {
                color: [0.30, 0.31, 0.33], // gunmetal
                ..base
            },
        ],
        Material::Glass => {
            let g = PieceMaterial {
                mode: 1,
                color: [1.0; 3],
                f0: f0_of(glass),
                ior: glass,
                absorb: [0.0; 3],
            };
            [
                PieceMaterial {
                    absorb: [0.02, 0.01, 0.02],
                    ..g
                },
                PieceMaterial {
                    absorb: [2.6, 2.7, 2.9],
                    ..g
                },
            ]
        }
        Material::Stone | Material::Model => {
            let s = PieceMaterial {
                mode: 2,
                f0: f0_of(stone_ior),
                ior: stone_ior,
                ..base
            };
            [
                PieceMaterial {
                    color: [0.86, 0.84, 0.80],
                    ..s
                },
                PieceMaterial {
                    color: [0.05, 0.05, 0.06],
                    ..s
                },
            ]
        }
    }
}

/// A point of a Y-up mesh (glTF) in the scene's Z-up axes: `(x, y, z) → (x, −z, y)`,
/// a rotation, so winding is kept.
#[must_use]
pub fn yup_to_zup(p: [f32; 3]) -> [f32; 3] {
    [p[0], -p[2], p[1]]
}

/// Bounds of a Y-up mesh in the scene's Z-up axes.
#[must_use]
pub fn yup_bounds_to_zup(bounds: ([f32; 3], [f32; 3])) -> ([f32; 3], [f32; 3]) {
    let (a, b) = (yup_to_zup(bounds.0), yup_to_zup(bounds.1));
    (
        [0, 1, 2].map(|i| a[i].min(b[i])),
        [0, 1, 2].map(|i| a[i].max(b[i])),
    )
}

/// The lathe profiles packed for the shader: `6 × MAX_PROFILE` points (padded
/// by repeating the last) and the point count of each kind.
#[must_use]
pub fn packed_profiles() -> (Vec<f32>, [i32; 6]) {
    let mut pts = Vec::with_capacity(6 * MAX_PROFILE * 2);
    let mut n = [0i32; 6];
    for (i, k) in Kind::ALL.iter().enumerate() {
        let p = profile(*k);
        n[i] = p.len() as i32;
        for j in 0..MAX_PROFILE {
            let q = p[j.min(p.len() - 1)];
            pts.extend_from_slice(&q);
        }
    }
    (pts, n)
}

/// The height of `kind` as the SDF solid stands, in squares (supplied meshes
/// are scaled to it, so a mixed set keeps its proportions).
#[must_use]
pub fn nominal_height(kind: Kind) -> f32 {
    let lathe = profile(kind).iter().map(|q| q[1]).fold(0.0, f32::max);
    if kind != Kind::Knight {
        return lathe;
    }
    KNIGHT_HEAD
        .iter()
        .map(|b| match *b {
            Blob::Capsule { a, b, r } => a[2].max(b[2]) + r,
            Blob::Ellipsoid { c, r } => c[2] + r[2],
        })
        .fold(lathe, f32::max)
}

/// How a supplied mesh is placed: subtract `origin` (its base centre, in its
/// own units), multiply by `scale` (to squares), then move to the square.
/// The mesh data itself is never changed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MeshPlacement {
    /// Base centre of the mesh's bounds, its own units.
    pub origin: [f32; 3],
    /// Its units to squares.
    pub scale: f32,
}

/// The placement of a mesh with `bounds` (its own units, Z up) as a `kind`:
/// unit height times [`nominal_height`], centred base on the board, and
/// shrunk if needed so its footprint stays within [`MAX_FOOTPRINT`] of the
/// square's centre. `None` for a mesh with no height.
#[must_use]
pub fn mesh_placement(kind: Kind, bounds: ([f32; 3], [f32; 3])) -> Option<MeshPlacement> {
    let (lo, hi) = bounds;
    let h = hi[2] - lo[2];
    if !(h > 0.0 && h.is_finite()) {
        return None;
    }
    let origin = [(lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5, lo[2]];
    let reach = ((hi[0] - lo[0]) * 0.5).hypot((hi[1] - lo[1]) * 0.5);
    let mut scale = nominal_height(kind) / h;
    if reach * scale > MAX_FOOTPRINT {
        scale = MAX_FOOTPRINT / reach;
    }
    Some(MeshPlacement { origin, scale })
}

/// [`mesh_placement`] for a Y-up mesh with `bounds` in its own axes. The placement
/// is expressed in the Z-up frame the shader converts the vertices into
/// (`origin` is subtracted after the conversion).
#[must_use]
pub fn mesh_placement_yup(kind: Kind, bounds: ([f32; 3], [f32; 3])) -> Option<MeshPlacement> {
    mesh_placement(kind, yup_bounds_to_zup(bounds))
}

/// The knight head packed for the shader: per blob `(a or centre, type)` and
/// `(b or semi-axes, radius)`, plus the blend width.
#[must_use]
pub fn packed_knight() -> ([[f32; 4]; 7], [[f32; 4]; 7], f32) {
    let mut a = [[0.0; 4]; 7];
    let mut b = [[0.0; 4]; 7];
    for (i, blob) in KNIGHT_HEAD.iter().enumerate() {
        (a[i], b[i]) = match *blob {
            Blob::Capsule { a: p, b: q, r } => ([p[0], p[1], p[2], 0.0], [q[0], q[1], q[2], r]),
            Blob::Ellipsoid { c, r } => ([c[0], c[1], c[2], 1.0], [r[0], r[1], r[2], 0.0]),
        };
    }
    (a, b, KNIGHT_BLEND)
}

/// How much GPU a WebGL renderer string suggests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum GpuTier {
    /// A discrete GPU, or a renderer string that does not say.
    Unknown = 0,
    /// An integrated GPU (Intel, phone GPUs): start at half resolution.
    Integrated = 1,
    /// A software rasterizer, which is also what a remote desktop session
    /// (Citrix, VMware, Hyper-V) without a virtual GPU gets: start at the lowest
    /// resolution without reflections, or not at all when the first draw would
    /// compile on the page's thread.
    Software = 2,
}

/// The [`GpuTier`] of a renderer string (`UNMASKED_RENDERER_WEBGL`, else
/// `RENDERER`), matched case-insensitively.
#[must_use]
pub fn gpu_tier(renderer: &str) -> GpuTier {
    const SOFTWARE: [&str; 11] = [
        "swiftshader",
        "llvmpipe",
        "softpipe",
        "software",
        "basic render",
        "citrix",
        "vmware",
        "svga",
        "virtualbox",
        "hyper-v",
        "parallels",
    ];
    const INTEGRATED: [&str; 5] = ["intel", "mali", "adreno", "powervr", "videocore"];
    let r = renderer.to_ascii_lowercase();
    if SOFTWARE.iter().any(|w| r.contains(w)) {
        GpuTier::Software
    } else if INTEGRATED.iter().any(|w| r.contains(w)) {
        GpuTier::Integrated
    } else {
        GpuTier::Unknown
    }
}

/// The lowest render scale the automatic level of detail goes to.
pub const LOD_MIN_SCALE: f32 = 0.25;
/// A frame slower than this (ms) lowers the scale.
pub const LOD_SLOW_MS: f32 = 50.0;
/// The frame time (ms) a new scale is chosen to meet.
pub const LOD_TARGET_MS: f32 = 30.0;

/// The render scale after a frame of `ms` at `scale`. The traced cost grows with
/// the pixel count, i.e. with `scale²`, so a slow frame jumps straight to the
/// scale predicted to meet [`LOD_TARGET_MS`] (at most halving it: the first frame
/// after a load also uploads meshes and textures), down to [`LOD_MIN_SCALE`]. A
/// fast frame climbs back the same way, by at most a quarter and never past
/// `ceiling`, only as far as the prediction stays within the target, so the two
/// directions cannot alternate. Scales are on a 0.05 grid. A frame between the
/// target and [`LOD_SLOW_MS`] keeps the scale.
#[must_use]
pub fn lod_scale(scale: f32, ms: f32, ceiling: f32) -> f32 {
    if ms.is_nan() || ms <= 0.0 || !scale.is_finite() {
        return scale;
    }
    let grid = |x: f32| (x * 20.0).floor() / 20.0;
    let k = (LOD_TARGET_MS / ms).sqrt();
    if ms > LOD_SLOW_MS {
        grid(scale * k.max(0.5)).max(LOD_MIN_SCALE).min(scale)
    } else if ms < LOD_TARGET_MS {
        grid(scale * k.min(1.25)).min(ceiling).max(scale)
    } else {
        scale
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renderer_strings_sort_into_tiers() {
        let cases = [
            (
                "ANGLE (Google, Vulkan 1.3.0 (SwiftShader Device (Subzero)), SwiftShader driver)",
                GpuTier::Software,
            ),
            (
                "ANGLE (Microsoft, Microsoft Basic Render Driver Direct3D11 vs_5_0 ps_5_0)",
                GpuTier::Software,
            ),
            ("llvmpipe (LLVM 15.0.7, 256 bits)", GpuTier::Software),
            (
                "ANGLE (VMware, Inc., VMware SVGA 3D Direct3D11 vs_5_0 ps_5_0)",
                GpuTier::Software,
            ),
            (
                "ANGLE (Intel, Intel(R) UHD Graphics 620 Direct3D11 vs_5_0 ps_5_0, D3D11)",
                GpuTier::Integrated,
            ),
            ("Mali-G78", GpuTier::Integrated),
            (
                "ANGLE (NVIDIA, NVIDIA GeForce RTX 3060 Direct3D11 vs_5_0 ps_5_0, D3D11)",
                GpuTier::Unknown,
            ),
            ("WebKit WebGL", GpuTier::Unknown),
        ];
        for (s, want) in cases {
            assert_eq!(gpu_tier(s), want, "{s}");
        }
    }

    #[test]
    fn a_slow_frame_jumps_to_the_predicted_scale_in_one_step() {
        // 4x the target at full scale: half the side is a quarter of the pixels
        assert_eq!(lod_scale(1.0, 120.0, 1.0), 0.5);
        // 1.5x the slow bound: sqrt(30/75) = 0.632 -> 0.6
        assert_eq!(lod_scale(1.0, 75.0, 1.0), 0.6);
        // never more than halved, never below the floor
        assert_eq!(lod_scale(1.0, 10_000.0, 1.0), 0.5);
        assert_eq!(lod_scale(0.3, 10_000.0, 1.0), LOD_MIN_SCALE);
        // already at the floor: stays
        assert_eq!(lod_scale(LOD_MIN_SCALE, 10_000.0, 1.0), LOD_MIN_SCALE);
    }

    #[test]
    fn frames_near_the_target_keep_the_scale() {
        for ms in [30.0, 40.0, 50.0] {
            assert_eq!(lod_scale(0.6, ms, 1.0), 0.6, "{ms}");
        }
        assert_eq!(lod_scale(0.6, 0.0, 1.0), 0.6);
        assert_eq!(lod_scale(0.6, f32::NAN, 1.0), 0.6);
    }

    #[test]
    fn a_fast_frame_climbs_back_but_not_past_the_ceiling() {
        // twice as fast as needed: up by the capped quarter
        assert_eq!(lod_scale(0.5, 7.5, 1.0), 0.6);
        assert_eq!(lod_scale(0.9, 1.0, 1.0), 1.0);
        assert_eq!(lod_scale(0.5, 1.0, 0.55), 0.55);
        // the step up is predicted to stay within the target, so it does not
        // trigger a step down: cost at the new scale = ms * (new/old)^2
        let (old, ms) = (0.5_f32, 20.0_f32);
        let new = lod_scale(old, ms, 1.0);
        assert!(new > old);
        assert!(ms * (new / old).powi(2) <= LOD_TARGET_MS);
    }

    const VP: Viewport = Viewport {
        w: 1200.0,
        h: 840.0,
    };

    #[test]
    fn all_64_positions_are_distinct_in_every_view() {
        for view in [View::Top, View::Iso, View::Side] {
            let pts: Vec<_> = (0..64).map(|s| square_screen_pos(view, s, VP)).collect();
            for i in 0..64 {
                for j in 0..i {
                    let d = (pts[i].0 - pts[j].0).hypot(pts[i].1 - pts[j].1);
                    assert!(d > 10.0, "{view:?}: {i} and {j} only {d} px apart");
                }
            }
        }
    }

    #[test]
    fn the_top_view_is_a_regular_grid_with_a1_bottom_left() {
        let vp = Viewport { w: 900.0, h: 900.0 };
        for s in 0..64u8 {
            let (x, y) = square_screen_pos(View::Top, s, vp);
            let (f, r) = (f32::from(s % 8), f32::from(s / 8));
            assert!((x - (100.0 + f * 100.0)).abs() < 1e-3, "{s}: x {x}");
            assert!((y - (800.0 - r * 100.0)).abs() < 1e-3, "{s}: y {y}");
        }
    }

    /// e1 and h8, computed by hand: `right = (1,−1,0)/√2`,
    /// `up = (1,1,2)/√6`, window centre `(0, 0.6)`, 100 px per square.
    #[test]
    fn iso_positions_are_the_projection_of_the_centres() {
        let (x, y) = square_screen_pos(View::Iso, 4, VP); // e1 at (0.5, −3.5, 0)
        assert!(
            (x - 882.843).abs() < 0.01 && (y - 602.474).abs() < 0.01,
            "{x} {y}"
        );
        let (x, y) = square_screen_pos(View::Iso, 63, VP); // h8 at (3.5, 3.5, 0)
        assert!(
            (x - 600.0).abs() < 0.01 && (y - 194.234).abs() < 0.01,
            "{x} {y}"
        );
        // a1 is the bottom corner, h8 the top
        let a1 = square_screen_pos(View::Iso, 0, VP);
        assert!((0..64).all(|s| square_screen_pos(View::Iso, s, VP).1 <= a1.1));
    }

    #[test]
    fn the_side_view_keeps_files_level_and_puts_rank_8_at_the_top() {
        let deg = SIDE_ELEVATION.to_radians();
        assert!((SIDE_SIN - deg.sin()).abs() < 1e-6 && (SIDE_COS - deg.cos()).abs() < 1e-6);
        let cam = camera(View::Side);
        assert!(dot(cam.up, cam.fwd).abs() < 1e-6 && dot(cam.right, cam.fwd).abs() < 1e-6);
        for r in 0..8u8 {
            let row: Vec<_> = (0..8)
                .map(|f| square_screen_pos(View::Side, r * 8 + f, VP))
                .collect();
            // a rank is one horizontal line, a-file on the left
            assert!(
                row.iter().all(|p| (p.1 - row[0].1).abs() < 1e-3),
                "rank {r}"
            );
            assert!(row.windows(2).all(|w| w[0].0 < w[1].0), "rank {r}");
        }
        // ranks climb the screen and get closer together than files are wide
        let y = |r: u8| square_screen_pos(View::Side, r * 8, VP).1;
        let dx = square_screen_pos(View::Side, 1, VP).0 - square_screen_pos(View::Side, 0, VP).0;
        for r in 0..7 {
            let dy = y(r) - y(r + 1);
            assert!(dy > 0.0 && dy < dx, "rank {r}: {dy} vs {dx}");
        }
        // a king-high point on h8 stays inside the window
        let top = cam.project([3.5, 3.5, 1.4], VP);
        assert!(top.1 > 0.0, "{top:?}");
    }

    #[test]
    fn only_the_top_view_stands_the_pieces_and_the_king_fits_its_square() {
        assert!(View::Top.stands_pieces());
        assert!(!View::Iso.stands_pieces() && !View::Side.stands_pieces());
        let (fit, base) = stand_fit();
        let king = nominal_height(Kind::King) * fit;
        assert!((king - STAND_HEIGHT).abs() < 1e-5 && king < 1.0, "{king}");
        assert!((base - king * 0.5).abs() < 1e-5);
        // every other piece is no taller than the king, so all stay in the square
        for k in [
            Kind::Pawn,
            Kind::Knight,
            Kind::Bishop,
            Kind::Rook,
            Kind::Queen,
        ] {
            assert!(nominal_height(k) * fit <= king + 1e-5, "{k:?}");
        }
    }

    #[test]
    fn the_scene_traces_pieces_only_when_one_has_no_mesh() {
        let b = parse_fen(START_FEN).unwrap();
        assert!(
            traced_pieces(&b, &[0; 12]),
            "no meshes: every piece is traced"
        );
        assert!(!traced_pieces(&b, &[1; 12]), "all meshed: the board alone");
        // only the black king lacks a mesh
        let mut m = [1; 12];
        m[6 + Kind::King as usize - 1] = 0;
        assert!(traced_pieces(&b, &m));
        // ...and with no black king on the board nothing is traced
        let bare = parse_fen("8/8/8/8/8/8/8/K7 w - - 0 1").unwrap();
        assert!(!traced_pieces(&bare, &m));
        assert!(!traced_pieces(&[0; 64], &[0; 12]), "empty board");
    }

    #[test]
    fn positions_are_deterministic() {
        for view in [View::Top, View::Iso, View::Side] {
            for s in 0..64 {
                let a = square_screen_pos(view, s, VP);
                let b = square_screen_pos(view, s, VP);
                assert_eq!(a.0.to_bits(), b.0.to_bits());
                assert_eq!(a.1.to_bits(), b.1.to_bits());
            }
        }
    }

    #[test]
    fn every_centre_picks_its_square_and_off_board_picks_nothing() {
        for view in [View::Top, View::Iso, View::Side] {
            for s in 0..64u8 {
                let (x, y) = square_screen_pos(view, s, VP);
                assert_eq!(pick(view, x, y, VP), Some(s), "{view:?}");
            }
            assert_eq!(pick(view, 2.0, 2.0, VP), None, "{view:?} corner");
            assert_eq!(pick(view, -50.0, 400.0, VP), None, "{view:?} outside");
        }
        // iso: just below a1's bottom corner is off the board
        let (x, y) = square_cell(View::Iso, 0, VP)[0];
        assert_eq!(pick(View::Iso, x, y + 3.0, VP), None);
    }

    #[test]
    fn the_start_fen_places_32_pieces() {
        let b = parse_fen(START_FEN).unwrap();
        assert_eq!(b.iter().filter(|v| **v != 0).count(), 32);
        assert_eq!(b[0], Kind::Rook as u8);
        assert_eq!(b[4], Kind::King as u8);
        assert_eq!(b[60], Kind::King as u8 | 8);
        assert_eq!(b[59], Kind::Queen as u8 | 8);
        assert_eq!(b[12], Kind::Pawn as u8);
        assert_eq!(board_from_bytes(&b), Some(b));
        assert_eq!(parse_fen("8/8/8/8/8/8/8/9"), None);
        assert_eq!(parse_fen("8/8/8/8/8/8/8"), None);
        assert_eq!(parse_fen("x7/8/8/8/8/8/8/8"), None);
        assert_eq!(board_from_bytes(&[7u8; 64]), None);
        assert_eq!(board_from_bytes(&[0u8; 63]), None);
    }

    #[test]
    fn metal_reflects_more_than_glass_and_stone_at_normal_incidence() {
        let metal = piece_materials(Material::Metal)[0].color[1];
        let glass = piece_materials(Material::Glass)[0].f0;
        let stone = piece_materials(Material::Stone)[0].f0;
        assert!(metal > 0.9 && glass < 0.05 && stone < 0.05);
        assert!((glass - f0_of(1.5168)).abs() < 1e-6);
        let [w, b] = piece_materials(Material::Glass);
        assert!(b.absorb[0] > 10.0 * w.absorb[0], "smoked absorbs");
        assert_eq!(move_args(12, 28), [12, 28, 0]);
    }

    #[test]
    fn y_up_meshes_stand_on_the_board_by_a_rotation() {
        assert_eq!(yup_to_zup([1.0, 2.0, 3.0]), [1.0, -3.0, 2.0]);
        // up stays up, and x × y = z is kept (a rotation, so winding survives)
        let (x, y, z) = (
            yup_to_zup([1.0, 0.0, 0.0]),
            yup_to_zup([0.0, 1.0, 0.0]),
            yup_to_zup([0.0, 0.0, 1.0]),
        );
        assert_eq!(y, [0.0, 0.0, 1.0], "glTF up is the board's up");
        let cross = [
            x[1] * y[2] - x[2] * y[1],
            x[2] * y[0] - x[0] * y[2],
            x[0] * y[1] - x[1] * y[0],
        ];
        assert_eq!(cross, z);
        // a 1.5-square-high knight, 0.7 wide, base on y = 0 and centred
        let b = ([-0.35, 0.0, -0.35], [0.36, 1.5, 0.35]);
        let pl = mesh_placement_yup(Kind::Knight, b).unwrap();
        assert!(
            pl.origin
                .iter()
                .zip([0.005, 0.0, 0.0])
                .all(|(a, b)| (a - b).abs() < 1e-6),
            "centre of the footprint, base at z = 0: {:?}",
            pl.origin
        );
        assert!((1.5 * pl.scale - nominal_height(Kind::Knight)).abs() < 1e-5);
    }

    #[test]
    fn model_is_a_material_and_falls_back_to_stone_for_the_sdf() {
        assert_eq!(Material::parse("model"), Some(Material::Model));
        assert_eq!(
            piece_materials(Material::Model),
            piece_materials(Material::Stone)
        );
    }

    #[test]
    fn a_supplied_mesh_is_placed_at_the_pieces_height_on_a_centred_base() {
        // a 30 mm tall pawn standing on z = 5, centred at (10, -2)
        let pl = mesh_placement(Kind::Pawn, ([4.0, -8.0, 5.0], [16.0, 4.0, 35.0])).unwrap();
        assert_eq!(pl.origin, [10.0, -2.0, 5.0]);
        assert!((30.0 * pl.scale - nominal_height(Kind::Pawn)).abs() < 1e-6);
        // too wide for its square: the footprint limit wins over the height
        let fat = mesh_placement(Kind::King, ([-50.0, -50.0, 0.0], [50.0, 50.0, 10.0])).unwrap();
        assert!((50.0f32.hypot(50.0) * fat.scale - MAX_FOOTPRINT).abs() < 1e-5);
        assert!(10.0 * fat.scale < nominal_height(Kind::King));
        assert_eq!(
            mesh_placement(Kind::Rook, ([0.0; 3], [1.0, 1.0, 0.0])),
            None
        );
        assert!(nominal_height(Kind::Knight) > nominal_height(Kind::Pawn));
        assert!(nominal_height(Kind::King) > nominal_height(Kind::Queen));
    }

    /// The shaders size their arrays from the Rust data and port the same
    /// distance laws.
    #[test]
    fn the_chess_shaders_carry_the_rust_geometry() {
        use crate::{CHESS_FRAGMENT, CHESS_MESH_FRAGMENT, CHESS_MESH_VERTEX};
        assert_eq!(MAX_PROFILE, 16);
        assert_eq!(KNIGHT_HEAD.len(), 7);
        for line in [
            "uniform vec2 u_prof[96];",
            "uniform vec4 u_blob_a[7];",
            "if (a.x == 0.0 && b.x == 0.0) continue;",
            "return b + (a - b) * h - k * h * (1.0 - h);",
            "return k1 == 0.0 ? -min(b.x, min(b.y, b.z)) : k0 * (k0 - 1.0) / k1;",
            "if ((code & 7) == 2 && code >= 8) q.xy = -q.xy;",
            "vec3 q = p - vec3(float(sq % 8) - 3.5, float(sq / 8) - 3.5, 0.0);",
        ] {
            assert!(CHESS_FRAGMENT.contains(line), "chess.frag lacks: {line}");
        }
        // the shader's Y-up conversion is the Rust one, and meshes are per colour
        assert!(CHESS_MESH_VERTEX.contains("vec3(v.x, -v.z, v.y)"));
        assert!(CHESS_FRAGMENT.contains("u_meshed[12]"));
        assert!(CHESS_FRAGMENT.contains("u_meshed[(code & 7) - 1 + (code >= 8 ? 6 : 0)]"));
        assert!(CHESS_MESH_FRAGMENT.contains("u_model == 1"));
        for src in [CHESS_FRAGMENT, CHESS_MESH_FRAGMENT, CHESS_MESH_VERTEX] {
            assert!(src.starts_with("#version 300 es"), "version first");
        }
        let (a, b, k) = packed_knight();
        assert_eq!(k, KNIGHT_BLEND);
        assert_eq!(a[2][3], 1.0, "the skull is an ellipsoid");
        assert_eq!(b[0][3], 0.15, "the neck's radius");
    }

    #[test]
    fn profiles_pack_for_the_shader() {
        let (pts, n) = packed_profiles();
        assert_eq!(pts.len(), 6 * MAX_PROFILE * 2);
        assert_eq!(n[0] as usize, profile(Kind::Pawn).len());
        assert_eq!(&pts[0..2], &[0.0, 0.0]);
    }
}
