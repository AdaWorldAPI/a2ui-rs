//! The six Staunton-style chess pieces as solids.
//!
//! Units are **squares**: one board square is `1.0`, the piece stands on
//! `z = 0` and is centred on the Z axis. Every piece fits inside a cylinder of
//! radius [`MAX_FOOTPRINT`] about its axis, strictly inside its own square, so
//! a renderer may evaluate only the piece of the square a point lies over and
//! bound the step by the distance to the square's edge.
//!
//! Pawn, rook, bishop, queen and king are lathed ([`Solid::Revolve`]). The
//! knight is a lathed base with a sculpted head: capsules and ellipsoids joined
//! by [`Solid::SmoothUnion`], facing `+x` (a black knight is the same solid
//! turned half a turn about Z). The profiles and the head are data
//! ([`profile`], [`KNIGHT_HEAD`]) so a shader can be fed the same numbers the
//! CPU solid is built from.

use crate::sdf::{Axis, Point, Solid};

/// Largest distance of any piece's material from its axis, in squares.
pub const MAX_FOOTPRINT: f32 = 0.48;

/// A piece kind, numbered as the wire encodes it (`1..=6`, P N B R Q K).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Pawn.
    Pawn = 1,
    /// Knight.
    Knight = 2,
    /// Bishop.
    Bishop = 3,
    /// Rook.
    Rook = 4,
    /// Queen.
    Queen = 5,
    /// King.
    King = 6,
}

impl Kind {
    /// All six, in wire order.
    pub const ALL: [Kind; 6] = [
        Kind::Pawn,
        Kind::Knight,
        Kind::Bishop,
        Kind::Rook,
        Kind::Queen,
        Kind::King,
    ];

    /// The kind with wire code `c` (`1..=6`).
    #[must_use]
    pub fn from_code(c: u8) -> Option<Self> {
        Self::ALL.get(usize::from(c).wrapping_sub(1)).copied()
    }
}

const PAWN: &[[f32; 2]] = &[
    [0.0, 0.0],
    [0.32, 0.0],
    [0.32, 0.06],
    [0.26, 0.10],
    [0.21, 0.15],
    [0.13, 0.32],
    [0.11, 0.44],
    [0.18, 0.47],
    [0.10, 0.51],
    [0.15, 0.57],
    [0.155, 0.64],
    [0.11, 0.72],
    [0.0, 0.76],
];

const ROOK: &[[f32; 2]] = &[
    [0.0, 0.0],
    [0.34, 0.0],
    [0.34, 0.07],
    [0.28, 0.11],
    [0.22, 0.18],
    [0.19, 0.55],
    [0.25, 0.62],
    [0.26, 0.80],
    [0.18, 0.80],
    [0.18, 0.74],
    [0.0, 0.74],
];

const BISHOP: &[[f32; 2]] = &[
    [0.0, 0.0],
    [0.33, 0.0],
    [0.33, 0.07],
    [0.27, 0.11],
    [0.20, 0.18],
    [0.12, 0.52],
    [0.19, 0.56],
    [0.11, 0.60],
    [0.17, 0.72],
    [0.17, 0.82],
    [0.09, 0.96],
    [0.04, 1.01],
    [0.06, 1.06],
    [0.0, 1.11],
];

const QUEEN: &[[f32; 2]] = &[
    [0.0, 0.0],
    [0.36, 0.0],
    [0.36, 0.08],
    [0.29, 0.12],
    [0.21, 0.20],
    [0.13, 0.70],
    [0.22, 0.75],
    [0.14, 0.79],
    [0.20, 0.95],
    [0.24, 1.10],
    [0.13, 1.14],
    [0.08, 1.20],
    [0.07, 1.24],
    [0.0, 1.28],
];

const KING: &[[f32; 2]] = &[
    [0.0, 0.0],
    [0.37, 0.0],
    [0.37, 0.08],
    [0.30, 0.12],
    [0.22, 0.20],
    [0.14, 0.76],
    [0.23, 0.81],
    [0.15, 0.85],
    [0.21, 1.05],
    [0.18, 1.18],
    [0.06, 1.22],
    [0.04, 1.30],
    [0.09, 1.34],
    [0.04, 1.38],
    [0.04, 1.46],
    [0.0, 1.48],
];

/// The knight's lathed base (the head stands on it).
const KNIGHT_BASE: &[[f32; 2]] = &[
    [0.0, 0.0],
    [0.34, 0.0],
    [0.34, 0.07],
    [0.28, 0.11],
    [0.22, 0.18],
    [0.19, 0.30],
    [0.0, 0.34],
];

/// Most profile points of any piece (shader array size).
pub const MAX_PROFILE: usize = 16;

/// The lathe profile of `kind` (`(radius, z)`, first and last point on the
/// axis). For the knight this is its base only.
#[must_use]
pub fn profile(kind: Kind) -> &'static [[f32; 2]] {
    match kind {
        Kind::Pawn => PAWN,
        Kind::Knight => KNIGHT_BASE,
        Kind::Bishop => BISHOP,
        Kind::Rook => ROOK,
        Kind::Queen => QUEEN,
        Kind::King => KING,
    }
}

/// One primitive of the knight's sculpted head.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Blob {
    /// Segment `a`–`b` swept by radius `r`.
    Capsule {
        /// One end.
        a: Point,
        /// The other end.
        b: Point,
        /// Radius.
        r: f32,
    },
    /// Axis-aligned ellipsoid at `c` with semi-axes `r`.
    Ellipsoid {
        /// Centre.
        c: Point,
        /// Semi-axes.
        r: Point,
    },
}

impl Blob {
    /// The blob as a [`Solid`].
    #[must_use]
    pub fn solid(&self) -> Solid {
        match *self {
            Self::Capsule { a, b, r } => Solid::Capsule { a, b, r },
            Self::Ellipsoid { c, r } => Solid::Translate {
                by: c,
                inner: Box::new(Solid::Ellipsoid { r }),
            },
        }
    }
}

/// Fillet width joining the knight's head primitives to each other and to the base.
pub const KNIGHT_BLEND: f32 = 0.07;

/// The knight's head, facing `+x`: neck, mane, skull, sloping face, muzzle, two
/// ears. Joined in this order by smooth union onto the base.
pub const KNIGHT_HEAD: [Blob; 7] = [
    // neck, leaning back from the base
    Blob::Capsule {
        a: [-0.04, 0.0, 0.26],
        b: [0.0, 0.0, 0.74],
        r: 0.15,
    },
    // mane: a ridge down the back of the neck
    Blob::Capsule {
        a: [-0.16, 0.0, 0.36],
        b: [-0.10, 0.0, 0.84],
        r: 0.07,
    },
    // skull
    Blob::Ellipsoid {
        c: [0.02, 0.0, 0.86],
        r: [0.16, 0.12, 0.13],
    },
    // face, sloping forward and down
    Blob::Capsule {
        a: [0.04, 0.0, 0.84],
        b: [0.27, 0.0, 0.64],
        r: 0.105,
    },
    // muzzle
    Blob::Ellipsoid {
        c: [0.29, 0.0, 0.61],
        r: [0.10, 0.095, 0.085],
    },
    // ears
    Blob::Capsule {
        a: [-0.04, 0.055, 0.95],
        b: [-0.07, 0.05, 1.03],
        r: 0.035,
    },
    Blob::Capsule {
        a: [-0.04, -0.055, 0.95],
        b: [-0.07, -0.05, 1.03],
        r: 0.035,
    },
];

/// The solid of a white piece of `kind` (a knight faces `+x`).
#[must_use]
pub fn piece(kind: Kind) -> Solid {
    let base = Solid::Revolve {
        profile: profile(kind).to_vec(),
    };
    if kind != Kind::Knight {
        return base;
    }
    KNIGHT_HEAD
        .iter()
        .fold(base, |acc, blob| Solid::SmoothUnion {
            k: KNIGHT_BLEND,
            a: Box::new(acc),
            b: Box::new(blob.solid()),
        })
}

/// The solid of a piece of `kind`; a black knight faces `−x` (half a turn about Z).
#[must_use]
pub fn piece_for(kind: Kind, black: bool) -> Solid {
    let s = piece(kind);
    if black && kind == Kind::Knight {
        Solid::Rotate {
            axis: Axis::Z,
            angle: std::f32::consts::PI,
            inner: Box::new(s),
        }
    } else {
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::marching_tets;

    #[test]
    fn every_profile_starts_and_ends_on_the_axis_and_stands_on_the_board() {
        for k in Kind::ALL {
            let p = profile(k);
            assert!(p.len() >= 4 && p.len() <= MAX_PROFILE, "{k:?}");
            assert_eq!(p[0], [0.0, 0.0], "{k:?} starts at the foot on the axis");
            assert_eq!(p[p.len() - 1][0], 0.0, "{k:?} ends on the axis");
            assert!(p.iter().all(|q| q[0] >= 0.0 && q[1] >= 0.0), "{k:?}");
        }
    }

    #[test]
    fn every_piece_is_closed_and_fits_its_square() {
        for k in Kind::ALL {
            for black in [false, true] {
                let s = piece_for(k, black);
                let (lo, hi) = s.bounds();
                // the (conservative) bound reaches the board; nothing is below it
                assert!(lo[2] <= 0.0, "{k:?} foot {lo:?}");
                for (x, y) in [(0.0, 0.0), (0.2, 0.0), (0.0, -0.25)] {
                    assert!(s.distance([x, y, -0.01]) > 0.0, "{k:?} below the board");
                }
                for i in 0..2 {
                    assert!(
                        lo[i] >= -MAX_FOOTPRINT && hi[i] <= MAX_FOOTPRINT,
                        "{k:?} black={black} leaves its square: {lo:?} {hi:?}"
                    );
                }
                assert!(s.distance([0.0, 0.0, 0.05]) < 0.0, "{k:?} foot is solid");
                assert!(
                    s.distance([0.0, 0.0, hi[2] + 0.1]) > 0.0,
                    "{k:?} closed on top"
                );
                assert!(s.distance([0.6, 0.6, 0.3]) > 0.0, "{k:?} outside");
            }
        }
    }

    /// The knight's head is sculpted, not lathed: it is asymmetric front to
    /// back (the muzzle sticks out on `+x`), symmetric left to right, and the
    /// black knight faces the other way.
    #[test]
    fn the_knight_faces_sideways() {
        let w = piece(Kind::Knight);
        let muzzle = [0.33, 0.0, 0.61];
        assert!(w.distance(muzzle) < 0.0, "the muzzle is material");
        assert!(w.distance([-0.33, 0.0, 0.61]) > 0.0, "nothing behind");
        assert!((w.distance([0.2, 0.08, 0.7]) - w.distance([0.2, -0.08, 0.7])).abs() < 1e-5);
        assert!(w.distance([-0.065, 0.05, 1.02]) < 0.0, "an ear");
        let b = piece_for(Kind::Knight, true);
        assert!(b.distance([-0.33, 0.0, 0.61]) < 0.0);
        assert!(b.distance(muzzle) > 0.0);
    }

    #[test]
    fn every_piece_meshes_watertight() {
        let mut heights = Vec::new();
        for k in Kind::ALL {
            let s = piece(k);
            let m = marching_tets(&s, s.bounds(), 0.03);
            assert!(m.tri_count() > 200, "{k:?}: {} triangles", m.tri_count());
            assert!(
                m.is_watertight(),
                "{k:?}: {} non-manifold edges",
                m.non_manifold_edges()
            );
            assert!(m.volume() > 0.01, "{k:?} volume {}", m.volume());
            // the actual surface (not just the bound) stays inside the square
            let reach = m
                .verts
                .iter()
                .map(|v| v[0].abs().max(v[1].abs()))
                .fold(0.0, f32::max);
            assert!(reach < MAX_FOOTPRINT, "{k:?} reaches {reach}");
            heights.push(m.verts.iter().map(|v| v[2]).fold(0.0, f32::max));
        }
        // measured on the surface: pawn < knight < bishop < queen < king,
        // rook below bishop
        let h = |k: Kind| heights[k as usize - 1];
        assert!(h(Kind::Pawn) < h(Kind::Knight), "{heights:?}");
        assert!(h(Kind::Knight) < h(Kind::Bishop), "{heights:?}");
        assert!(h(Kind::Rook) < h(Kind::Bishop), "{heights:?}");
        assert!(h(Kind::Bishop) < h(Kind::Queen), "{heights:?}");
        assert!(h(Kind::Queen) < h(Kind::King), "{heights:?}");
    }

    #[test]
    fn kinds_round_trip_their_wire_code() {
        for k in Kind::ALL {
            assert_eq!(Kind::from_code(k as u8), Some(k));
        }
        assert_eq!(Kind::from_code(0), None);
        assert_eq!(Kind::from_code(7), None);
    }
}
