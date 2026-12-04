//! The **page skin**: an observed document page laid out on screen by its
//! areas.
//!
//! The other skins place one object's fields (`&[FieldView]`). This one places
//! a document page's top-level regions, each at its own box on the 256×256 page
//! tile, so the screen shows the page as the retina saw it: letterhead, address
//! field, subject, body, footer.
//!
//! # Structure is agnostic, meaning is a DTO
//!
//! The geometry comes from the page itself; what an area MEANS comes from an
//! [`AreaMap`] (`ogar_doc_ir::area`). It is the same map that
//! `ogar-render-pandoc::emit_page` styles the Office projection with and that
//! the paperless producer orients `CausalEdge64` bits 43..45 with. A DIN 5008
//! letter is one map; nothing here knows the word "letter". Each
//! [`PlacedArea`] carries the reading's style name so a theme can colour it,
//! and its orientation code so an overlay can show how facts read there are
//! oriented.
//!
//! # The click is a Klickweg
//!
//! [`PageLayout::hit_test`] resolves a pixel to an [`AreaAddr`] (page, band,
//! ordinal) plus the map's meaning: an address whose meaning the map supplies,
//! as an action click is an ordinal whose meaning the class supplies.
//!
//! # Pure
//!
//! Same inputs, same layout. No text measurement: a renderer fits each area's
//! text into its rect.

use ogar_doc_ir::DocPage;
use ogar_doc_ir::area::{AreaAddr, AreaMap, resolve};

use crate::{Rect, Viewport};

/// One top-level region placed on screen.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedArea {
    /// The agnostic address (page, band, ordinal in reading order).
    pub addr: AreaAddr,
    /// The meaning the map binds, or `None` for plain structure.
    pub meaning: Option<String>,
    /// The reading's style name, or `None` for the body style.
    pub style: Option<String>,
    /// The orientation code facts read here carry (`0` = Core).
    pub orientation: u8,
    /// Where the area draws.
    pub rect: Rect,
    /// The region's text, if it is text-bearing.
    pub text: Option<String>,
}

/// A page laid out on screen.
#[derive(Debug, Clone, PartialEq)]
pub struct PageLayout {
    /// The page's rect: the page's aspect ratio, fitted and centred in the
    /// viewport.
    pub page: Rect,
    /// The areas, in reading order.
    pub areas: Vec<PlacedArea>,
}

impl PageLayout {
    /// The area under `(px, py)`. Where areas overlap, the smallest wins: it
    /// is the more specific one (an address field inside a letterhead band).
    #[must_use]
    pub fn hit_test(&self, px: f32, py: f32) -> Option<&PlacedArea> {
        self.areas
            .iter()
            .filter(|a| a.rect.contains(px, py))
            .min_by(|a, b| (a.rect.w * a.rect.h).total_cmp(&(b.rect.w * b.rect.h)))
    }
}

/// Lay `page` out in `vp`, reading each area's meaning from `map`.
#[must_use]
pub fn layout_page(page: &DocPage, map: &AreaMap, vp: &Viewport) -> PageLayout {
    let page_rect = fit(page, vp);
    let areas = resolve(map, page)
        .into_iter()
        .map(|a| {
            let b = &a.region.bbox;
            // A rail is a cell index on the 256-wide tile; the far edge is
            // inclusive, so the box spans to the end of cell `br`.
            let x0 = f32::from(b.tl.x) / 256.0;
            let y0 = f32::from(b.tl.y) / 256.0;
            let x1 = (f32::from(b.br.x) + 1.0) / 256.0;
            let y1 = (f32::from(b.br.y) + 1.0) / 256.0;
            PlacedArea {
                addr: a.addr,
                meaning: a.reading.map(|r| r.meaning.clone()),
                style: a.reading.map(|r| r.style.clone()),
                orientation: a.orientation(),
                rect: Rect {
                    x: page_rect.x + x0 * page_rect.w,
                    y: page_rect.y + y0 * page_rect.h,
                    w: (x1 - x0) * page_rect.w,
                    h: (y1 - y0) * page_rect.h,
                },
                text: a.region.text.clone(),
            }
        })
        .collect();
    PageLayout {
        page: page_rect,
        areas,
    }
}

/// The page's rect: its aspect ratio fitted and centred in the viewport. A
/// page with no recorded size fills the viewport rather than collapsing.
fn fit(page: &DocPage, vp: &Viewport) -> Rect {
    if page.width == 0 || page.height == 0 {
        return Rect {
            x: 0.0,
            y: 0.0,
            w: vp.width,
            h: vp.height,
        };
    }
    let aspect = page.width as f32 / page.height as f32;
    let (w, h) = if vp.width / vp.height > aspect {
        (vp.height * aspect, vp.height)
    } else {
        (vp.width, vp.width / aspect)
    };
    Rect {
        x: (vp.width - w) / 2.0,
        y: (vp.height - h) / 2.0,
        w,
        h,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ogar_doc_ir::area::{Band, DIN5008_LETTER_B_JSON, area_map_from_json};
    use ogar_doc_ir::{BBoxRail, Rail, Region, RegionKind};

    fn region(order: u16, x0: u8, y0: u8, x1: u8, y1: u8, kind: RegionKind, t: &str) -> Region {
        Region {
            kind,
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

    /// A form-B letter on an A4-proportioned scan (2480 × 3508 px).
    fn letter() -> DocPage {
        DocPage {
            number: 0,
            width: 2480,
            height: 3508,
            regions: vec![
                region(0, 30, 8, 220, 30, RegionKind::Text, "Muster GmbH"),
                region(1, 28, 45, 110, 72, RegionKind::Text, "Frau Erika Beispiel"),
                region(2, 28, 84, 200, 92, RegionKind::Text, "Rechnung 4711"),
                region(3, 28, 105, 228, 200, RegionKind::Text, "Sehr geehrte Frau"),
                region(4, 28, 240, 228, 252, RegionKind::Footer, "Bank, IBAN"),
            ],
        }
    }

    fn din() -> AreaMap {
        area_map_from_json(DIN5008_LETTER_B_JSON).unwrap()
    }

    #[test]
    fn the_page_keeps_its_aspect_and_is_centred() {
        let l = layout_page(&letter(), &din(), &Viewport::new(1200.0, 800.0));
        let aspect = 2480.0 / 3508.0;
        assert!((l.page.w / l.page.h - aspect).abs() < 1e-4);
        assert_eq!(l.page.h, 800.0, "a landscape viewport binds the height");
        assert!((l.page.x - (1200.0 - l.page.w) / 2.0).abs() < 1e-3);
    }

    #[test]
    fn each_area_draws_at_its_own_box() {
        let vp = Viewport::new(512.0, 1024.0);
        let l = layout_page(&letter(), &din(), &vp);
        let address = &l.areas[1];
        let p = l.page;
        assert!((address.rect.x - (p.x + 28.0 / 256.0 * p.w)).abs() < 1e-3);
        assert!((address.rect.y - (p.y + 45.0 / 256.0 * p.h)).abs() < 1e-3);
        assert!((address.rect.w - 83.0 / 256.0 * p.w).abs() < 1e-3);
        assert_eq!(address.meaning.as_deref(), Some("recipient_address"));
        assert_eq!(address.style.as_deref(), Some("letter-address"));
        assert_eq!(address.orientation, 2);
    }

    #[test]
    fn a_click_resolves_to_the_area_address_and_meaning() {
        let l = layout_page(&letter(), &din(), &Viewport::new(512.0, 1024.0));
        let address = l.areas[1].rect;
        let hit = l
            .hit_test(address.x + address.w / 2.0, address.y + address.h / 2.0)
            .expect("the address field is under its own centre");
        assert_eq!(hit.meaning.as_deref(), Some("recipient_address"));
        assert_eq!(hit.addr.band, Band::Body);
        assert_eq!(hit.addr.slot, 1);

        let footer = l.areas[4].rect;
        let hit = l.hit_test(footer.x + 1.0, footer.y + 1.0).unwrap();
        assert_eq!(hit.addr.band, Band::Footer);
        assert_eq!(hit.addr.slot, 0);

        assert!(
            l.hit_test(l.page.x - 1.0, l.page.y).is_none(),
            "outside the page"
        );
    }

    #[test]
    fn the_body_has_no_meaning_and_the_smallest_area_wins_an_overlap() {
        let mut page = letter();
        // An area inside the body's box: the click must land on it, not on
        // the enclosing body region.
        page.regions
            .push(region(5, 100, 150, 120, 160, RegionKind::Text, "note"));
        let l = layout_page(&page, &din(), &Viewport::new(512.0, 1024.0));
        assert_eq!(l.areas[3].meaning, None);
        assert_eq!(l.areas[3].orientation, 0);
        let note = l.areas[5].rect;
        let hit = l
            .hit_test(note.x + note.w / 2.0, note.y + note.h / 2.0)
            .unwrap();
        assert_eq!(hit.text.as_deref(), Some("note"));
    }

    #[test]
    fn a_page_without_a_size_fills_the_viewport() {
        let mut page = letter();
        page.width = 0;
        let l = layout_page(&page, &din(), &Viewport::new(300.0, 200.0));
        assert_eq!(
            l.page,
            Rect {
                x: 0.0,
                y: 0.0,
                w: 300.0,
                h: 200.0
            }
        );
    }
}
