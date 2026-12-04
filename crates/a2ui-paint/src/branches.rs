//! The **branch overlay** on the page skin: which thought-git lanes competed
//! over the facts read from an area, and how the conflict was decided.
//!
//! A consumer reads facts from an area of a page (the address field, the
//! subject line) and may hold several competing readings of them at once,
//! each in its own thought-git lane (W1..=63; W0 is main). The divergence
//! resolver (`lance_graph_thought_git::resolve`) either lands one lane or
//! leaves the conflict open. This overlay draws that state onto the page skin:
//! one chip per competing lane, inside the area's own box, with the landed
//! lane marked or the whole area flagged as open.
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
//! [`BranchOverlay::hit_test`] resolves a pixel to `(area address, lane)`:
//! the branch a user points at, addressed the same way the page skin
//! addresses the area.
//!
//! # Pure
//!
//! Same layout and branches in, same chips out. Chips are ordered by lane.

use ogar_doc_ir::area::AreaAddr;

use crate::Rect;
use crate::page::PageLayout;

/// The thought-git lane space is six bits: lanes `0..64`.
pub const LANES: u8 = 64;

/// The tallest a chip draws, in pixels. A smaller area gets a chip as tall as
/// the area itself.
pub const CHIP_MAX_HEIGHT: f32 = 18.0;

/// One competing reading, held in one lane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchOffer {
    /// The thought-git lane (`0..64`; 0 is main). Offers outside the lane
    /// space are not drawn.
    pub lane: u8,
    /// What the lane offers, as shown to a reader.
    pub label: String,
    /// The lane's belief F byte (frequency).
    pub frequency: u8,
    /// The lane's belief C byte (confidence).
    pub confidence: u8,
}

/// How the resolver decided an area's conflict.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BranchOutcome {
    /// This lane's value landed.
    Landed {
        /// The landed lane.
        lane: u8,
    },
    /// No lane was strictly ahead and believed in; the conflict stays open.
    Open,
}

/// The branches competing over one area of the page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AreaBranches {
    /// The area, addressed as the page skin addresses it.
    pub addr: AreaAddr,
    /// The competing lanes.
    pub offers: Vec<BranchOffer>,
    /// The resolver's outcome.
    pub outcome: BranchOutcome,
}

/// One lane drawn as a chip inside its area.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedChip {
    /// The area the lane competes over.
    pub addr: AreaAddr,
    /// The lane.
    pub lane: u8,
    /// What the lane offers.
    pub label: String,
    /// Where the chip draws.
    pub rect: Rect,
    /// This lane landed.
    pub landed: bool,
    /// The area's conflict is open (true on every chip of an open area).
    pub open: bool,
    /// The lane's belief F byte, for a theme to show strength.
    pub frequency: u8,
    /// The lane's belief C byte.
    pub confidence: u8,
}

/// The overlay: every drawn chip, area by area in page reading order, lanes
/// in ascending order within an area.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BranchOverlay {
    /// The chips.
    pub chips: Vec<PlacedChip>,
}

impl BranchOverlay {
    /// The chip under `(px, py)`, as `(area address, lane)`.
    #[must_use]
    pub fn hit_test(&self, px: f32, py: f32) -> Option<(AreaAddr, u8)> {
        self.chips
            .iter()
            .find(|c| c.rect.contains(px, py))
            .map(|c| (c.addr, c.lane))
    }
}

/// Place the branches of each area onto `layout`.
///
/// Each area's lanes share a strip along the top of the area's own box, in
/// equal widths, lanes ascending. Branches for an area the layout does not
/// contain, offers outside the lane space, and repeated offers of one lane
/// (the first is kept) are not drawn. An outcome naming a lane that has no
/// drawn chip marks no chip as landed.
#[must_use]
pub fn overlay_branches(layout: &PageLayout, branches: &[AreaBranches]) -> BranchOverlay {
    let mut chips = Vec::new();
    for area in &layout.areas {
        let Some(b) = branches.iter().find(|b| b.addr == area.addr) else {
            continue;
        };
        let mut offers: Vec<&BranchOffer> = Vec::new();
        for o in &b.offers {
            if o.lane < LANES && !offers.iter().any(|kept| kept.lane == o.lane) {
                offers.push(o);
            }
        }
        offers.sort_by_key(|o| o.lane);
        if offers.is_empty() {
            continue;
        }
        let n = offers.len() as f32;
        let w = area.rect.w / n;
        let h = area.rect.h.min(CHIP_MAX_HEIGHT);
        let open = b.outcome == BranchOutcome::Open;
        for (i, o) in offers.into_iter().enumerate() {
            chips.push(PlacedChip {
                addr: area.addr,
                lane: o.lane,
                label: o.label.clone(),
                rect: Rect {
                    x: area.rect.x + i as f32 * w,
                    y: area.rect.y,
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
            Some((addr, 3))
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
}
