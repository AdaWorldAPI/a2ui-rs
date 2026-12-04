//! The **branch overlay** on the page skin: which thought-git lanes competed
//! over the facts read from an area, and how each conflict was decided.
//!
//! A producer reads facts from an area of a page (the address field, the
//! subject line) and may hold several competing readings of one fact, each in
//! its own thought-git lane (W1..=63; W0 is main). The divergence resolver
//! (`lance_graph_thought_git::resolve`) either lands one lane or leaves the
//! conflict open. Each conflict arrives as an [`AreaBranches`] record, the
//! shared DTO in `ogar_doc_ir::branch`; an area can carry several, one per fact
//! in doubt. This overlay draws them inside the area's own box: one row per
//! conflict, one chip per lane, the landed lane marked or the row flagged open.
//!
//! # The decision is an input, never recomputed here
//!
//! The overlay takes the resolver's outcome as given ([`BranchOutcome`]). It
//! does not rank lanes itself, so the screen cannot disagree with what landed.
//! Each chip carries the lane's evidence bytes (F, C) so a theme can show
//! strength, but nothing here compares them.
//!
//! # The click is a Klickweg
//!
//! [`BranchOverlay::hit_test`] resolves a pixel to `(area address, conflict,
//! lane)`: the branch a user points at, addressed the same way the page skin
//! addresses the area.
//!
//! # Pure
//!
//! Same layout and records in, same chips out. Rows follow the records' order
//! for that area; chips within a row are ordered by lane.

use ogar_doc_ir::area::AreaAddr;
pub use ogar_doc_ir::branch::{AreaBranches, BranchOffer, BranchOutcome, LANES};

use crate::Rect;
use crate::page::PageLayout;

/// The tallest a chip draws, in pixels. An area holding several conflicts
/// splits its height between their rows, so a row may be shorter.
pub const CHIP_MAX_HEIGHT: f32 = 18.0;

/// One lane drawn as a chip inside its area.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedChip {
    /// The area the lane competes over.
    pub addr: AreaAddr,
    /// Which of the area's conflicts the chip belongs to (its row, `0..`).
    pub conflict: usize,
    /// The lane.
    pub lane: u8,
    /// What the lane offers.
    pub label: String,
    /// Where the chip draws.
    pub rect: Rect,
    /// This lane landed.
    pub landed: bool,
    /// The conflict is open (true on every chip of an open row).
    pub open: bool,
    /// The lane's belief F byte, for a theme to show strength.
    pub frequency: u8,
    /// The lane's belief C byte.
    pub confidence: u8,
}

/// The overlay: every drawn chip, area by area in page reading order.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BranchOverlay {
    /// The chips.
    pub chips: Vec<PlacedChip>,
}

impl BranchOverlay {
    /// The chip under `(px, py)`, as `(area address, conflict, lane)`.
    #[must_use]
    pub fn hit_test(&self, px: f32, py: f32) -> Option<(AreaAddr, usize, u8)> {
        self.chips
            .iter()
            .find(|c| c.rect.contains(px, py))
            .map(|c| (c.addr, c.conflict, c.lane))
    }
}

/// The offers a row draws: inside the lane space, first offer per lane,
/// lanes ascending.
fn drawable(offers: &[BranchOffer]) -> Vec<&BranchOffer> {
    let mut kept: Vec<&BranchOffer> = Vec::new();
    for o in offers {
        if o.lane < LANES && !kept.iter().any(|k| k.lane == o.lane) {
            kept.push(o);
        }
    }
    kept.sort_by_key(|o| o.lane);
    kept
}

/// Place the conflicts of each area onto `layout`.
///
/// An area's conflicts become rows stacked from the top of the area's own box,
/// each at most [`CHIP_MAX_HEIGHT`] tall and together no taller than the box.
/// A row's lanes share its width equally, ascending. Records for an area the
/// layout does not contain, offers outside the lane space, repeated offers of
/// one lane within a record (the first is kept), and records left with no
/// drawable offer are not drawn. An outcome naming a lane that has no drawn
/// chip marks no chip as landed.
#[must_use]
pub fn overlay_branches(layout: &PageLayout, branches: &[AreaBranches]) -> BranchOverlay {
    let mut chips = Vec::new();
    for area in &layout.areas {
        let rows: Vec<(&AreaBranches, Vec<&BranchOffer>)> = branches
            .iter()
            .filter(|b| b.addr == area.addr)
            .map(|b| (b, drawable(&b.offers)))
            .filter(|(_, offers)| !offers.is_empty())
            .collect();
        if rows.is_empty() {
            continue;
        }
        let h = (area.rect.h / rows.len() as f32).min(CHIP_MAX_HEIGHT);
        for (conflict, (b, offers)) in rows.into_iter().enumerate() {
            let w = area.rect.w / offers.len() as f32;
            let y = area.rect.y + conflict as f32 * h;
            let open = b.outcome == BranchOutcome::Open;
            for (i, o) in offers.into_iter().enumerate() {
                chips.push(PlacedChip {
                    addr: area.addr,
                    conflict,
                    lane: o.lane,
                    label: o.label.clone(),
                    rect: Rect {
                        x: area.rect.x + i as f32 * w,
                        y,
                        w,
                        h,
                    },
                    landed: b.outcome == BranchOutcome::Landed { lane: o.lane },
                    open,
                    frequency: o.frequency,
                    confidence: o.confidence,
                });
            }
        }
    }
    BranchOverlay { chips }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Viewport;
    use crate::page::layout_page;
    use ogar_doc_ir::area::{DIN5008_LETTER_B_JSON, area_map_from_json};
    use ogar_doc_ir::{BBoxRail, DocPage, Rail, Region, RegionKind};

    fn region(order: u16, x0: u8, y0: u8, x1: u8, y1: u8, t: &str) -> Region {
        Region {
            kind: RegionKind::Text,
            bbox: BBoxRail {
                tl: Rail { x: x0, y: y0 },
                br: Rail { x: x1, y: y1 },
            },
            reading_order: order,
            text: Some(t.into()),
            cells: Vec::new(),
            children: Vec::new(),
        }
    }

    fn layout() -> PageLayout {
        let page = DocPage {
            number: 0,
            width: 2480,
            height: 3508,
            regions: vec![
                region(0, 28, 45, 110, 72, "Frau Erika Beispiel"),
                region(1, 28, 84, 200, 92, "Rechnung 4711"),
            ],
        };
        let map = area_map_from_json(DIN5008_LETTER_B_JSON).unwrap();
        layout_page(&page, &map, &Viewport::new(512.0, 1024.0))
    }

    fn offer(lane: u8, label: &str, f: u8) -> BranchOffer {
        BranchOffer {
            lane,
            label: label.into(),
            frequency: f,
            confidence: 200,
        }
    }

    #[test]
    fn lanes_share_the_top_strip_of_their_area_in_lane_order() {
        let l = layout();
        let address = &l.areas[0];
        let o = overlay_branches(
            &l,
            &[AreaBranches {
                addr: address.addr,
                offers: vec![offer(2, "Beispiel", 180), offer(1, "Beisplel", 90)],
                outcome: BranchOutcome::Landed { lane: 2 },
            }],
        );
        assert_eq!(o.chips.len(), 2);
        let (a, b) = (&o.chips[0], &o.chips[1]);
        assert_eq!((a.lane, b.lane), (1, 2), "ascending lanes");
        assert!((a.rect.x - address.rect.x).abs() < 1e-3);
        assert!((a.rect.w - address.rect.w / 2.0).abs() < 1e-3);
        assert!((b.rect.x - (address.rect.x + address.rect.w / 2.0)).abs() < 1e-3);
        assert_eq!(a.rect.y, address.rect.y);
        assert!(a.rect.h <= CHIP_MAX_HEIGHT && a.rect.h <= address.rect.h);
        assert_eq!((a.landed, b.landed), (false, true));
        assert!(!a.open && !b.open);
    }

    #[test]
    fn an_open_conflict_flags_every_chip_and_lands_none() {
        let l = layout();
        let o = overlay_branches(
            &l,
            &[AreaBranches {
                addr: l.areas[1].addr,
                offers: vec![offer(1, "Rechnung", 200), offer(2, "Rechnunq", 200)],
                outcome: BranchOutcome::Open,
            }],
        );
        assert!(o.chips.iter().all(|c| c.open && !c.landed));
    }

    #[test]
    fn a_click_resolves_to_area_and_lane() {
        let l = layout();
        let addr = l.areas[0].addr;
        let o = overlay_branches(
            &l,
            &[AreaBranches {
                addr,
                offers: vec![offer(1, "a", 0), offer(2, "b", 0), offer(3, "c", 0)],
                outcome: BranchOutcome::Open,
            }],
        );
        let third = o.chips[2].rect;
        assert_eq!(
            o.hit_test(third.x + third.w / 2.0, third.y + 1.0),
            Some((addr, 0, 3))
        );
        assert_eq!(o.hit_test(-1.0, -1.0), None);
    }

    #[test]
    fn out_of_space_duplicate_and_unknown_area_offers_are_not_drawn() {
        let l = layout();
        let mut stray = l.areas[0].addr;
        stray.slot = 99;
        let o = overlay_branches(
            &l,
            &[
                AreaBranches {
                    addr: l.areas[0].addr,
                    offers: vec![
                        offer(64, "beyond W", 0),
                        offer(5, "first", 0),
                        offer(5, "repeat", 0),
                    ],
                    outcome: BranchOutcome::Landed { lane: 64 },
                },
                AreaBranches {
                    addr: stray,
                    offers: vec![offer(1, "nowhere", 0)],
                    outcome: BranchOutcome::Open,
                },
            ],
        );
        assert_eq!(o.chips.len(), 1);
        assert_eq!((o.chips[0].lane, o.chips[0].label.as_str()), (5, "first"));
        assert!(!o.chips[0].landed, "the landed lane has no drawn chip");
    }

    #[test]
    fn no_branches_draw_nothing() {
        assert_eq!(overlay_branches(&layout(), &[]), BranchOverlay::default());
    }

    #[test]
    fn several_conflicts_in_one_area_stack_as_rows_inside_the_box() {
        let l = layout();
        let area = &l.areas[0];
        let addr = area.addr;
        let o = overlay_branches(
            &l,
            &[
                AreaBranches {
                    addr,
                    offers: vec![offer(1, "Erika", 200), offer(2, "Erlka", 90)],
                    outcome: BranchOutcome::Landed { lane: 1 },
                },
                AreaBranches {
                    addr,
                    offers: vec![offer(3, "Beispiel", 150), offer(4, "Beisplel", 150)],
                    outcome: BranchOutcome::Open,
                },
            ],
        );
        assert_eq!(o.chips.len(), 4);
        let rows: Vec<usize> = o.chips.iter().map(|c| c.conflict).collect();
        assert_eq!(rows, [0, 0, 1, 1]);
        let (top, bottom) = (&o.chips[0], &o.chips[2]);
        assert!(
            bottom.rect.y > top.rect.y,
            "the second conflict is a lower row"
        );
        assert!(
            bottom.rect.y + bottom.rect.h <= area.rect.y + area.rect.h + 1e-3,
            "rows stay inside the area's box"
        );
        assert!(o.chips[0].landed && !o.chips[0].open);
        assert!(o.chips[2].open && o.chips[3].open && !o.chips[2].landed);
        let mid = bottom.rect;
        assert_eq!(
            o.hit_test(mid.x + 1.0, mid.y + mid.h / 2.0),
            Some((addr, 1, 3))
        );
    }

    #[test]
    fn a_tall_area_with_one_conflict_keeps_the_chip_height_cap() {
        let l = layout();
        let o = overlay_branches(
            &l,
            &[AreaBranches {
                addr: l.areas[0].addr,
                offers: vec![offer(1, "a", 0)],
                outcome: BranchOutcome::Open,
            }],
        );
        assert!(
            l.areas[0].rect.h > CHIP_MAX_HEIGHT,
            "fixture area is taller than a chip"
        );
        assert_eq!(o.chips[0].rect.h, CHIP_MAX_HEIGHT);
    }

    #[test]
    fn many_conflicts_split_the_area_height_instead_of_overflowing() {
        let l = layout();
        let area = &l.areas[0];
        let n = 6;
        assert!(
            n as f32 * CHIP_MAX_HEIGHT > area.rect.h,
            "fixture: {n} full-height rows would not fit the area"
        );
        let records: Vec<AreaBranches> = (0..n)
            .map(|i| AreaBranches {
                addr: area.addr,
                offers: vec![offer(i + 1, "x", 0)],
                outcome: BranchOutcome::Open,
            })
            .collect();
        let o = overlay_branches(&l, &records);
        let last = &o.chips[usize::from(n) - 1];
        assert_eq!(last.conflict, usize::from(n) - 1);
        assert!(last.rect.y + last.rect.h <= area.rect.y + area.rect.h + 1e-3);
    }
}
