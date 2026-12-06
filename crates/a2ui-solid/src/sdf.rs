//! The solid vocabulary and its signed-distance evaluation.
//!
//! # Why a distance field rather than a mesh-boolean kernel
//!
//! The obvious way to build CSG is to mesh each primitive and run boolean
//! operations on the triangles. That is also where CAD kernels earn their
//! reputation: mesh booleans are a well-known source of degenerate,
//! near-coplanar and self-intersecting failure cases, and getting them robust
//! is a multi-year project, not a POC.
//!
//! A signed-distance formulation removes that entire class of bug rather than
//! managing it. Union is `min`, intersection is `max`, difference is
//! `max(a, -b)` — arithmetic on a scalar field. There is no geometry to get
//! wrong because at this stage there is no geometry at all, only a function
//! `R³ → R` whose zero level set IS the surface. The triangles are produced
//! later, in one place ([`crate::mesh`]), by a method that is watertight by
//! construction.
//!
//! **The one honest caveat**, stated because it matters downstream: `min`/`max`
//! composition gives an exact *sign* everywhere but only a bound on the
//! *magnitude* near edges and fillets (the field becomes non-Euclidean — it
//! under-estimates distance in concave corners). The zero crossing — the only
//! thing meshing reads — is exact. Anything that wants true distance (shelling,
//! offsetting, sphere-tracing with large steps) must not assume this field is
//! metric.
//!
//! # Why these primitives
//!
//! The set is deliberately closed and small: it is the OpenSCAD/CSG core, which
//! is enough to express the overwhelming majority of printable mechanical parts
//! and is a vocabulary that does not need to be discovered empirically. It is
//! shaped to become an OGAR class vocabulary — each variant is a `classid` and
//! its parameters are facet rails — but this crate mints nothing and depends on
//! no OGAR type, so promoting it upstream later is a move, not a rewrite.

use crate::rail::Facet;

/// A point in model space, millimetres.
pub type Point = [f32; 3];

/// The closed solid vocabulary.
///
/// Closed on purpose (charter T1, one level down): a new shape is a new
/// *composition* of these, or a deliberate addition to the vocabulary with a
/// classid behind it — never an escape hatch that lets callers smuggle in
/// arbitrary geometry.
#[derive(Debug, Clone, PartialEq)]
pub enum Solid {
    /// Axis-aligned box centred on the origin, full extents in mm.
    Box {
        /// X extent.
        w: f32,
        /// Y extent.
        d: f32,
        /// Z extent.
        h: f32,
    },
    /// Z-axis cylinder centred on the origin.
    Cylinder {
        /// Radius.
        r: f32,
        /// Height.
        h: f32,
    },
    /// Sphere centred on the origin.
    Sphere {
        /// Radius.
        r: f32,
    },
    /// Everything in either operand.
    Union(Box<Solid>, Box<Solid>),
    /// The first operand with the second removed.
    Difference(Box<Solid>, Box<Solid>),
    /// Only what is in both operands.
    Intersection(Box<Solid>, Box<Solid>),
    /// Rigid translation of the inner solid.
    Translate {
        /// Offset in mm.
        by: Point,
        /// The solid being moved.
        inner: Box<Solid>,
    },
    /// Axis-aligned ellipsoid centred on the origin, semi-axes in mm.
    ///
    /// The field is the usual first-order bound (`k0·(k0−1)/k1`): exact sign,
    /// approximate magnitude. Not metric — see the module caveat.
    Ellipsoid {
        /// Semi-axes along x, y, z.
        r: Point,
    },
    /// The set of points within `r` of the segment `a`–`b` (exact).
    Capsule {
        /// One end of the core segment.
        a: Point,
        /// The other end.
        b: Point,
        /// Radius.
        r: f32,
    },
    /// A solid of revolution about the Z axis (a lathe).
    ///
    /// `profile` is an open polyline of `(radius, z)` points that starts and
    /// ends ON the axis (`radius == 0`); the axis closes it. The field is the
    /// exact Euclidean distance to the revolved surface: the axis segment is
    /// not a face (revolving it gives a line, not a surface), so it is left out
    /// of the distance and used only to close the profile for the inside test.
    Revolve {
        /// `(radius, z)` points, first and last on the axis.
        profile: Vec<[f32; 2]>,
    },
    /// Rotation of the inner solid by `angle` radians about a principal axis
    /// (right-handed).
    Rotate {
        /// The axis.
        axis: Axis,
        /// Angle in radians.
        angle: f32,
        /// The solid being turned.
        inner: Box<Solid>,
    },
    /// Uniform scale of the inner solid about the origin.
    Scale {
        /// The factor; must be positive.
        s: f32,
        /// The solid being scaled.
        inner: Box<Solid>,
    },
    /// Union with a fillet of width `k` where the operands meet (polynomial
    /// smooth minimum). The value lies in `[min(a,b) − k/4, min(a,b)]`, so the
    /// blend adds material and never removes it.
    SmoothUnion {
        /// Blend width in mm; `0` is a plain union.
        k: f32,
        /// First operand.
        a: Box<Solid>,
        /// Second operand.
        b: Box<Solid>,
    },
}

/// A principal axis, for [`Solid::Rotate`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Axis {
    /// The X axis.
    X,
    /// The Y axis.
    Y,
    /// The Z axis.
    Z,
}

impl Axis {
    /// Rotate `p` by `angle` radians about this axis.
    #[must_use]
    pub fn rotate(self, p: Point, angle: f32) -> Point {
        let (s, c) = angle.sin_cos();
        match self {
            Self::X => [p[0], c * p[1] - s * p[2], s * p[1] + c * p[2]],
            Self::Y => [c * p[0] + s * p[2], p[1], -s * p[0] + c * p[2]],
            Self::Z => [c * p[0] - s * p[1], s * p[0] + c * p[1], p[2]],
        }
    }
}

/// Polynomial smooth minimum of `a` and `b` with blend width `k`.
#[must_use]
pub fn smooth_min(a: f32, b: f32, k: f32) -> f32 {
    if k <= 0.0 {
        return a.min(b);
    }
    let h = (0.5 + 0.5 * (b - a) / k).clamp(0.0, 1.0);
    b + (a - b) * h - k * h * (1.0 - h)
}

/// Exact distance in the `(radius, z)` half-plane from `q` to a lathe profile
/// (see [`Solid::Revolve`]): negative inside.
#[must_use]
pub fn profile_distance(profile: &[[f32; 2]], q: [f32; 2]) -> f32 {
    let n = profile.len();
    if n < 2 {
        return f32::INFINITY;
    }
    let mut best = f32::INFINITY;
    let mut inside = false;
    for i in 0..n {
        let a = profile[i];
        let b = profile[(i + 1) % n];
        let on_axis = a[0] == 0.0 && b[0] == 0.0;
        if !on_axis {
            let e = [b[0] - a[0], b[1] - a[1]];
            let w = [q[0] - a[0], q[1] - a[1]];
            let ee = e[0] * e[0] + e[1] * e[1];
            let t = if ee > 0.0 {
                ((w[0] * e[0] + w[1] * e[1]) / ee).clamp(0.0, 1.0)
            } else {
                0.0
            };
            best = best.min(length2([w[0] - e[0] * t, w[1] - e[1] * t]));
            // even-odd crossing of the ray from `q` toward +radius
            if (a[1] > q[1]) != (b[1] > q[1]) {
                let r = a[0] + (q[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]);
                if r > q[0] {
                    inside = !inside;
                }
            }
        }
    }
    if inside { -best } else { best }
}

impl Solid {
    /// Signed distance from `p` to the surface: negative inside, positive
    /// outside, zero on it.
    #[must_use]
    pub fn distance(&self, p: Point) -> f32 {
        match self {
            Self::Box { w, d, h } => {
                // Exact box SDF: the outside term handles faces/edges/corners
                // uniformly, the inside term is the (negative) distance to the
                // nearest face.
                let q = [
                    p[0].abs() - w * 0.5,
                    p[1].abs() - d * 0.5,
                    p[2].abs() - h * 0.5,
                ];
                let outside = length([q[0].max(0.0), q[1].max(0.0), q[2].max(0.0)]);
                let inside = q[0].max(q[1]).max(q[2]).min(0.0);
                outside + inside
            }
            Self::Cylinder { r, h } => {
                let radial = (p[0] * p[0] + p[1] * p[1]).sqrt() - r;
                let axial = p[2].abs() - h * 0.5;
                let outside = length2([radial.max(0.0), axial.max(0.0)]);
                let inside = radial.max(axial).min(0.0);
                outside + inside
            }
            Self::Sphere { r } => length(p) - r,
            Self::Union(a, b) => a.distance(p).min(b.distance(p)),
            // Difference is `max(a, -b)`: inside A *and* outside B. Negating a
            // signed distance is exactly "the complement of that solid", which
            // is why subtraction needs no special case.
            Self::Difference(a, b) => a.distance(p).max(-b.distance(p)),
            Self::Intersection(a, b) => a.distance(p).max(b.distance(p)),
            Self::Translate { by, inner } => {
                inner.distance([p[0] - by[0], p[1] - by[1], p[2] - by[2]])
            }
            Self::Ellipsoid { r } => {
                let k0 = length([p[0] / r[0], p[1] / r[1], p[2] / r[2]]);
                let k1 = length([
                    p[0] / (r[0] * r[0]),
                    p[1] / (r[1] * r[1]),
                    p[2] / (r[2] * r[2]),
                ]);
                if k1 == 0.0 {
                    -r[0].min(r[1]).min(r[2])
                } else {
                    k0 * (k0 - 1.0) / k1
                }
            }
            Self::Capsule { a, b, r } => {
                let pa = [p[0] - a[0], p[1] - a[1], p[2] - a[2]];
                let ba = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
                let bb = dot(ba, ba);
                let t = if bb > 0.0 {
                    (dot(pa, ba) / bb).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                length([pa[0] - ba[0] * t, pa[1] - ba[1] * t, pa[2] - ba[2] * t]) - r
            }
            Self::Revolve { profile } => profile_distance(profile, [length2([p[0], p[1]]), p[2]]),
            Self::Rotate { axis, angle, inner } => inner.distance(axis.rotate(p, -angle)),
            Self::Scale { s, inner } => inner.distance([p[0] / s, p[1] / s, p[2] / s]) * s,
            Self::SmoothUnion { k, a, b } => smooth_min(a.distance(p), b.distance(p), *k),
        }
    }

    /// A conservative axis-aligned bound, in mm.
    ///
    /// Conservative on purpose, and asymmetrically so: for `Difference` it
    /// returns the *positive* operand's bound (removing material can only
    /// shrink the result) but for `Intersection` it returns the union of both
    /// rather than the tighter intersection-of-bounds. A bound that is too
    /// large costs meshing time; a bound that is too small silently truncates
    /// the model, and a part with a face missing is worse than a slow one.
    #[must_use]
    pub fn bounds(&self) -> (Point, Point) {
        match self {
            Self::Box { w, d, h } => {
                let half = [w * 0.5, d * 0.5, h * 0.5];
                ([-half[0], -half[1], -half[2]], half)
            }
            Self::Cylinder { r, h } => ([-r, -r, -h * 0.5], [*r, *r, h * 0.5]),
            Self::Sphere { r } => ([-r, -r, -r], [*r, *r, *r]),
            Self::Difference(a, _) => a.bounds(),
            Self::Union(a, b) | Self::Intersection(a, b) => {
                let (amin, amax) = a.bounds();
                let (bmin, bmax) = b.bounds();
                (
                    [
                        amin[0].min(bmin[0]),
                        amin[1].min(bmin[1]),
                        amin[2].min(bmin[2]),
                    ],
                    [
                        amax[0].max(bmax[0]),
                        amax[1].max(bmax[1]),
                        amax[2].max(bmax[2]),
                    ],
                )
            }
            Self::Translate { by, inner } => {
                let (lo, hi) = inner.bounds();
                (
                    [lo[0] + by[0], lo[1] + by[1], lo[2] + by[2]],
                    [hi[0] + by[0], hi[1] + by[1], hi[2] + by[2]],
                )
            }
            Self::Ellipsoid { r } => ([-r[0], -r[1], -r[2]], *r),
            Self::Capsule { a, b, r } => (
                [a[0].min(b[0]) - r, a[1].min(b[1]) - r, a[2].min(b[2]) - r],
                [a[0].max(b[0]) + r, a[1].max(b[1]) + r, a[2].max(b[2]) + r],
            ),
            Self::Revolve { profile } => {
                let rmax = profile.iter().map(|q| q[0].abs()).fold(0.0, f32::max);
                let zlo = profile.iter().map(|q| q[1]).fold(f32::INFINITY, f32::min);
                let zhi = profile
                    .iter()
                    .map(|q| q[1])
                    .fold(f32::NEG_INFINITY, f32::max);
                ([-rmax, -rmax, zlo], [rmax, rmax, zhi])
            }
            Self::Rotate { axis, angle, inner } => {
                // the box of the turned corners: conservative, never too small
                let (lo, hi) = inner.bounds();
                let mut out = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
                for c in 0..8 {
                    let q = [
                        if c & 1 == 0 { lo[0] } else { hi[0] },
                        if c & 2 == 0 { lo[1] } else { hi[1] },
                        if c & 4 == 0 { lo[2] } else { hi[2] },
                    ];
                    let r = axis.rotate(q, *angle);
                    for i in 0..3 {
                        out.0[i] = out.0[i].min(r[i]);
                        out.1[i] = out.1[i].max(r[i]);
                    }
                }
                out
            }
            Self::Scale { s, inner } => {
                let (lo, hi) = inner.bounds();
                (lo.map(|v| v * s), hi.map(|v| v * s))
            }
            Self::SmoothUnion { k, a, b } => {
                // the blend adds material wherever min(a, b) < k/4
                let pad = k.max(0.0) * 0.25;
                let (amin, amax) = a.bounds();
                let (bmin, bmax) = b.bounds();
                (
                    [0, 1, 2].map(|i| amin[i].min(bmin[i]) - pad),
                    [0, 1, 2].map(|i| amax[i].max(bmax[i]) + pad),
                )
            }
        }
    }
}

/// The POC's demonstration part: a plate with a centred through-bore.
///
/// Chosen because its volume has a closed form — `w·d·h − π·r²·h` — so the
/// mesher can be checked against arithmetic rather than against a previous run
/// of itself. A golden-mesh comparison would only prove the code still does
/// what it did last time, including if that was wrong.
///
/// Rails, in mask-position order: `0` width, `1` depth, `2` height,
/// `3` bore radius. Rails 4 and 5 are unused and read zero — reserved, not
/// reclaimed, exactly as the canon's zero-fallback ladder specifies.
#[must_use]
pub fn plate_with_bore(facet: &Facet) -> Solid {
    let (w, d, h, r) = (facet.mm(0), facet.mm(1), facet.mm(2), facet.mm(3));
    let plate = Solid::Box { w, d, h };
    if r <= 0.0 {
        return plate;
    }
    Solid::Difference(
        Box::new(plate),
        // The bore is made deliberately taller than the plate. A cylinder of
        // exactly `h` would leave the two solids' faces coplanar at both ends,
        // where the difference's zero set is degenerate and the mesher has to
        // resolve a tie it cannot resolve stably. Over-length cutters are the
        // standard CSG idiom for precisely this reason.
        Box::new(Solid::Cylinder { r, h: h + 2.0 }),
    )
}

/// The analytic volume of [`plate_with_bore`], mm³ — the mesher's oracle.
///
/// Returns `None` when the bore is not strictly inside the plate footprint,
/// because then the closed form above stops being the answer (the cylinder
/// would break the side wall and the removed volume is no longer a full disc).
/// Returning `None` rather than a wrong number is what keeps this usable as a
/// test oracle.
#[must_use]
pub fn plate_with_bore_volume(facet: &Facet) -> Option<f32> {
    let (w, d, h, r) = (facet.mm(0), facet.mm(1), facet.mm(2), facet.mm(3));
    if w <= 0.0 || d <= 0.0 || h <= 0.0 {
        return None;
    }
    if r <= 0.0 {
        return Some(w * d * h);
    }
    if r * 2.0 >= w.min(d) {
        return None;
    }
    Some(w * d * h - std::f32::consts::PI * r * r * h)
}

fn length(v: Point) -> f32 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

fn dot(a: Point, b: Point) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn length2(v: [f32; 2]) -> f32 {
    (v[0] * v[0] + v[1] * v[1]).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_box_reports_inside_outside_and_surface() {
        let b = Solid::Box {
            w: 20.0,
            d: 20.0,
            h: 10.0,
        };
        assert!(b.distance([0.0, 0.0, 0.0]) < 0.0, "centre is inside");
        assert!(b.distance([50.0, 0.0, 0.0]) > 0.0, "far away is outside");
        assert!(
            b.distance([10.0, 0.0, 0.0]).abs() < 1e-5,
            "the +x face is the surface"
        );
        // The inside term must report distance to the NEAREST face (5 mm in z),
        // not to the furthest — a bug that would be invisible on a cube.
        assert!(
            (b.distance([0.0, 0.0, 0.0]) + 5.0).abs() < 1e-5,
            "centre of a 20×20×10 plate is 5 mm from the nearest face"
        );
    }

    #[test]
    fn difference_removes_material_where_the_cutter_is() {
        let facet = Facet::from_mm([20.0, 20.0, 10.0, 5.0, 0.0, 0.0]);
        let s = plate_with_bore(&facet);
        assert!(
            s.distance([0.0, 0.0, 0.0]) > 0.0,
            "the bore axis must be OUTSIDE the solid — that is what a hole is"
        );
        assert!(
            s.distance([8.0, 0.0, 0.0]) < 0.0,
            "material remains between the bore wall and the plate edge"
        );
    }

    /// A zero-radius bore must yield the plain plate, not a degenerate
    /// difference — the branch exists so the surface stays sane at the bottom
    /// of the parameter range, which is exactly where an editor will drag it.
    #[test]
    fn a_zero_radius_bore_is_just_the_plate() {
        let facet = Facet::from_mm([20.0, 20.0, 10.0, 0.0, 0.0, 0.0]);
        assert_eq!(
            plate_with_bore(&facet),
            Solid::Box {
                w: 20.0,
                d: 20.0,
                h: 10.0
            }
        );
    }

    #[test]
    fn the_volume_oracle_refuses_when_its_closed_form_stops_applying() {
        // A bore wider than the plate is not "a plate with a big hole" — the
        // closed form would over-subtract. Refusing beats answering.
        let blown = Facet::from_mm([20.0, 20.0, 10.0, 12.0, 0.0, 0.0]);
        assert!(plate_with_bore_volume(&blown).is_none());

        let ok = Facet::from_mm([20.0, 20.0, 10.0, 5.0, 0.0, 0.0]);
        let v = plate_with_bore_volume(&ok).expect("a 5 mm bore fits a 20 mm plate");
        let expect = 20.0 * 20.0 * 10.0 - std::f32::consts::PI * 25.0 * 10.0;
        assert!((v - expect).abs() < 1e-2, "got {v}, want {expect}");
    }

    /// A rectangle profile revolved is a cylinder: same field, including on
    /// and near the axis, where a naive polygon distance would report the
    /// axis segment as a face.
    #[test]
    fn a_revolved_rectangle_is_a_cylinder() {
        let rev = Solid::Revolve {
            profile: vec![[0.0, -3.0], [2.0, -3.0], [2.0, 3.0], [0.0, 3.0]],
        };
        let cyl = Solid::Cylinder { r: 2.0, h: 6.0 };
        for x in -8..=8 {
            for z in -8..=8 {
                for y in [-1.3f32, 0.0, 0.7] {
                    let p = [x as f32 * 0.4, y, z as f32 * 0.45];
                    let (a, b) = (rev.distance(p), cyl.distance(p));
                    assert!((a - b).abs() < 1e-4, "at {p:?}: revolve {a}, cylinder {b}");
                }
            }
        }
        assert!(rev.distance([0.0, 0.0, 0.0]) < -1.9, "the axis is inside");
        let (lo, hi) = rev.bounds();
        assert_eq!((lo, hi), ([-2.0, -2.0, -3.0], [2.0, 2.0, 3.0]));
    }

    #[test]
    fn smooth_union_lies_between_the_blend_and_the_union() {
        let a = Solid::Sphere { r: 1.0 };
        let b = Solid::Translate {
            by: [1.6, 0.0, 0.0],
            inner: Box::new(Solid::Sphere { r: 1.0 }),
        };
        let k = 0.5;
        let su = Solid::SmoothUnion {
            k,
            a: Box::new(a.clone()),
            b: Box::new(b.clone()),
        };
        let mut blended = 0;
        for i in 0..40 {
            let p = [-1.5 + i as f32 * 0.1, 0.9, 0.1];
            let m = a.distance(p).min(b.distance(p));
            let v = su.distance(p);
            assert!(
                v <= m + 1e-6 && v >= m - k / 4.0 - 1e-6,
                "{p:?}: {v} vs {m}"
            );
            if v < m - 1e-3 {
                blended += 1;
            }
        }
        assert!(
            blended > 0,
            "the blend must actually add material somewhere"
        );
        // in the waist between the spheres the fillet fills a point the
        // plain union leaves outside
        let waist = [0.8, 0.75, 0.0];
        assert!(a.distance(waist).min(b.distance(waist)) > 0.0);
        assert!(su.distance(waist) < 0.0);
    }

    #[test]
    fn rotate_and_scale_move_the_surface() {
        let bar = Solid::Box {
            w: 4.0,
            d: 1.0,
            h: 1.0,
        };
        let turned = Solid::Rotate {
            axis: Axis::Z,
            angle: std::f32::consts::FRAC_PI_2,
            inner: Box::new(bar.clone()),
        };
        assert!(bar.distance([1.8, 0.0, 0.0]) < 0.0);
        assert!(turned.distance([1.8, 0.0, 0.0]) > 0.0);
        assert!(turned.distance([0.0, 1.8, 0.0]) < 0.0);
        let (lo, hi) = turned.bounds();
        assert!(lo[1] <= -2.0 + 1e-5 && hi[1] >= 2.0 - 1e-5, "{lo:?} {hi:?}");
        let big = Solid::Scale {
            s: 2.0,
            inner: Box::new(Solid::Sphere { r: 1.0 }),
        };
        assert!((big.distance([5.0, 0.0, 0.0]) - 3.0).abs() < 1e-5);
    }

    #[test]
    fn capsule_and_ellipsoid_report_inside_and_outside() {
        let c = Solid::Capsule {
            a: [0.0, 0.0, 0.0],
            b: [0.0, 0.0, 2.0],
            r: 0.5,
        };
        assert!((c.distance([1.0, 0.0, 1.0]) - 0.5).abs() < 1e-5);
        assert!((c.distance([0.0, 0.0, 3.0]) - 0.5).abs() < 1e-5);
        let e = Solid::Ellipsoid { r: [2.0, 1.0, 0.5] };
        assert!(e.distance([0.0, 0.0, 0.0]) < 0.0);
        assert!(e.distance([1.9, 0.0, 0.0]) < 0.0);
        assert!(e.distance([0.0, 1.1, 0.0]) > 0.0);
        assert!(e.distance([2.0, 0.0, 0.0]).abs() < 1e-5);
    }

    #[test]
    fn bounds_contain_the_surface() {
        let facet = Facet::from_mm([20.0, 20.0, 10.0, 5.0, 0.0, 0.0]);
        let (lo, hi) = plate_with_bore(&facet).bounds();
        assert!(lo[0] <= -10.0 && hi[0] >= 10.0);
        assert!(lo[2] <= -5.0 && hi[2] >= 5.0);
    }
}
