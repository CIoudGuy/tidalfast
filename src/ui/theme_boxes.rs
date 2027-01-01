//! The boxes a native theme draws round parts of the window, as the looks the
//! painters of plugins' boxes take: the song list, the search field, the ends
//! of the player bar, Home's tiles, the sidebar's entries, cards and menus.

use std::cell::{Cell, RefCell};
use std::sync::Arc;

use egui::epaint::Shadow;
use egui::{Color32, CornerRadius, Rect, Shape};

use crate::luna::dom_anchors::keys;
use crate::native_theme::boxes::{BoxShadowSpec, BoxSpec, LEAST};
use crate::native_theme::paint::{RegionEdge, edge_shape, paint_region, paint_region_bg};
use crate::native_theme::ramp::Ramp;
use crate::native_theme::resolve::{ResolvedRegion, ResolvedTheme, composite_over, contrast_ratio};
use crate::native_theme::schema::EdgeSpec;
use crate::native_theme::{self, RegionKind};
use crate::theme::Palette;

use super::plugin_dom::{AnchorLook, BorderSides};
use super::theme_gradient::{self, Angled};
use super::theme_layout::BoxShadowLayer;

const KEYS: [&str; 5] = [
    keys::LIST_PANEL,
    keys::SEARCH_FIELD,
    keys::TRACK_CONTENT,
    keys::UTILITY_BUTTONS,
    TILE,
];
/// Any of Home's tiles.
const TILE: &str = "tile-item";

/// The active theme's own box round anchor `key`, made once per theme.
pub(super) fn of(key: &str) -> Option<Arc<AnchorLook>> {
    type Looks = [Option<Arc<AnchorLook>>; KEYS.len()];
    thread_local! {
        static MADE: RefCell<(u64, Looks)> =
            const { RefCell::new((u64::MAX, [const { None }; KEYS.len()])) };
    }
    let nt = native_theme::active()?;
    let at = KEYS.iter().position(|k| *k == key)?;
    let version = native_theme::version();
    MADE.with_borrow_mut(|(made, looks)| {
        if *made != version {
            let b = &nt.boxes;
            *looks = [b.songs, search(&nt), b.track, b.buttons, b.tiles]
                .map(|b| b.map(|b| Arc::new(look(&b))));
            *made = version;
        }
        looks[at].clone()
    })
}

/// The box `card` round `key`, an end of the player bar, `over` of the way
/// to the now-playing view. The faintest of its words are `ink` there, on a
/// backdrop of `ground`: the theme's own box lets as much of that through as
/// they need to be read.
pub(super) fn over_view(
    card: Arc<AnchorLook>,
    key: &str,
    (ink, ground): (Color32, Color32),
    over: f32,
) -> Arc<AnchorLook> {
    let own = of(key).is_some_and(|own| Arc::ptr_eq(&own, &card));
    if !own || over <= 0.0 || (card.fill.is_none() && card.ramp.is_none()) {
        return card;
    }
    let readable = |color: Color32, share: f32| {
        let shown = composite_over(color.gamma_multiply(share), ground);
        contrast_ratio(composite_over(ink, shown), shown) >= LEAST
    };
    let reads = |share: &f32| {
        card.fill.is_none_or(|fill| readable(fill, *share))
            && card
                .ramp
                .as_ref()
                .is_none_or(|ramp| ramp.stops.iter().all(|&(_, c)| readable(c, *share)))
    };
    let mut shares = (0..=10).rev().map(|i| i as f32 / 10.0);
    let share = shares.find(reads).unwrap_or(0.0);
    if share >= 1.0 {
        return card;
    }
    let factor = 1.0 + (share - 1.0) * over;
    let fill = card.fill.map(|fill| fill.gamma_multiply(factor));
    let ramp = card.ramp.as_ref().map(|ramp| {
        let mut ramp = (**ramp).clone();
        for (_, c) in &mut ramp.stops {
            *c = c.gamma_multiply(factor);
        }
        Arc::new(ramp)
    });
    Arc::new(AnchorLook {
        fill,
        ramp,
        ..(*card).clone()
    })
}

/// The search field's box, with the theme's general border where the box
/// says nothing of one.
fn search(nt: &ResolvedTheme) -> Option<BoxSpec> {
    let mut b = nt.boxes.search?;
    b.border = b.border.or(nt.border.map(|e| EdgeSpec {
        width: e.width,
        color: e.color,
        sides: e.sides,
    }));
    Some(b)
}

fn look(b: &BoxSpec) -> AnchorLook {
    let layer = |s: BoxShadowSpec, inset| BoxShadowLayer {
        offset_x: s.offset[0],
        offset_y: s.offset[1],
        blur: s.blur,
        spread: s.spread,
        color: s.color,
        inset,
    };
    AnchorLook {
        fill: b.fill,
        ramp: b.ramp.map(|r| Arc::new(across(&r))),
        corners: b.radius.map(|r| CornerRadius::same(r.round() as u8)),
        sides_styled: b
            .border
            .filter(|e| e.width > 0.0)
            .map(|e| BorderSides::solid(widths(&e), e.color)),
        box_shadows: b
            .shadow
            .map(|s| layer(s, false))
            .into_iter()
            .chain(b.glow.map(|s| layer(s, true)))
            .collect(),
        padding: Some(b.padding),
        ..AnchorLook::default()
    }
}

fn across(r: &Ramp) -> Angled {
    let last = r.colors.len() as f32 - 1.0;
    let stops = r.colors.iter().enumerate();
    Angled {
        stops: stops.map(|(i, c)| (i as f32 / last, *c)).collect(),
        angle: r.angle,
        spin: None,
        size: [1.0; 2],
        position: [0.0; 2],
        lengths: None,
        oklab: false,
    }
}

fn widths(e: &EdgeSpec) -> [f32; 4] {
    std::array::from_fn(|side| {
        if e.sides & (1 << side) != 0 {
            e.width
        } else {
            0.0
        }
    })
}

/// `palette` with the words' colours that read in the theme's search field.
pub(super) fn field_words(palette: &Palette) -> Palette {
    let ink = native_theme::active()
        .and_then(|nt| nt.boxes.search?.ink)
        .filter(|ink| *ink != palette.text);
    ink.map_or(*palette, |ink| written(palette, ink))
}

/// `palette` with the words in `ink`.
fn written(palette: &Palette, ink: Color32) -> Palette {
    Palette {
        text: ink,
        secondary: ink.gamma_multiply(0.75),
        ..*palette
    }
}

/// `palette` as it is on Home's tiles.
pub(super) fn tile_words(palette: &Palette) -> Palette {
    let ink = native_theme::active().and_then(|nt| nt.boxes.tiles?.ink);
    ink.map_or(*palette, |ink| written(palette, ink))
}

/// Draws Home's tile in `rect`, `lit` as far as it is under the pointer.
/// `false` when the theme has no box for it.
pub(super) fn tile(ui: &egui::Ui, rect: Rect, native: CornerRadius, lit: f32) -> bool {
    let Some(look) = of(TILE) else {
        return false;
    };
    super::plugin_dom::paint_look(ui, TILE, &look, rect, native);
    let shade = Color32::from_black_alpha((26.0 * lit) as u8);
    if shade.a() > 0 {
        let corners = look.corners_or(native);
        ui.painter().rect_filled(rect, corners, shade);
    }
    true
}

/// An entry of the sidebar as the theme draws it.
pub(super) struct Entry {
    look: AnchorLook,
    animating: bool,
    pub fill: Color32,
    pub ink: Color32,
}

impl Entry {
    pub(super) fn has_ramp(&self) -> bool {
        self.look.ramp.is_some()
    }

    pub(super) fn paint(&self, ui: &egui::Ui, key: &str, rect: Rect, native: CornerRadius) {
        if self.animating {
            theme_gradient::without_mesh_cache(|| {
                super::plugin_dom::paint_look(ui, key, &self.look, rect, native);
            });
        } else {
            super::plugin_dom::paint_look(ui, key, &self.look, rect, native);
        }
    }
}

/// The entry that is `lit` as far as it is under the pointer and `open` as far
/// as its page is, on a sidebar that shows `under`.
pub(super) fn entry(palette: &Palette, under: Color32, lit: f32, open: f32) -> Option<Entry> {
    let nt = native_theme::active()?;
    let mut e = nt.boxes.entries?;
    if under != nt.ink_of(RegionKind::Sidebar).shown {
        // A plugin painted the sidebar.
        e = e.settled(under, palette);
    }
    let now = e.idle.towards(e.hover, lit).towards(e.open, open);
    let animating = (0.0 < lit && lit < 1.0) || (0.0 < open && open < 1.0);
    Some(Entry {
        look: look(&now),
        animating,
        fill: now.fill.unwrap_or_default(),
        ink: now.ink.unwrap_or(palette.text),
    })
}

/// The room a theme leaves between two of the sidebar's entries.
pub(super) fn entry_gap() -> f32 {
    native_theme::active()
        .and_then(|nt| nt.boxes.entries)
        .map_or(0.0, |e| e.gap)
}

/// What a song's row with these `corners` turns into under the pointer: its
/// colour and its corners there.
pub(super) fn lit_song(corners: CornerRadius) -> Option<(Color32, CornerRadius)> {
    let own = native_theme::active()?.boxes.song_hover?;
    let radius = own.radius.map(|r| CornerRadius::same(r.round() as u8));
    Some((own.fill?, radius.unwrap_or(corners)))
}

/// A card's box, `lit` as far as the card is under the pointer.
#[derive(Clone, Copy)]
pub(super) struct Card {
    lit: f32,
}

fn card_hover_drawn(nt: &ResolvedTheme) -> bool {
    !nt.region(RegionKind::Cards).has_glass() || super::backdrop::available()
}

impl Card {
    /// The card of `response`. `None` when the theme gives cards no look of
    /// their own there.
    pub(super) fn of(ui: &egui::Ui, id: egui::Id, hovered: bool) -> Option<Self> {
        let nt = native_theme::active()?;
        nt.boxes.card_hover?;
        if !card_hover_drawn(&nt) {
            return None;
        }
        let lit = crate::motion::progress(
            ui.ctx(),
            id.with("card-lit"),
            hovered,
            crate::motion::tidal::HOVER,
        );
        (lit > 0.0).then_some(Self { lit })
    }

    #[cfg(test)]
    pub(super) fn with_lit_for_test(lit: f32) -> Self {
        Self { lit }
    }

    /// `palette`, that of a resting card, as it is on this one.
    pub(super) fn words(self, palette: &Palette) -> Palette {
        let ink = native_theme::active().and_then(|nt| nt.boxes.card_hover?.ink);
        ink.map_or(*palette, |ink| {
            let to = written(palette, ink);
            Palette {
                text: crate::motion::blend(palette.text, to.text, self.lit),
                secondary: crate::motion::blend(palette.secondary, to.secondary, self.lit),
                ..*palette
            }
        })
    }
}

/// Draws the theme's box round a card. `false` when it gives cards none.
pub(super) fn paint_card(ui: &egui::Ui, rect: Rect, nt: &ResolvedTheme, lit: Option<Card>) -> bool {
    const CARDS: RegionKind = RegionKind::Cards;
    let corners = CornerRadius::same(nt.corners.card.clamp(0.0, 255.0).round() as u8);
    let (region, edge) = (nt.region(CARDS), nt.edge_of(CARDS));
    let boxed = region.has_glass() || region.has_fill || nt.border_of(CARDS).is_some();
    let glass_drawn = card_hover_drawn(nt);
    if let Some((lit, to)) = lit.zip(nt.boxes.card_hover).filter(|_| glass_drawn) {
        let rest = BoxSpec {
            fill: region.has_fill.then_some(region.fill),
            ..BoxSpec::default()
        };
        let now = rest.towards(to, lit.lit);
        let region = ResolvedRegion {
            fill: now.fill.filter(|_| now.ramp.is_none()).unwrap_or_default(),
            has_fill: true,
            ..region.clone()
        };
        paint_region(ui, rect, corners, CARDS, &region, RegionEdge::Bare);
        if let Some(r) = &now.ramp {
            let g = across(r);
            if lit.lit > 0.0 && lit.lit < 1.0 {
                if let Some(mesh) =
                    theme_gradient::mesh(rect, Some(corners), &g, g.angle, g.position)
                {
                    ui.painter().add(mesh);
                }
            } else {
                theme_gradient::paint(ui.painter(), rect, Some(corners), &g, g.angle, g.position);
            }
        }
        edge.paint(ui.painter(), rect, corners);
    } else if boxed && !paint_region_bg(ui, rect, corners, CARDS, nt) {
        edge.paint(ui.painter(), rect, corners);
    }
    boxed
}

/// What stands on the frame of a menu whose box [`lay_menus`] draws.
const MARK: Color32 = Color32::from_rgba_premultiplied(60, 80, 20, 100);

thread_local! {
    static MARKED: Cell<bool> = const { Cell::new(false) };
}

/// A menu's `frame`, marked for [`lay_menus`] where the theme's menus are of
/// glass or have a gradient: egui's frames take one colour.
pub(super) fn menu(frame: egui::Frame) -> egui::Frame {
    // Under a plugin's rules a menu has another fill than the theme's.
    let own = super::plugin_dom::shown_on(RegionKind::Menu) == Some(frame.fill);
    let more = native_theme::active().is_some_and(|nt| {
        let glass = nt.regions.menu.backdrop.is_some() && super::backdrop::available();
        glass || nt.boxes.menu.is_some()
    });
    if !(own && more) {
        return frame;
    }
    MARKED.set(true);
    super::plugin_dom::marked(frame, MARK).shadow(Shadow::NONE)
}

/// Draws the theme's box in the place of every menu's frame marked this pass.
pub(super) fn lay_menus(ctx: &egui::Context) {
    if !MARKED.take() {
        return;
    }
    let Some(nt) = native_theme::active() else {
        return;
    };
    let layers: Vec<_> = ctx.memory(|m| m.layer_ids().collect());
    ctx.graphics_mut(|graphics| {
        for layer in layers {
            let Some(list) = graphics.get_mut(layer) else {
                continue;
            };
            for i in 0..list.next_idx().0 {
                list.mutate_shape(egui::layers::ShapeIdx(i), |c| lay(&mut c.shape, &nt));
            }
        }
    });
}

fn lay(shape: &mut Shape, nt: &ResolvedTheme) {
    let marked = match shape {
        Shape::Vec(shapes) => return shapes.iter_mut().for_each(|s| lay(s, nt)),
        Shape::Rect(r) => super::plugin_dom::mark_opacity(r, MARK)
            .map(|opacity| (r.rect, r.corner_radius, opacity)),
        _ => None,
    };
    if let Some((rect, corners, opacity)) = marked {
        *shape = Shape::Vec(menu_box(nt, rect, corners, opacity));
    }
}

#[cfg(test)]
pub(super) fn test_menu_box(
    nt: &ResolvedTheme,
    rect: Rect,
    corners: CornerRadius,
    opacity: f32,
) -> Vec<Shape> {
    menu_box(nt, rect, corners, opacity)
}

fn menu_box(nt: &ResolvedTheme, rect: Rect, corners: CornerRadius, opacity: f32) -> Vec<Shape> {
    let region = &nt.regions.menu;
    // Beside the box alone: it would show through it.
    let shadow = Shadow {
        offset: [0, 4],
        blur: 20,
        spread: 0,
        color: Color32::from_black_alpha(77).gamma_multiply(opacity),
    };
    let mut shapes = vec![super::plugin_dom::outer_shadow_shape(rect, corners, shadow)];
    let glass = region.backdrop.as_ref();
    let glass = glass.and_then(|b| super::backdrop::shape(rect, corners, b, opacity));
    let solid = region.has_glass() && glass.is_none();
    shapes.extend(glass);
    let across = nt.boxes.menu.map(|r| across(&r));
    let across =
        across.and_then(|g| theme_gradient::mesh(rect, Some(corners), &g, g.angle, g.position));
    let edge = nt.edge_of(RegionKind::Menu).faded(opacity);
    let unsaid_stroke = if edge == RegionEdge::Unsaid {
        let page = native_theme::page_palette().unwrap_or(nt.palette);
        let border = nt.palette_on(RegionKind::Menu, &page, None).menu_border();
        (border.width > 0.0 && border.color.a() > 0)
            .then(|| egui::Stroke::new(border.width, border.color.gamma_multiply(opacity)))
    } else {
        None
    };
    let mut stroked = false;
    if solid {
        let fill = nt.ink_of(RegionKind::Menu).shown.gamma_multiply(opacity);
        let stroke = if across.is_none() {
            stroked = unsaid_stroke.is_some();
            unsaid_stroke.unwrap_or(egui::Stroke::NONE)
        } else {
            egui::Stroke::NONE
        };
        shapes.push(Shape::Rect(egui::epaint::RectShape::new(
            rect,
            corners,
            fill,
            stroke,
            egui::StrokeKind::Inside,
        )));
    }
    match across {
        Some(mut mesh) => {
            for v in &mut mesh.vertices {
                v.color = v.color.gamma_multiply(opacity);
            }
            shapes.push(Shape::mesh(mesh));
        }
        None if !solid => {
            let fill = region.fill.gamma_multiply(opacity);
            stroked = unsaid_stroke.is_some();
            let stroke = unsaid_stroke.unwrap_or(egui::Stroke::NONE);
            shapes.push(Shape::Rect(egui::epaint::RectShape::new(
                rect,
                corners,
                fill,
                stroke,
                egui::StrokeKind::Inside,
            )));
        }
        None => {}
    }
    match edge {
        RegionEdge::Line(line) => shapes.push(edge_shape(rect, corners, line)),
        RegionEdge::Unsaid if !stroked => {
            if let Some(stroke) = unsaid_stroke {
                shapes.push(Shape::rect_stroke(
                    rect,
                    corners,
                    stroke,
                    egui::StrokeKind::Inside,
                ));
            }
        }
        _ => {}
    }
    shapes
}

/// The theme's line along the song row in `rect`.
pub(super) fn song_line(painter: &egui::Painter, rect: Rect) {
    let Some(line) = native_theme::active().and_then(|nt| nt.boxes.song_line) else {
        return;
    };
    super::widgets::paint_border(painter, rect, widths(&line), line.color, 0.0);
}

/// Draws the theme's box round the song list in `list`, and round the filter
/// above it, which kept the paint slot under itself. Returns where it is.
pub(super) fn round_songs(
    ui: &egui::Ui,
    look: &AnchorLook,
    list: Rect,
    filter: Option<(egui::layers::ShapeIdx, Rect)>,
) -> Rect {
    let (slot, content) = match filter {
        Some((slot, field)) => (slot, field.union(list)),
        None => (ui.painter().add(egui::Shape::Noop), list),
    };
    super::plugin_dom::paint_card(ui, slot, keys::LIST_PANEL, look, content)
}
