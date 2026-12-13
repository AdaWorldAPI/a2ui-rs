//! The spatial client: sealed node frames in, a [`SpatialScene`] out, picks
//! sealed back up as ordinal-addressed actions.
//!
//! This is the browser end of the spatial skin. A session's server renders
//! each node with `DesktopSession::render_node` (RBAC-projected, sealed down);
//! the client opens the frames with the session key, resolves every node's
//! fields through the same [`FieldviewClient`] codebook the fieldview client
//! uses, and projects them with [`a2ui_paint::spatial`]. A pick never leaves as
//! a handler: [`SpatialClient::seal_action`] builds the frame through the
//! scene, which refuses an ordinal the target does not expose, and seals it up
//! the client-to-server half of the session.
//!
//! # Snapshots
//!
//! A node frame cannot delete a node, so the server sends every node of a
//! revision as one snapshot: [`SpatialClient::begin`] starts a revision, and
//! the scene holds only the nodes received since. A captured chess piece is
//! simply absent from the next snapshot.

use a2ui_core::Frame;
use a2ui_paint::spatial::{SpatialBinding, SpatialNode, SpatialRefusal, SpatialScene};
use a2ui_server::{Direction, SealedTransport, TransportError};
use lance_graph_contract::class_view::ClassId;

use crate::{ClientClass, ClientError, FieldviewClient};

/// Why a frame was not applied or an action not sealed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpatialClientError {
    /// The sealed frame did not open (wrong key, tampered, replayed).
    Transport(TransportError),
    /// The opened frame was refused by the fieldview client.
    Client(ClientError),
    /// The scene refused the action.
    Spatial(SpatialRefusal),
}

impl core::fmt::Display for SpatialClientError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Transport(e) => write!(f, "sealed frame refused: {e:?}"),
            Self::Client(e) => write!(f, "{e}"),
            Self::Spatial(SpatialRefusal::UnknownNode) => {
                f.write_str("the node is not in the scene")
            }
            Self::Spatial(SpatialRefusal::NotPermitted(o)) => {
                write!(f, "the node does not expose action {o}")
            }
        }
    }
}

impl std::error::Error for SpatialClientError {}

/// One session's spatial view: the codebook, the received nodes of the current
/// revision and both halves of the sealed transport.
pub struct SpatialClient {
    client: FieldviewClient,
    down: SealedTransport,
    up: SealedTransport,
    root: [u8; 16],
    binding: SpatialBinding,
    revision: u64,
    keys: Vec<[u8; 16]>,
}

impl SpatialClient {
    /// A client for the session keyed `session_key`, whose scene hangs off
    /// node `root` and is placed by `binding`.
    #[must_use]
    pub fn new(session_key: [u8; 32], root: [u8; 16], binding: SpatialBinding) -> Self {
        Self {
            client: FieldviewClient::new(),
            down: SealedTransport::new(session_key, Direction::ServerToClient),
            up: SealedTransport::new(session_key, Direction::ClientToServer),
            root,
            binding,
            revision: 0,
            keys: Vec::new(),
        }
    }

    /// Register a class in the codebook (the session's codebook sync).
    pub fn register_class(&mut self, class_id: ClassId, class: ClientClass) {
        self.client.register_class(class_id, class);
    }

    /// Start the snapshot of `revision`: the scene forgets the nodes of the
    /// previous one.
    pub fn begin(&mut self, revision: u64) {
        self.revision = revision;
        self.keys.clear();
    }

    /// Open one sealed node frame and add its node to the current snapshot.
    ///
    /// # Errors
    ///
    /// [`SpatialClientError::Transport`] if the frame does not open;
    /// [`SpatialClientError::Client`] if it is not a node frame or its class is
    /// not in the codebook.
    pub fn apply(&mut self, sealed: &[u8]) -> Result<(), SpatialClientError> {
        let frame = self
            .down
            .open_frame(sealed)
            .map_err(SpatialClientError::Transport)?;
        let key = match &frame {
            Frame::NodeDelta(d) => d.key,
            Frame::ActionInvoke(_) => {
                return Err(SpatialClientError::Client(ClientError::NotANodeDelta));
            }
        };
        self.client
            .apply_node_delta(&frame.to_le_bytes())
            .map_err(SpatialClientError::Client)?;
        if key != self.root && !self.keys.contains(&key) {
            self.keys.push(key);
        }
        Ok(())
    }

    /// The scene of the current snapshot: every received node with a usable
    /// placement, and the root with the actions its class exposes.
    #[must_use]
    pub fn scene(&self) -> SpatialScene {
        let nodes: Vec<SpatialNode<'_>> = self
            .keys
            .iter()
            .filter_map(|key| {
                Some(SpatialNode {
                    key: *key,
                    parent: self.root,
                    fields: self.client.resolved_fields(key)?,
                    actions: self.client.resolved_actions(key)?,
                })
            })
            .collect();
        let scene = SpatialScene::from_nodes(&nodes, &self.binding, self.revision);
        match self.client.resolved_actions(&self.root) {
            Some(actions) => scene.with_root(self.root, actions),
            None => scene,
        }
    }

    /// The root node's key.
    #[must_use]
    pub fn root(&self) -> [u8; 16] {
        self.root
    }

    /// Seal action `ordinal` on node `key` with `args` for the server. The
    /// scene refuses it first when the node is not in the scene or does not
    /// expose the ordinal.
    ///
    /// # Errors
    ///
    /// [`SpatialClientError::Spatial`] on the scene's refusal;
    /// [`SpatialClientError::Transport`] if the send counter is exhausted.
    pub fn seal_action(
        &mut self,
        key: [u8; 16],
        ordinal: u32,
        args: Vec<u8>,
    ) -> Result<Vec<u8>, SpatialClientError> {
        let bytes = self
            .scene()
            .action_frame(key, ordinal, args)
            .map_err(SpatialClientError::Spatial)?;
        let frame = Frame::from_le_bytes(&bytes)
            .map_err(|e| SpatialClientError::Client(ClientError::Frame(e)))?;
        self.up
            .seal_frame(&frame)
            .map_err(SpatialClientError::Transport)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ClientField;
    use a2ui_server::{ActionSpec, DesktopSession, KdfParams, WideFieldMask};
    use lance_graph_contract::class_view::{ClassId as CvClassId, ClassView};
    use lance_graph_contract::ontology::{DisplayTemplate, FieldRef};

    const FAST: KdfParams = KdfParams {
        m_cost_kib: 32,
        t_cost: 1,
        p_cost: 1,
    };
    const BOARD: u16 = 0x0141;
    const PIECE: u16 = 0x0142;
    const BINDING: SpatialBinding = SpatialBinding {
        cell_rail: 0,
        cells: 8,
        geometry: 2,
        material: 3,
        visible: None,
    };

    /// The board has one field; a piece has its cell, geometry and material.
    struct View {
        board: Vec<FieldRef>,
        piece: Vec<FieldRef>,
    }

    impl View {
        fn new() -> Self {
            Self {
                board: vec![FieldRef::new("revision", "Revision")],
                piece: vec![
                    FieldRef::new("file", "File"),
                    FieldRef::new("rank", "Rank"),
                    FieldRef::new("role", "Role"),
                    FieldRef::new("colour", "Colour"),
                ],
            }
        }
    }

    impl ClassView for View {
        fn fields(&self, c: CvClassId) -> &[FieldRef] {
            if c == PIECE { &self.piece } else { &self.board }
        }
        fn template(&self, _c: CvClassId) -> DisplayTemplate {
            DisplayTemplate::Detail
        }
        fn dolce_category_id(&self, _c: CvClassId) -> u8 {
            0
        }
    }

    fn key(concept: u16, n: u8) -> [u8; 16] {
        let classid = u32::from(concept) << 16;
        let mut k = [0u8; 16];
        k[0..4].copy_from_slice(&classid.to_le_bytes());
        k[15] = n;
        k
    }

    fn server(mask: &[u8]) -> DesktopSession {
        let mut s = DesktopSession::establish(
            b"spatial",
            &[3; 16],
            WideFieldMask::from_positions(mask),
            (0x0140, 0x014F),
            &FAST,
            1,
        )
        .unwrap();
        s.register_class(BOARD, "board", vec![ActionSpec::new("move", "Move")]);
        s.register_class(PIECE, "piece", Vec::new());
        s
    }

    fn client(srv: &DesktopSession) -> SpatialClient {
        let mut c = SpatialClient::new(srv.session_key(), key(BOARD, 0), BINDING);
        c.register_class(
            BOARD,
            ClientClass {
                concept: "board".into(),
                title: "Board".into(),
                fields: vec![ClientField::new("Revision", "revision")],
                actions: vec!["Move".into()],
            },
        );
        c.register_class(
            PIECE,
            ClientClass {
                concept: "piece".into(),
                title: "Piece".into(),
                fields: ["File", "Rank", "Role", "Colour"]
                    .iter()
                    .map(|l| ClientField::new(*l, *l))
                    .collect(),
                actions: Vec::new(),
            },
        );
        c
    }

    /// Render the board and the given pieces `(n, file, rank, role, colour)`.
    fn snapshot(
        srv: &mut DesktopSession,
        view: &View,
        revision: u8,
        pieces: &[(u8, u8, u8, u8, u8)],
    ) -> Vec<Vec<u8>> {
        let mut frames = vec![
            srv.render_node(
                view,
                key(BOARD, 0),
                &[revision, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
                "Board",
                |_, b| b.to_string(),
            )
            .unwrap()
            .sealed,
        ];
        for &(n, f, r, role, colour) in pieces {
            let facet = [f, r, role, colour, 0, 0, 0, 0, 0, 0, 0, 0];
            frames.push(
                srv.render_node(view, key(PIECE, n), &facet, "Piece", |_, b| b.to_string())
                    .unwrap()
                    .sealed,
            );
        }
        frames
    }

    #[test]
    fn sealed_frames_become_a_scene_and_a_pick_goes_back_up() {
        let view = View::new();
        let mut srv = server(&[0, 1, 2, 3]);
        let mut c = client(&srv);
        c.begin(0);
        for f in snapshot(&mut srv, &view, 0, &[(1, 4, 1, 1, 0), (2, 6, 0, 2, 0)]) {
            c.apply(&f).unwrap();
        }
        let scene = c.scene();
        assert_eq!(scene.objects.len(), 2);
        let pawn = scene.at(12).next().expect("a piece on e2");
        assert_eq!(
            (pawn.geometry, pawn.material, pawn.parent),
            (1, 0, key(BOARD, 0))
        );
        assert_eq!(
            scene.root.as_ref().map(|r| r.actions.clone()),
            Some(vec![0])
        );

        // The pick leaves sealed, addressed to the root, and the server
        // resolves it to `move` with the same arguments.
        let sealed = c.seal_action(c.root(), 0, vec![12, 28, 0]).unwrap();
        let resolved = srv.receive_action(&sealed).unwrap();
        assert_eq!(
            (resolved.key, resolved.predicate.as_str(), resolved.args),
            (key(BOARD, 0), "move", vec![12, 28, 0])
        );
    }

    #[test]
    fn a_new_snapshot_drops_what_it_does_not_carry() {
        let view = View::new();
        let mut srv = server(&[0, 1, 2, 3]);
        let mut c = client(&srv);
        c.begin(0);
        for f in snapshot(&mut srv, &view, 0, &[(1, 4, 1, 1, 0), (2, 6, 0, 2, 0)]) {
            c.apply(&f).unwrap();
        }
        c.begin(1);
        for f in snapshot(&mut srv, &view, 1, &[(1, 4, 3, 1, 0)]) {
            c.apply(&f).unwrap();
        }
        let scene = c.scene();
        assert_eq!(scene.revision, 1);
        assert_eq!(
            scene.objects.len(),
            1,
            "the piece left out of the snapshot is gone"
        );
        assert_eq!(scene.objects[0].pick, 28);
    }

    #[test]
    fn a_projection_without_the_placement_places_nothing() {
        // A role that may not see the cell gets no placed pieces: RBAC on the
        // server decides what the client can draw.
        let view = View::new();
        let mut srv = server(&[0, 2, 3]);
        let mut c = client(&srv);
        c.begin(0);
        for f in snapshot(&mut srv, &view, 0, &[(1, 4, 1, 1, 0)]) {
            c.apply(&f).unwrap();
        }
        assert!(c.scene().objects.is_empty());
    }

    #[test]
    fn refusals_happen_before_anything_is_sealed() {
        let view = View::new();
        let mut srv = server(&[0, 1, 2, 3]);
        let mut c = client(&srv);
        c.begin(0);
        for f in snapshot(&mut srv, &view, 0, &[(1, 4, 1, 1, 0)]) {
            c.apply(&f).unwrap();
        }
        // An ordinal the root does not expose, and a piece, which exposes none.
        assert_eq!(
            c.seal_action(c.root(), 1, Vec::new()),
            Err(SpatialClientError::Spatial(SpatialRefusal::NotPermitted(1)))
        );
        assert_eq!(
            c.seal_action(key(PIECE, 1), 0, Vec::new()),
            Err(SpatialClientError::Spatial(SpatialRefusal::NotPermitted(0)))
        );
        // Nothing was sealed, so the next real action is the first frame the
        // server sees and opens.
        let sealed = c.seal_action(c.root(), 0, vec![1, 2, 0]).unwrap();
        assert!(srv.receive_action(&sealed).is_ok());
    }

    #[test]
    fn a_frame_from_another_session_does_not_open() {
        let view = View::new();
        let mut other = DesktopSession::establish(
            b"other",
            &[4; 16],
            WideFieldMask::from_positions(&[0]),
            (0x0140, 0x014F),
            &FAST,
            1,
        )
        .unwrap();
        other.register_class(BOARD, "board", vec![ActionSpec::new("move", "Move")]);
        let foreign = other
            .render_node(&view, key(BOARD, 0), &[0; 12], "Board", |_, b| {
                b.to_string()
            })
            .unwrap()
            .sealed;
        let srv = server(&[0, 1, 2, 3]);
        let mut c = client(&srv);
        assert!(matches!(
            c.apply(&foreign),
            Err(SpatialClientError::Transport(_))
        ));
    }
}

/// The browser handle to a [`SpatialClient`]. The page opens a session, hands
/// in the session key and the root's key, registers the classes, feeds each
/// snapshot's sealed frames in, reads the placed objects out and asks for the
/// sealed frame of a pick.
#[cfg(feature = "wasm")]
pub mod wasm {
    use super::{SpatialBinding, SpatialClient};
    use crate::{ClientClass, ClientField};
    use wasm_bindgen::prelude::*;

    /// Browser-facing handle to a [`SpatialClient`].
    #[wasm_bindgen]
    pub struct SpatialClientWasm {
        inner: SpatialClient,
    }

    fn array<const N: usize>(bytes: &[u8]) -> Result<[u8; N], JsError> {
        bytes
            .try_into()
            .map_err(|_| JsError::new(&format!("expected {N} bytes, got {}", bytes.len())))
    }

    #[wasm_bindgen]
    impl SpatialClientWasm {
        /// A client for the session keyed `session_key` (32 bytes), whose scene
        /// hangs off node `root` (16 bytes); the binding names the cell rail,
        /// the grid size and the geometry and material fields.
        ///
        /// # Errors
        ///
        /// A `JsError` when a key has the wrong length.
        #[wasm_bindgen(constructor)]
        pub fn new(
            session_key: &[u8],
            root: &[u8],
            cell_rail: u8,
            cells: u8,
            geometry: u8,
            material: u8,
        ) -> Result<SpatialClientWasm, JsError> {
            let binding = SpatialBinding {
                cell_rail,
                cells,
                geometry,
                material,
                visible: None,
            };
            Ok(Self {
                inner: SpatialClient::new(array(session_key)?, array(root)?, binding),
            })
        }

        /// Register a class: position-ordered field labels and predicates,
        /// ordinal-ordered action captions.
        pub fn register_class(
            &mut self,
            class_id: u16,
            concept: String,
            title: String,
            labels: Vec<String>,
            predicates: Vec<String>,
            actions: Vec<String>,
        ) {
            let fields = labels
                .into_iter()
                .zip(predicates)
                .map(|(l, p)| ClientField::new(l, p))
                .collect();
            self.inner.register_class(
                class_id,
                ClientClass {
                    concept,
                    title,
                    fields,
                    actions,
                },
            );
        }

        /// Start the snapshot of `revision`.
        pub fn begin(&mut self, revision: u32) {
            self.inner.begin(u64::from(revision));
        }

        /// Open and apply one sealed node frame.
        ///
        /// # Errors
        ///
        /// A `JsError` when the frame does not open or is refused.
        pub fn apply(&mut self, sealed: &[u8]) -> Result<(), JsError> {
            self.inner
                .apply(sealed)
                .map_err(|e| JsError::new(&e.to_string()))
        }

        /// The placed objects, four numbers each: picking id, geometry id,
        /// material id, visible (0 or 1).
        #[must_use]
        pub fn objects(&self) -> Vec<u32> {
            self.inner
                .scene()
                .objects
                .iter()
                .flat_map(|o| {
                    [
                        o.pick,
                        u32::from(o.geometry),
                        u32::from(o.material),
                        u32::from(o.visible),
                    ]
                })
                .collect()
        }

        /// The sealed frame invoking `ordinal` on the root with `args`.
        ///
        /// # Errors
        ///
        /// A `JsError` when the scene refuses the action.
        pub fn seal_root_action(
            &mut self,
            ordinal: u32,
            args: Vec<u8>,
        ) -> Result<Vec<u8>, JsError> {
            let root = self.inner.root();
            self.inner
                .seal_action(root, ordinal, args)
                .map_err(|e| JsError::new(&e.to_string()))
        }
    }
}
