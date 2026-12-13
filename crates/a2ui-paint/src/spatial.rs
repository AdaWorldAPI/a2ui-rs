//! The spatial skin: an addressed node realized as a placed 3-D object.
//!
//! [`Skin::Tile`](crate::Skin::Tile) reads a geographic coordinate out of a
//! surface's own fields. This module does the same one dimension up, for a
//! node that lives on a cell grid (a chess square is a DR64 ordinal): it reads
//! the cell from a facet rail, the geometry and material from two more
//! fields, and turns the node into a [`SpatialObject`] a 3-D renderer can draw
//! and pick.
//!
//! It is charter-T1 clean in the same way the tile skin is. There is no new
//! wire type and no new vocabulary: the input is the `&[FieldView]` /
//! `&[ActionRef]` surface every other skin reads, and geometry and material
//! are ids into the consumer's own tables, not a closed enum here. Behaviour
//! still travels by address (T2): a pick answers which object and cell were
//! hit, and the consumer turns picks into an ordinal-addressed
//! [`ActionInvoke`](a2ui_core::ActionInvoke). [`SpatialScene::action_frame`]
//! builds that frame and refuses locally an ordinal the target does not
//! expose; the server stays the authority.
//!
//! # What a spatial object carries
//!
//! The fields the Chess Studio plan names for the spatial adapter (stockfish-rs
//! `morpheus-chess-studio-v1.md` §9 D5): geometry id, material id, transform,
//! visibility, parent, picking id, permitted actions and revision.
//!
//! # Degenerate input is not placed
//!
//! A node whose cell, geometry or material field is missing, unreadable or off
//! the grid yields no object, rather than one stacked at the origin, which
//! would look like a rendering bug (the same rule as the tile skin).

use crate::facet_byte;
use ogar_render_askama::{ActionRef, FieldView};

/// Which fields of a node's surface carry its placement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpatialBinding {
    /// The `(u8:u8)` facet rail holding the cell: positions `cell_rail*2`
    /// (x, the column) and `cell_rail*2 + 1` (y, the row).
    pub cell_rail: u8,
    /// Cells per side of the square grid (8 for a chess board). Clamped to at
    /// least 1.
    pub cells: u8,
    /// The field holding the geometry id.
    pub geometry: u8,
    /// The field holding the material id.
    pub material: u8,
    /// The field holding visibility (`0` hidden, anything else shown). A node
    /// without this field, or a binding without one, is visible.
    pub visible: Option<u8>,
}

/// One addressed node to realize: its key, its parent's key (all zero for the
/// scene root) and its resolved surface.
#[derive(Debug, Clone, Copy)]
pub struct SpatialNode<'a> {
    /// The node's 16-byte canonical key.
    pub key: [u8; 16],
    /// The parent node's key; all zero when the node hangs off the root.
    pub parent: [u8; 16],
    /// The node's resolved fields.
    pub fields: &'a [FieldView],
    /// The actions the node exposes, by ordinal.
    pub actions: &'a [ActionRef],
}

/// A node realized as a placed object.
#[derive(Debug, Clone, PartialEq)]
pub struct SpatialObject {
    /// The node it realizes.
    pub key: [u8; 16],
    /// The parent node's key; all zero at the root.
    pub parent: [u8; 16],
    /// Geometry id, an index into the consumer's geometry table.
    pub geometry: u8,
    /// Material id, an index into the consumer's material table.
    pub material: u8,
    /// Row-major 3×4 affine transform in grid units: the cell centre, with the
    /// grid centred on the origin and its top face at `z = 0`.
    pub transform: [f32; 12],
    /// Whether the renderer draws it.
    pub visible: bool,
    /// The picking id: the cell ordinal `y·cells + x`. Every object on a cell
    /// shares it, so a pick names the cell; [`SpatialScene::at`] lists what
    /// stands there.
    pub pick: u32,
    /// The action ordinals the node exposes.
    pub actions: Vec<u32>,
    /// The revision of the projection this object came from.
    pub revision: u64,
}

impl SpatialObject {
    /// Whether the node exposes action `ordinal`.
    #[must_use]
    pub fn permits(&self, ordinal: u32) -> bool {
        self.actions.contains(&ordinal)
    }

    /// The translation part of [`SpatialObject::transform`].
    #[must_use]
    pub fn translation(&self) -> [f32; 3] {
        [self.transform[3], self.transform[7], self.transform[11]]
    }
}

/// Realize one node, or `None` when its surface carries no usable placement.
#[must_use]
pub fn project(
    node: &SpatialNode<'_>,
    binding: &SpatialBinding,
    revision: u64,
) -> Option<SpatialObject> {
    let cells = binding.cells.max(1);
    let x = facet_byte(node.fields, binding.cell_rail * 2)?;
    let y = facet_byte(node.fields, binding.cell_rail * 2 + 1)?;
    if x >= cells || y >= cells {
        return None;
    }
    let geometry = facet_byte(node.fields, binding.geometry)?;
    let material = facet_byte(node.fields, binding.material)?;
    let visible = binding
        .visible
        .and_then(|p| facet_byte(node.fields, p))
        .is_none_or(|v| v != 0);
    let half = f32::from(cells) / 2.0;
    let tx = f32::from(x) + 0.5 - half;
    let ty = f32::from(y) + 0.5 - half;
    Some(SpatialObject {
        key: node.key,
        parent: node.parent,
        geometry,
        material,
        transform: [1.0, 0.0, 0.0, tx, 0.0, 1.0, 0.0, ty, 0.0, 0.0, 1.0, 0.0],
        visible,
        pick: u32::from(y) * u32::from(cells) + u32::from(x),
        actions: node.actions.iter().map(|a| a.ordinal).collect(),
        revision,
    })
}

/// Why [`SpatialScene::action_frame`] built no frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpatialRefusal {
    /// No object in the scene has this key.
    UnknownNode,
    /// The node does not expose this action ordinal.
    NotPermitted(u32),
}

/// The node the scene's objects hang off (a board, an assembly) and the
/// actions it exposes. It has no placement of its own, but it can be the
/// target of an action: a chess move is invoked on the position, not on a
/// piece.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpatialRoot {
    /// The root node's key.
    pub key: [u8; 16],
    /// The action ordinals the root exposes.
    pub actions: Vec<u32>,
}

/// The realized objects of one projection revision.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SpatialScene {
    /// The projection revision every object carries.
    pub revision: u64,
    /// The root node, when the consumer names one.
    pub root: Option<SpatialRoot>,
    /// The placed objects, in node order. Nodes without a placement are absent.
    pub objects: Vec<SpatialObject>,
}

impl SpatialScene {
    /// Realize `nodes` under `binding`. Nodes without a usable placement are
    /// left out.
    #[must_use]
    pub fn from_nodes(nodes: &[SpatialNode<'_>], binding: &SpatialBinding, revision: u64) -> Self {
        Self {
            revision,
            root: None,
            objects: nodes
                .iter()
                .filter_map(|n| project(n, binding, revision))
                .collect(),
        }
    }

    /// The same scene with root node `key`, exposing `actions`.
    #[must_use]
    pub fn with_root(mut self, key: [u8; 16], actions: &[ActionRef]) -> Self {
        self.root = Some(SpatialRoot {
            key,
            actions: actions.iter().map(|a| a.ordinal).collect(),
        });
        self
    }

    /// The object realizing node `key`.
    #[must_use]
    pub fn object(&self, key: &[u8; 16]) -> Option<&SpatialObject> {
        self.objects.iter().find(|o| &o.key == key)
    }

    /// Everything placed on cell `pick`, in node order.
    pub fn at(&self, pick: u32) -> impl Iterator<Item = &SpatialObject> {
        self.objects.iter().filter(move |o| o.pick == pick)
    }

    /// The `ActionInvoke` up-frame LE bytes invoking `ordinal` on node `key`
    /// (a placed object or the root) with `args`. Refused when the node is not
    /// in the scene or does not expose the ordinal; the server checks again
    /// and stays the authority.
    pub fn action_frame(
        &self,
        key: [u8; 16],
        ordinal: u32,
        args: Vec<u8>,
    ) -> Result<Vec<u8>, SpatialRefusal> {
        let permitted = match (&self.root, self.object(&key)) {
            (_, Some(object)) => object.permits(ordinal),
            (Some(root), None) if root.key == key => root.actions.contains(&ordinal),
            _ => return Err(SpatialRefusal::UnknownNode),
        };
        if !permitted {
            return Err(SpatialRefusal::NotPermitted(ordinal));
        }
        Ok(a2ui_core::Frame::ActionInvoke(a2ui_core::ActionInvoke {
            key,
            action_ordinal: ordinal,
            args,
        })
        .to_le_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use a2ui_core::Frame;

    const BOARD: SpatialBinding = SpatialBinding {
        cell_rail: 0,
        cells: 8,
        geometry: 2,
        material: 3,
        visible: Some(4),
    };

    fn field(position: u8, value: &str) -> FieldView {
        FieldView {
            position,
            label: String::new(),
            predicate: String::new(),
            value: value.to_string(),
        }
    }

    fn piece(x: u8, y: u8, geometry: u8, material: u8) -> Vec<FieldView> {
        vec![
            field(0, &x.to_string()),
            field(1, &y.to_string()),
            field(2, &geometry.to_string()),
            field(3, &material.to_string()),
        ]
    }

    fn mv() -> Vec<ActionRef> {
        vec![ActionRef {
            ordinal: 0,
            label: "Move".to_string(),
        }]
    }

    fn node<'a>(key: u8, fields: &'a [FieldView], actions: &'a [ActionRef]) -> SpatialNode<'a> {
        SpatialNode {
            key: [key; 16],
            parent: [9; 16],
            fields,
            actions,
        }
    }

    #[test]
    fn a_node_is_placed_at_the_cell_its_rail_names() {
        // e2 is file 4, rank 1: cell 12, centre (0.5, -2.5) on a board centred
        // on the origin (the chess scene's own convention).
        let fields = piece(4, 1, 1, 0);
        let o = project(&node(1, &fields, &[]), &BOARD, 7).expect("placed");
        assert_eq!(o.pick, 12);
        assert_eq!(o.translation(), [0.5, -2.5, 0.0]);
        assert_eq!((o.geometry, o.material, o.revision), (1, 0, 7));
        assert_eq!(o.parent, [9; 16]);
        // The corners are reachable at both ends.
        let a1 = project(&node(2, &piece(0, 0, 1, 0), &[]), &BOARD, 0).unwrap();
        let h8 = project(&node(3, &piece(7, 7, 1, 0), &[]), &BOARD, 0).unwrap();
        assert_eq!((a1.pick, a1.translation()), (0, [-3.5, -3.5, 0.0]));
        assert_eq!((h8.pick, h8.translation()), (63, [3.5, 3.5, 0.0]));
    }

    #[test]
    fn a_node_without_a_usable_placement_is_not_placed() {
        // No cell, a cell off the grid, an unreadable byte, no geometry: none
        // of them is stacked at the origin.
        let no_cell = vec![field(2, "1"), field(3, "0")];
        let off_grid = piece(8, 0, 1, 0);
        let mut unreadable = piece(1, 1, 1, 0);
        unreadable[0].value = "e".to_string();
        let mut no_geometry = piece(1, 1, 1, 0);
        no_geometry.remove(2);
        for f in [&no_cell, &off_grid, &unreadable, &no_geometry] {
            assert!(project(&node(1, f, &[]), &BOARD, 0).is_none());
        }
        // and the scene leaves them out while keeping the placeable one
        let ok = piece(2, 3, 1, 0);
        let scene =
            SpatialScene::from_nodes(&[node(1, &no_cell, &[]), node(2, &ok, &[])], &BOARD, 0);
        assert_eq!(scene.objects.len(), 1);
        assert_eq!(scene.objects[0].key, [2; 16]);
    }

    #[test]
    fn visibility_is_read_and_defaults_to_shown() {
        let mut hidden = piece(1, 1, 1, 0);
        hidden.push(field(4, "0"));
        let mut shown = piece(1, 1, 1, 0);
        shown.push(field(4, "1"));
        let silent = piece(1, 1, 1, 0);
        assert!(!project(&node(1, &hidden, &[]), &BOARD, 0).unwrap().visible);
        assert!(project(&node(1, &shown, &[]), &BOARD, 0).unwrap().visible);
        assert!(project(&node(1, &silent, &[]), &BOARD, 0).unwrap().visible);
        // A binding without a visibility field ignores the field.
        let no_vis = SpatialBinding {
            visible: None,
            ..BOARD
        };
        assert!(project(&node(1, &hidden, &[]), &no_vis, 0).unwrap().visible);
    }

    #[test]
    fn a_pick_names_the_cell_and_lists_what_stands_on_it() {
        let square = piece(4, 1, 0, 2);
        let pawn = piece(4, 1, 1, 0);
        let other = piece(4, 3, 1, 0);
        let scene = SpatialScene::from_nodes(
            &[
                node(1, &square, &[]),
                node(2, &pawn, &[]),
                node(3, &other, &[]),
            ],
            &BOARD,
            0,
        );
        let keys: Vec<[u8; 16]> = scene.at(12).map(|o| o.key).collect();
        assert_eq!(keys, vec![[1; 16], [2; 16]]);
        assert_eq!(scene.at(28).count(), 1);
        assert_eq!(scene.at(0).count(), 0);
    }

    #[test]
    fn an_action_frame_is_built_only_for_an_exposed_ordinal() {
        let fields = piece(4, 1, 1, 0);
        let actions = mv();
        let scene = SpatialScene::from_nodes(&[node(1, &fields, &actions)], &BOARD, 0);
        let bytes = scene
            .action_frame([1; 16], 0, vec![12, 28, 0])
            .expect("exposed");
        let Frame::ActionInvoke(a) = Frame::from_le_bytes(&bytes).expect("frame") else {
            panic!("not an ActionInvoke");
        };
        assert_eq!(
            (a.key, a.action_ordinal, a.args),
            ([1; 16], 0, vec![12, 28, 0])
        );
        assert_eq!(
            scene.action_frame([1; 16], 1, Vec::new()),
            Err(SpatialRefusal::NotPermitted(1))
        );
        assert_eq!(
            scene.action_frame([5; 16], 0, Vec::new()),
            Err(SpatialRefusal::UnknownNode)
        );
        // The root is a target too, with its own actions.
        let rooted = SpatialScene::from_nodes(&[node(2, &fields, &[])], &BOARD, 0)
            .with_root([9; 16], &actions);
        assert!(rooted.action_frame([9; 16], 0, vec![12, 28, 0]).is_ok());
        assert_eq!(
            rooted.action_frame([9; 16], 1, Vec::new()),
            Err(SpatialRefusal::NotPermitted(1))
        );
        assert_eq!(
            rooted.action_frame([2; 16], 0, Vec::new()),
            Err(SpatialRefusal::NotPermitted(0))
        );
        // A node that exposes nothing permits nothing.
        let bare = SpatialScene::from_nodes(&[node(2, &fields, &[])], &BOARD, 0);
        assert_eq!(
            bare.action_frame([2; 16], 0, Vec::new()),
            Err(SpatialRefusal::NotPermitted(0))
        );
    }
}
