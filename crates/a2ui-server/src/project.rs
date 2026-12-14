//! RBAC by projection (charter C1.4) — the security headline of screen
//! addressing.
//!
//! **What leaves the server is `surface ∩ role` — an unauthorized field is
//! ABSENT from the wire, not hidden on the client.** A pixel stream cannot
//! make that guarantee; an address stream gets it for free, because the
//! projection happens HERE, before framing, exactly once.
//!
//! Both the class surface and the role capability are
//! [`WideFieldMask`](lance_graph_contract::class_view::WideFieldMask)s (the
//! wide-native mask the #205 correction mandated — surfaces past 64 fields are
//! covered). The projection is a plain [`WideFieldMask::intersect`].
//!
//! # Fail-closed (the sentinel ban)
//!
//! A missing or empty role mask is a **refusal**, never a full grant.
//! `WideFieldMask::full_for` is a *render* convenience (the "emit everything"
//! sentinel for an unmasked local render); it is FORBIDDEN as an RBAC fallback
//! (charter C1.4(c)). [`project_surface`] therefore refuses an empty role mask
//! rather than returning the surface unmodified.

use lance_graph_contract::class_view::WideFieldMask;

/// Why a projection was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RbacError {
    /// The role carries no field grants at all. Fail-closed: a missing role
    /// mask is a refusal, never a full grant (the sentinel ban — charter
    /// C1.4(c)). Establish a role with an explicit non-empty grant.
    NoRoleGrant,
    /// The role's grant and the class surface share no field — the role may
    /// see the class exist, but none of its fields. Distinct from
    /// [`RbacError::NoRoleGrant`] so a caller can tell "role unconfigured"
    /// from "role deliberately projects nothing here".
    EmptyProjection,
}

impl core::fmt::Display for RbacError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::NoRoleGrant => {
                f.write_str("role carries no field grant — refused (no full-grant fallback)")
            }
            Self::EmptyProjection => {
                f.write_str("role ∩ surface is empty — no field of this class is authorized")
            }
        }
    }
}

impl std::error::Error for RbacError {}

/// Project a class `surface` mask through a `role` capability mask — the RBAC
/// intersection that decides what may leave the server.
///
/// Returns `surface ∩ role`. **Fail-closed:**
///
/// - an EMPTY `role` mask is [`RbacError::NoRoleGrant`] (never the surface
///   unmodified — the sentinel ban);
/// - an intersection that is empty (role and surface disjoint) is
///   [`RbacError::EmptyProjection`].
///
/// The returned mask is what a [`NodeDelta`](a2ui_core::NodeDelta) carries;
/// the fields whose bits are clear are simply not in `values` — absent from
/// the wire.
///
/// # Errors
///
/// See [`RbacError`] — both arms are refusals.
pub fn project_surface(
    surface: &WideFieldMask,
    role: &WideFieldMask,
) -> Result<WideFieldMask, RbacError> {
    if role.is_empty() {
        // Fail-closed. A role with no grant NEVER falls back to the surface.
        return Err(RbacError::NoRoleGrant);
    }
    let projected = surface.intersect(role);
    if projected.is_empty() {
        return Err(RbacError::EmptyProjection);
    }
    Ok(projected)
}

/// A local read-only field projection refused before reaching its renderer.
///
/// This is a membrane helper, not a grant issuer or a frame protocol. The
/// caller must supply the current, authority-qualified field basis and the
/// permission mask for this *particular row* and basis.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalProjectionError {
    /// No registered field basis, or a basis outside the u8 position space.
    InvalidBasis(usize),
    /// Change or subscription mask refers outside the registered basis.
    OutsideBasis,
    /// The existing fail-closed RBAC projection refused.
    Rbac(RbacError),
    /// A selected value could not be resolved. Do not emit a partial update.
    ValueUnavailable(u8),
}

impl core::fmt::Display for LocalProjectionError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::InvalidBasis(n) => write!(f, "invalid registered field basis: {n} fields"),
            Self::OutsideBasis => f.write_str("change or interest lies outside the field basis"),
            Self::Rbac(e) => write!(f, "local field projection refused: {e}"),
            Self::ValueUnavailable(pos) => write!(f, "selected field {pos} has no resolved value"),
        }
    }
}

impl std::error::Error for LocalProjectionError {}

/// Resolve just the changed, interested and permitted fields of ONE row into
/// the existing OGAR fieldview render rows, with no sealed transport session.
///
/// `basis` is the exact ordered field basis of the admitted class revision
/// (e.g. DT64's resolved fields); `changed` is for this row, not the union of
/// a batch's changes. `permitted` must come from the caller's current class,
/// row and field authorization over that same basis. It is not a request mask.
/// A denied row must supply no grant. This helper neither authenticates the
/// caller nor resolves the row, schema, or currency of an authorization.
///
/// Values are resolved only AFTER projecting the masks. The formatter can
/// read wide typed values from the owner, e.g. a u32 or a slab-backed value;
/// the resulting text is the existing render-boundary `FieldView`, not a new
/// value representation, registry, cache, or wire format. No actions are
/// emitted. The remote facet-backed NodeDelta path is unchanged.
///
/// An empty successful result means no changed visible fields. A refusal or
/// a change of authorization/basis requires the caller to invalidate any
/// prior surface, not retain it as an authorized delta. Clearing/removing a
/// displayed value is not encoded by this helper; reproject the surface on
/// a membership/presence change until an admitted removal path exists.
///
/// # Errors
/// Invalid or out-of-basis inputs, absent/disjoint permission grants, or a
/// missing selected value. A failure returns no partial field list.
pub fn project_local_fields(
    basis: &[lance_graph_contract::ontology::FieldRef],
    changed: &WideFieldMask,
    interest: &WideFieldMask,
    permitted: &WideFieldMask,
    mut read: impl FnMut(u8) -> Option<String>,
) -> Result<Vec<ogar_render_askama::FieldView>, LocalProjectionError> {
    use ogar_render_askama::FieldView;

    if basis.is_empty() || basis.len() > 256 {
        return Err(LocalProjectionError::InvalidBasis(basis.len()));
    }
    let surface = WideFieldMask::full_for(basis.len());
    if !changed.is_subset_of(&surface) || !interest.is_subset_of(&surface) {
        return Err(LocalProjectionError::OutsideBasis);
    }

    // Authorization is evaluated against the registered surface, NOT against
    // the changed mask. No change is a successful empty delta, not a denial.
    let allowed = project_surface(&surface, permitted).map_err(LocalProjectionError::Rbac)?;
    let selected = allowed.intersect(changed).intersect(interest);
    let mut fields = Vec::with_capacity(selected.count() as usize);
    for (i, field) in basis.iter().enumerate() {
        let position = i as u8; // basis width was checked above
        if selected.has(position) {
            let value = read(position).ok_or(LocalProjectionError::ValueUnavailable(position))?;
            fields.push(FieldView {
                position,
                label: field.label.clone(),
                predicate: field.predicate_iri.clone(),
                value,
            });
        }
    }
    Ok(fields)
}

/// The u64 mask words a [`WideFieldMask`] carries — the wire form a
/// [`NodeDelta.mask_words`](a2ui_core::NodeDelta::mask_words) needs.
///
/// `WideFieldMask` exposes only `has`/`max_fields`/`count` publicly (no chunk
/// accessor), so this reconstructs the word vector from the public `has` over
/// the mask's capacity, then trims trailing all-zero words (canonical form —
/// matching `mask_positions`' expectation on the wire). Positions are `u8`
/// (≤ 255), so the scan is bounded at 256 bits regardless of the class.
#[must_use]
pub fn mask_to_words(mask: &WideFieldMask) -> Vec<u64> {
    // Positions are u8 → at most 256 bit positions (4 u64 words).
    let mut words = vec![0u64; 4];
    for p in 0u16..=255 {
        let pb = p as u8;
        if mask.has(pb) {
            words[(pb / 64) as usize] |= 1u64 << (pb % 64);
        }
    }
    while words.len() > 1 && *words.last().expect("non-empty") == 0 {
        words.pop();
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;

    fn basis(n: usize) -> Vec<lance_graph_contract::ontology::FieldRef> {
        (0..n)
            .map(|i| {
                lance_graph_contract::ontology::FieldRef::new(format!("f{i}"), format!("F{i}"))
            })
            .collect()
    }

    #[test]
    fn local_wide_values_are_read_only_after_permission_and_interest() {
        let basis = basis(134);
        let changed = WideFieldMask::from_positions(&[0, 1, 133]);
        let interest = WideFieldMask::from_positions(&[1, 133]);
        let permitted = WideFieldMask::from_positions(&[0, 133]);
        let mut reads = Vec::new();
        let fields = project_local_fields(&basis, &changed, &interest, &permitted, |pos| {
            reads.push(pos);
            Some(u32::MAX.to_string())
        })
        .unwrap();
        assert_eq!(reads, vec![133]);
        assert_eq!(fields.len(), 1);
        assert_eq!(fields[0].position, 133);
        assert_eq!(fields[0].value, "4294967295");
        assert_eq!(fields[0].predicate, "f133");
    }

    #[test]
    fn local_row_correspondence_does_not_cross_product_changes() {
        let basis = basis(2);
        let both = WideFieldMask::full_for(basis.len());
        let a = project_local_fields(
            &basis,
            &WideFieldMask::from_positions(&[0]),
            &both,
            &both,
            |pos| Some(format!("A{pos}")),
        )
        .unwrap();
        let b = project_local_fields(
            &basis,
            &WideFieldMask::from_positions(&[1]),
            &both,
            &both,
            |pos| Some(format!("B{pos}")),
        )
        .unwrap();
        assert_eq!(a.len(), 1);
        assert_eq!((a[0].position, a[0].value.as_str()), (0, "A0"));
        assert_eq!(b.len(), 1);
        assert_eq!((b[0].position, b[0].value.as_str()), (1, "B1"));
    }

    #[test]
    fn local_no_change_is_silent_but_no_grant_is_refused() {
        let basis = basis(2);
        let both = WideFieldMask::full_for(basis.len());
        let no = WideFieldMask::EMPTY;
        assert!(
            project_local_fields(&basis, &no, &both, &both, |_| {
                panic!("unchanged fields must not be read")
            })
            .unwrap()
            .is_empty()
        );
        assert_eq!(
            project_local_fields(&basis, &both, &both, &no, |_| {
                panic!("unauthorized fields must not be read")
            }),
            Err(LocalProjectionError::Rbac(RbacError::NoRoleGrant))
        );
        assert_eq!(
            project_local_fields(
                &basis,
                &both,
                &both,
                &WideFieldMask::from_positions(&[9]),
                |_| panic!("disjoint grant must not read values"),
            ),
            Err(LocalProjectionError::Rbac(RbacError::EmptyProjection))
        );
    }

    #[test]
    fn local_invalid_basis_and_missing_selected_value_refuse() {
        let basis = basis(2);
        let both = WideFieldMask::full_for(basis.len());
        assert_eq!(
            project_local_fields(
                &basis,
                &WideFieldMask::from_positions(&[2]),
                &both,
                &both,
                |_| panic!("bad position must not read values"),
            ),
            Err(LocalProjectionError::OutsideBasis)
        );
        assert_eq!(
            project_local_fields(&basis, &both, &both, &both, |pos| {
                (pos == 0).then(|| "available".to_string())
            }),
            Err(LocalProjectionError::ValueUnavailable(1))
        );
        assert_eq!(
            project_local_fields(&[], &both, &both, &both, |_| None),
            Err(LocalProjectionError::InvalidBasis(0))
        );
    }

    #[test]
    fn projection_is_the_intersection() {
        // surface has fields {0,1,2,3}; role may see {1,3,5}. Projection = {1,3}.
        let surface = WideFieldMask::from_positions(&[0, 1, 2, 3]);
        let role = WideFieldMask::from_positions(&[1, 3, 5]);
        let projected = project_surface(&surface, &role).unwrap();
        assert!(projected.has(1) && projected.has(3));
        assert!(!projected.has(0) && !projected.has(2) && !projected.has(5));
    }

    #[test]
    fn empty_role_is_refused_never_full_granted() {
        // The sentinel ban: an empty role mask must NOT fall back to the
        // surface. This is THE security property of screen addressing.
        let surface = WideFieldMask::from_positions(&[0, 1, 2]);
        let role = WideFieldMask::EMPTY;
        assert_eq!(
            project_surface(&surface, &role),
            Err(RbacError::NoRoleGrant)
        );
    }

    #[test]
    fn disjoint_role_yields_empty_projection_error() {
        let surface = WideFieldMask::from_positions(&[0, 1, 2]);
        let role = WideFieldMask::from_positions(&[7, 8]);
        assert_eq!(
            project_surface(&surface, &role),
            Err(RbacError::EmptyProjection)
        );
    }

    #[test]
    fn wide_projection_covers_positions_past_64() {
        // A wide surface (a field at position 133) intersected with a role
        // that grants it — the #205 correction made concrete.
        let surface = WideFieldMask::from_positions(&[0, 133]);
        let role = WideFieldMask::from_positions(&[133, 200]);
        let projected = project_surface(&surface, &role).unwrap();
        assert!(projected.has(133), "wide bit survives projection");
        assert!(!projected.has(0));
        // And its wire words carry the high bit.
        let words = mask_to_words(&projected);
        assert_eq!(words.len(), 3, "position 133 lives in word 2");
        assert_eq!(words[2], 1u64 << (133 - 128));
        assert_eq!(words[0], 0);
    }

    #[test]
    fn mask_to_words_round_trips_through_frame_positions() {
        use a2ui_core::mask_positions;
        let mask = WideFieldMask::from_positions(&[1, 3, 64, 133]);
        let words = mask_to_words(&mask);
        let positions: Vec<u32> = mask_positions(&words).collect();
        assert_eq!(positions, vec![1, 3, 64, 133]);
    }
}
