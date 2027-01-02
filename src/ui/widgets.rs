//! Widgets shared by every view: covers, cards, track rows, menus, sliders.

use egui::{
    Align, Color32, CornerRadius, Frame, Layout, Margin, Rect, Sense, Stroke, Ui, UiBuilder, Vec2,
    pos2, vec2,
};

use crate::api::models::*;
use crate::app::App;
use crate::i18n::{Locale, gettext, ngettext, pgettext};
use crate::model::{Action, DragContext, DragEntry, DragTrack, Page, RowContext, RowPick};
use crate::native_theme::paint::{RegionEdge, edge_shape};
use crate::theme::{self, Icon, Palette};
use crate::util;

use super::plugin_dom::MenuRow;

/// A card's width when no shelf or grid has chosen one.
pub const CARD_WIDTH: f32 = 204.0;
/// The cover art size cards ask for: as wide as the card.
pub const CARD_ART: f32 = CARD_WIDTH;
/// TIDAL's gap between cards.
pub const CARD_GAP: f32 = 16.0;
/// The narrowest a card gets before a row drops a column.
pub const CARD_MIN_WIDTH: f32 = 170.0;
/// Under the cover: 11 to the title, a 22-point line, then the subtitle.
pub const CARD_TEXT_HEIGHT: f32 = 52.0;
pub const PAGE_PADDING: f32 = 24.0;

/// Draws an image (or a placeholder) in a square.
pub fn cover(
    ui: &mut Ui,
    palette: &Palette,
    url: Option<&str>,
    size: f32,
    radius: f32,
    fallback: Icon,
) -> Rect {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    paint_cover(ui, palette, url, rect, radius, fallback, None);
    rect
}

#[derive(Default)]
pub(super) struct CoverSources<'a> {
    pub requested: Option<&'a str>,
    pub previous: Option<&'a str>,
    pub softened: Option<&'a egui::TextureHandle>,
    pub thumbnail: Option<&'a str>,
    pub align_thumbnail: bool,
    /// A theme's colour filter on the picture (`sepia(.95)`): the copy
    /// drawn is recoloured by it.
    pub filter: Option<&'a crate::css_filter::ColorFilter>,
    /// A theme styles this picture: the copy last drawn stands in while
    /// the one its style now asks for is made (a hover that drops the
    /// filter), so the picture never goes through the placeholder.
    pub held: bool,
}

pub fn paint_cover(
    ui: &Ui,
    palette: &Palette,
    url: Option<&str>,
    rect: Rect,
    radius: f32,
    fallback: Icon,
    art: Option<&crate::images::ArtLoader>,
) {
    paint_cover_with_thumbnail(
        ui,
        palette,
        CoverSources {
            requested: url,
            ..Default::default()
        },
        rect,
        radius,
        fallback,
        art,
    );
}

/// Paints `url`'s artwork scaled to cover `rect` (CSS `background-size:
/// cover`), cropping what overflows. False until the artwork is ready.
pub(super) fn paint_backdrop_image(
    ui: &Ui,
    url: &str,
    rect: Rect,
    art: Option<&crate::images::ArtLoader>,
) -> bool {
    paint_backdrop_image_rounded(ui, url, rect, art, CornerRadius::ZERO)
}

/// [`paint_backdrop_image`] with rounded corners.
pub(super) fn paint_backdrop_image_rounded(
    ui: &Ui,
    url: &str,
    rect: Rect,
    art: Option<&crate::images::ArtLoader>,
    corner: CornerRadius,
) -> bool {
    let cover = || CoverAt {
        url,
        rect,
        corner,
        filter: None,
        held: false,
    };
    paint_cover_url(ui, cover(), art, false) || paint_nearest_copy(ui, cover(), art)
}

/// The corners that make a square picture `width` wide round. They were held
/// to 127, so a picture wider than 254 points (an artist card alone in a
/// narrow page beside the open play queue) was a rounded square.
fn round_corner(width: f32) -> CornerRadius {
    CornerRadius::same((width / 2.0).ceil().clamp(0.0, 255.0) as u8)
}

/// Paints a round profile picture in `rect` if it is loaded (the artwork
/// loader fetches it off the UI thread, caches it on disk, and scales it to
/// the pixels it covers). False while it loads, when it cannot be had, and
/// when `rect` is off screen, so no request is made for a card that is not
/// in view; the caller paints a stand-in.
pub(super) fn paint_avatar_image(
    ui: &Ui,
    url: &str,
    rect: Rect,
    art: Option<&crate::images::ArtLoader>,
) -> bool {
    if !ui.is_rect_visible(rect) {
        return false;
    }
    let cover = || CoverAt {
        url,
        rect,
        corner: round_corner(rect.width()),
        filter: None,
        held: false,
    };
    paint_cover_url(ui, cover(), art, false) || paint_nearest_copy(ui, cover(), art)
}

/// TIDAL's page-header wash: a blurred cover scaled to cover `rect`, multiplied
/// by a gradient from black at `veil` strength at the top to solid black at
/// the bottom. One textured quad; the gradient is its vertex colours.
pub(super) fn paint_cover_wash(ui: &Ui, texture: &egui::TextureHandle, rect: Rect, veil: f32) {
    let shade = veil_shade(veil, Color32::BLACK);
    paint_cover_wash_blurred(ui, texture, rect, shade, 0.0, CENTRED);
}

/// The colours a cover is multiplied by at its box's top and foot under
/// black at `veil` strength at the top. TIDAL's `foot` is solid black, its
/// page's own colour; a clear one lets the cover fade into any page.
pub(super) fn veil_shade(veil: f32, foot: Color32) -> (Color32, Color32) {
    (Color32::from_gray(((1.0 - veil) * 255.0) as u8), foot)
}

/// `background-position: 50% center`: the cover's middle in the box.
pub(super) const CENTRED: egui::Vec2 = egui::vec2(0.5, 0.5);

/// [`paint_cover_wash`] for a box under `filter: blur(<blur>)` (TIDAL's
/// playlist header art, `._dataContainer_::before { filter: blur(50px) }`):
/// the whole box is blurred, so its edges soften as a Gaussian of that
/// standard deviation softens them: half strength on each edge, fading in
/// over about two `blur` inside, and its black foot running on as far below
/// the box, fading into the page. What lies past the page's own edges is
/// cut off by the clip, as TIDAL's scroll container cuts it. `position` is
/// the box's `background-position` as fractions across and down: which part
/// of the cover shows where it is cut to cover the box. `shade`: what the
/// cover is multiplied by at the box's top and foot ([`veil_shade`]).
pub(super) fn paint_cover_wash_blurred(
    ui: &Ui,
    texture: &egui::TextureHandle,
    rect: Rect,
    shade: (Color32, Color32),
    blur: f32,
    position: egui::Vec2,
) {
    for mesh in cover_wash_meshes(
        texture.id(),
        texture.size_vec2(),
        rect,
        shade,
        blur,
        position,
    ) {
        ui.painter().add(egui::Shape::mesh(mesh));
    }
}

/// The meshes [`paint_cover_wash_blurred`] paints: the cover in its box,
/// then (blurred) its foot's black running on below the box, a plain mesh
/// with no picture.
pub(super) fn cover_wash_meshes(
    texture: egui::TextureId,
    size: egui::Vec2,
    rect: Rect,
    shade: (Color32, Color32),
    blur: f32,
    position: egui::Vec2,
) -> Vec<egui::Mesh> {
    let aspect = size.x / size.y;
    let rect_aspect = rect.width() / rect.height();
    // `background-size: cover` cuts the cover to the box; the cut part
    // shows by `background-position` (0 % the cover's top or left edge).
    let uv = if aspect > rect_aspect {
        let shown = rect_aspect / aspect;
        let left = (1.0 - shown) * position.x.clamp(0.0, 1.0);
        Rect::from_min_max(pos2(left, 0.0), pos2(left + shown, 1.0))
    } else {
        let shown = aspect / rect_aspect;
        let top = (1.0 - shown) * position.y.clamp(0.0, 1.0);
        Rect::from_min_max(pos2(0.0, top), pos2(1.0, top + shown))
    };
    let (top, foot) = shade;
    let mut mesh = egui::Mesh::with_texture(texture);
    let vertex = |pos, uv, color| egui::epaint::Vertex { pos, uv, color };
    if !(blur > 0.5 && blur.is_finite()) || rect.width() <= 0.0 || rect.height() <= 0.0 {
        mesh.vertices.extend([
            vertex(rect.left_top(), uv.left_top(), top),
            vertex(rect.right_top(), uv.right_top(), top),
            vertex(rect.right_bottom(), uv.right_bottom(), foot),
            vertex(rect.left_bottom(), uv.left_bottom(), foot),
        ]);
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(0, 2, 3);
        return vec![mesh];
    }
    // A grid fine where the blur ramps (three standard deviations in from
    // each edge), coarse in between; each vertex carries the blurred box's
    // coverage there, the product of the two axes' Gaussian edges. What
    // lies past the box's sides and top is past the page's edges, cut off.
    let reach = 3.0 * blur;
    let steps = |lo: f32, hi: f32| {
        let mut at: Vec<f32> = Vec::new();
        for edge in [lo, hi] {
            at.extend((-8..=8).map(|i| edge + reach * i as f32 / 8.0));
        }
        at.retain(|v| *v >= lo && *v <= hi);
        at.sort_by(f32::total_cmp);
        at.dedup_by(|a, b| (*a - *b).abs() < 0.25);
        at
    };
    let xs = steps(rect.left(), rect.right());
    let inside = steps(rect.top(), rect.bottom());
    let below: Vec<f32> = (0..=8)
        .map(|i| rect.bottom() + reach * i as f32 / 8.0)
        .collect();
    let edge = |v: f32, lo: f32, hi: f32| gauss_cdf((v - lo) / blur) - gauss_cdf((v - hi) / blur);
    let grid = |mut mesh: egui::Mesh, ys: &[f32]| {
        for &y in ys {
            let fy = ((y - rect.top()) / rect.height()).clamp(0.0, 1.0);
            let shade = |a: u8, b: u8| f32::from(a) * (1.0 - fy) + f32::from(b) * fy;
            let shade = [
                shade(top.r(), foot.r()),
                shade(top.g(), foot.g()),
                shade(top.b(), foot.b()),
                shade(top.a(), foot.a()),
            ];
            let cover_y = edge(y, rect.top(), rect.bottom());
            for &x in &xs {
                let fx = ((x - rect.left()) / rect.width()).clamp(0.0, 1.0);
                let alpha = (cover_y * edge(x, rect.left(), rect.right())).clamp(0.0, 1.0);
                let [r, g, b, a] = shade.map(|v| (v * alpha).round() as u8);
                let color = Color32::from_rgba_premultiplied(r, g, b, a);
                // The foot is plain colour: egui's white texel.
                let at = if mesh.texture_id == egui::TextureId::default() {
                    egui::epaint::WHITE_UV
                } else {
                    pos2(uv.min.x + uv.width() * fx, uv.min.y + uv.height() * fy)
                };
                mesh.vertices.push(vertex(pos2(x, y), at, color));
            }
        }
        let row = xs.len() as u32;
        for j in 0..(ys.len() as u32).saturating_sub(1) {
            for i in 0..row.saturating_sub(1) {
                let a = j * row + i;
                mesh.add_triangle(a, a + 1, a + row + 1);
                mesh.add_triangle(a, a + row + 1, a + row);
            }
        }
        mesh
    };
    let mut meshes = vec![grid(mesh, &inside)];
    if foot.a() > 0 {
        meshes.push(grid(egui::Mesh::default(), &below));
    }
    meshes
}

/// The standard normal distribution's cumulative function (Abramowitz and
/// Stegun 7.1.26: within 1.5e-7).
fn gauss_cdf(z: f32) -> f32 {
    let x = f64::from(z) / std::f64::consts::SQRT_2;
    let t = 1.0 / (1.0 + 0.327_591_1 * x.abs());
    let poly = t
        * (0.254_829_592
            + t * (-0.284_496_736
                + t * (1.421_413_741 + t * (-1.453_152_027 + t * 1.061_405_429))));
    let erf = 1.0 - poly * (-x * x).exp();
    let erf = if x < 0.0 { -erf } else { erf };
    (0.5 * (1.0 + erf)) as f32
}

/// Paints the requested cover, keeping a softened thumbnail visible until it
/// is ready.
pub(super) fn paint_cover_with_thumbnail(
    ui: &Ui,
    palette: &Palette,
    sources: CoverSources<'_>,
    rect: Rect,
    radius: f32,
    fallback: Icon,
    art: Option<&crate::images::ArtLoader>,
) {
    if !ui.is_rect_visible(rect) {
        return;
    }
    let round = radius >= rect.width() / 2.0 - 0.5;
    let effective_radius =
        if !round && crate::native_theme::active().is_some_and(|nt| nt.corners.card <= 0.5) {
            0.0
        } else {
            radius
        };
    let corner = CornerRadius::same(effective_radius.clamp(0.0, 255.0).round() as u8);
    // A blur is in points in the theme and in the copy's pixels in its
    // name: the same copy serves every cover blurred alike at this scale.
    let scaled = sources
        .filter
        .and_then(|f| f.at_scale(ui.ctx().pixels_per_point()));
    let at = |url| CoverAt {
        url,
        rect,
        corner,
        filter: scaled.as_ref(),
        held: sources.held,
    };
    // A copy at this size, or while it is made, the nearest copy of the
    // same artwork already on the GPU.
    let loaded = sources.requested.is_some_and(|url| {
        paint_cover_url(ui, at(url), art, false)
            || paint_nearest_copy(ui, at(url), art)
            || (sources.held && paint_held_copy(ui, at(url)))
    }) || sources
        .previous
        .is_some_and(|url| paint_ready_cover_url(ui, at(url), art))
        || sources.softened.is_some_and(|texture| {
            paint_cover_texture(
                ui,
                egui::load::SizedTexture::from_handle(texture),
                rect,
                corner,
                sources.align_thumbnail,
            );
            true
        })
        || sources
            .thumbnail
            .is_some_and(|url| paint_cover_url(ui, at(url), art, sources.align_thumbnail));
    if !loaded {
        let painter = ui.painter();
        let fill = if palette.dark {
            palette.surface_hover
        } else {
            palette.surface_active
        };
        if radius >= rect.width() / 2.0 - 0.5 {
            painter.circle_filled(rect.center(), rect.width() / 2.0, fill);
        } else {
            painter.rect_filled(rect, corner, fill);
        }
        let icon_size = (rect.width() * 0.42).clamp(12.0, 64.0);
        theme::paint_icon(ui, fallback, rect, icon_size, palette.dim);
    }
}

/// A cover to paint: its artwork, where it goes, and its corners.
#[derive(Clone, Copy)]
struct CoverAt<'a> {
    url: &'a str,
    rect: Rect,
    corner: CornerRadius,
    filter: Option<&'a crate::css_filter::ColorFilter>,
    held: bool,
}

/// Where the copy last drawn for a themed cover of `url` at this size is
/// remembered.
fn held_id(cover: &CoverAt<'_>) -> egui::Id {
    egui::Id::new((
        "cover-held",
        cover.url,
        cover.rect.width().round() as i32,
        cover.rect.height().round() as i32,
    ))
}

/// Paints the copy last drawn for this themed cover, whatever its colours,
/// while the copy now asked for is made.
fn paint_held_copy(ui: &Ui, cover: CoverAt<'_>) -> bool {
    let Some(uri) = ui
        .ctx()
        .data(|data| data.get_temp::<String>(held_id(&cover)))
    else {
        return false;
    };
    let image = egui::Image::new(uri.as_str())
        .texture_options(crate::images::COVER_TEXTURE)
        .show_loading_spinner(false);
    let Ok(egui::load::TexturePoll::Ready { texture }) =
        image.load_for_size(ui.ctx(), cover.rect.size())
    else {
        return false;
    };
    paint_cover_texture(ui, texture, cover.rect, cover.corner, false);
    true
}

/// Paints `cover`'s artwork only if it needs no wait on the network: a
/// copy made from bytes already loaded, or one already on the GPU.
fn paint_ready_cover_url(
    ui: &Ui,
    cover: CoverAt<'_>,
    art: Option<&crate::images::ArtLoader>,
) -> bool {
    art.is_some_and(|art| art.is_ready(cover.url)) && paint_cover_url(ui, cover, art, false)
        || paint_nearest_copy(ui, cover, art)
}

/// The size of the copy of a cover drawn at `rect`.
fn cover_copy_pixels(ui: &Ui, rect: Rect) -> u32 {
    crate::images::cover_pixels(rect.width().max(rect.height()) * ui.ctx().pixels_per_point())
}

/// Paints the copy of `cover`'s artwork already on the GPU that is nearest
/// the size it is drawn at, without asking for one to be made. The artwork
/// loader's bytes may be on their way back from the disk for another size
/// meanwhile; the copy is the texture egui already holds.
fn paint_nearest_copy(ui: &Ui, cover: CoverAt<'_>, art: Option<&crate::images::ArtLoader>) -> bool {
    let Some(art) = art else {
        return false;
    };
    let Some(uri) = art.nearest_copy(cover.url, cover_copy_pixels(ui, cover.rect), cover.filter)
    else {
        return false;
    };
    let image = egui::Image::new(uri.as_str())
        .texture_options(crate::images::COVER_TEXTURE)
        .show_loading_spinner(false);
    let Ok(egui::load::TexturePoll::Ready { texture }) =
        image.load_for_size(ui.ctx(), cover.rect.size())
    else {
        return false;
    };
    art.touch(cover.url);
    let [width, height] = [texture.size.x, texture.size.y].map(|side| side.round() as usize);
    art.note_texture(cover.url, &uri, width, height);
    paint_cover_texture(ui, texture, cover.rect, cover.corner, false);
    true
}

/// How long after it was last the playing song's the last song's cover may
/// stand in for the next one's: long enough for a cover to load, short enough
/// that one which cannot be had, or a song after a gap, shows the placeholder.
const PLAYING_COVER_HOLD: f64 = 2.0;

/// The playing song's cover last shown whole in one place, and the input
/// time it was last the one asked for there.
#[derive(Clone)]
struct ShownCover {
    url: std::sync::Arc<str>,
    seen: f64,
}

/// The cover that stands in for `url`'s while it loads: the last one shown,
/// if it was another song's and it was the one asked for a moment ago.
fn stand_in(
    shown: Option<&ShownCover>,
    url: Option<&str>,
    now: f64,
) -> Option<std::sync::Arc<str>> {
    let shown = shown?;
    (url.is_some_and(|url| *shown.url != *url) && now - shown.seen < PLAYING_COVER_HOLD)
        .then(|| std::sync::Arc::clone(&shown.url))
}

/// Paints the playing song's cover. A new song's cover still being made
/// keeps the last song's in its place for a moment, so a change of song
/// does not pass through the placeholder. `key` tells apart the places that
/// show it.
#[expect(clippy::too_many_arguments)]
pub fn playing_cover(
    ui: &mut Ui,
    palette: &Palette,
    art: &crate::images::ArtLoader,
    key: &str,
    url: Option<&str>,
    rect: Rect,
    radius: f32,
    style: Option<&super::plugin_dom::CoverStyle>,
) {
    let id = egui::Id::new(("playing-cover", key));
    let now = ui.input(|input| input.time);
    let shown = ui.ctx().data(|data| data.get_temp::<ShownCover>(id));
    let previous = stand_in(shown.as_ref(), url, now);
    // A theme's rules for the picture: corners, shadows, opacity, and a
    // `filter` (colours, blur) on the copy drawn.
    let radius = style.and_then(|s| s.radius).unwrap_or(radius);
    if let Some(style) = style {
        let round = radius >= rect.width() / 2.0 - 0.5;
        let effective_radius =
            if !round && crate::native_theme::active().is_some_and(|nt| nt.corners.card <= 0.5) {
                0.0
            } else {
                radius
            };
        let corner = CornerRadius::same(effective_radius.clamp(0.0, 255.0).round() as u8);
        for shadow in &style.shadows {
            ui.painter()
                .add(super::plugin_dom::outer_shadow_shape(rect, corner, *shadow));
        }
    }
    let child;
    let target: &Ui = match style {
        Some(style) => {
            let mut themed = ui.new_child(UiBuilder::new().max_rect(rect));
            themed.multiply_opacity(style.opacity.clamp(0.0, 1.0));
            child = themed;
            &child
        }
        None => ui,
    };
    paint_cover_with_thumbnail(
        target,
        palette,
        CoverSources {
            requested: url,
            previous: previous.as_deref(),
            filter: style.and_then(|s| s.filter.as_ref()),
            held: style.is_some(),
            ..Default::default()
        },
        rect,
        radius,
        Icon::Music,
        Some(art),
    );
    // Remembered while its own cover has a copy, from the frame it shows.
    if let Some(url) = url
        && art.has_copy(url)
    {
        let url = match shown {
            Some(shown) if *shown.url == *url => shown.url,
            _ => std::sync::Arc::from(url),
        };
        ui.ctx()
            .data_mut(|data| data.insert_temp(id, ShownCover { url, seen: now }));
    }
}

/// Paints `cover`'s artwork from a copy scaled on the CPU to the pixels it
/// covers, so the GPU holds no more than the screen shows and fine detail
/// survives. Artwork that is not fetched over the network is drawn as it is.
fn paint_cover_url(
    ui: &Ui,
    cover: CoverAt<'_>,
    art: Option<&crate::images::ArtLoader>,
    shift_thumbnail: bool,
) -> bool {
    let CoverAt {
        url,
        rect,
        corner,
        filter,
        held,
    } = cover;
    let overridden = crate::ui::plugin_dom::image_override(url);
    let url = overridden.as_deref().unwrap_or(url);
    if let Some(art) = art {
        art.touch(url);
    }
    let scaled = (url.starts_with("https://") || url.starts_with("http://")).then(|| {
        let pixels = cover_copy_pixels(ui, rect);
        match filter {
            Some(filter) => crate::images::filtered_uri(url, pixels, filter),
            None => crate::images::scaled_uri(url, pixels),
        }
    });
    let uri = scaled.as_deref().unwrap_or(url);
    let options = if scaled.is_some() {
        crate::images::COVER_TEXTURE
    } else {
        crate::images::COVER_UNSCALED
    };
    let image = egui::Image::new(uri)
        .texture_options(options)
        .show_loading_spinner(false);
    let Ok(egui::load::TexturePoll::Ready { texture }) = image.load_for_size(ui.ctx(), rect.size())
    else {
        return false;
    };
    match art {
        Some(art) => {
            let [width, height] =
                [texture.size.x, texture.size.y].map(|side| side.round() as usize);
            // Only on the frame this copy's texture first appears: the same
            // artwork can be wanted at another size, a row's and a page
            // header's, and releasing the bytes on every frame of the one
            // already made would snatch them from the other each time they
            // came back from the disk, so it never got made.
            if art.note_texture(url, uri, width, height) {
                art.release_bytes(url);
                crate::images::forget_decoded(ui.ctx(), uri);
            }
        }
        // Nothing tracks this cover's copies, so let go of the decoded one
        // as soon as egui holds the texture.
        None => crate::images::forget_decoded(ui.ctx(), uri),
    }
    if held {
        let id = held_id(&cover);
        ui.ctx().data_mut(|data| {
            let same = data.get_temp::<String>(id).is_some_and(|prev| prev == uri);
            if !same {
                data.insert_temp(id, uri.to_string());
            }
        });
    }
    paint_cover_texture(ui, texture, rect, corner, shift_thumbnail);
    true
}

fn paint_cover_texture(
    ui: &Ui,
    texture: egui::load::SizedTexture,
    rect: Rect,
    corner: CornerRadius,
    shift_thumbnail: bool,
) {
    let image_aspect = texture.size.x / texture.size.y;
    let rect_aspect = rect.width() / rect.height();
    let mut uv = if image_aspect > rect_aspect {
        let visible_width = rect_aspect / image_aspect;
        let inset = (1.0 - visible_width) / 2.0;
        Rect::from_min_max(pos2(inset, 0.0), pos2(1.0 - inset, 1.0))
    } else {
        let visible_height = image_aspect / rect_aspect;
        let inset = (1.0 - visible_height) / 2.0;
        Rect::from_min_max(pos2(0.0, inset), pos2(1.0, 1.0 - inset))
    };
    if shift_thumbnail {
        // TIDAL's larger rendition lands about one thumbnail texel down
        // and right. Crop the preview's last row and column so it starts in
        // that same position and holds still when the full cover replaces it.
        uv.max -= uv.size() / 64.0;
    }
    egui::Image::new(texture)
        .uv(uv)
        .corner_radius(corner)
        .paint_at(ui, rect);
}

/// A soft drop shadow under a cover or card.
pub fn paint_shadow(ui: &Ui, palette: &Palette, rect: Rect, radius: f32) {
    if !palette.dark {
        return;
    }
    let shadow = egui::epaint::Shadow {
        offset: [0, 10],
        blur: 28,
        spread: 0,
        color: Color32::from_black_alpha(120),
    };
    ui.painter()
        .add(shadow.as_shape(rect, CornerRadius::same(radius as u8)));
}

/// Multiplies the pictures painted from `start` to `end` on `ui`'s layer by
/// a colour running from `top` at `rect`'s top to `bottom` at its foot (CSS
/// `background-blend-mode: multiply` of a gradient over a picture). A plain
/// box becomes a mesh, so the colour can change down it.
pub(super) fn multiply_painted(
    ui: &Ui,
    start: egui::layers::ShapeIdx,
    end: egui::layers::ShapeIdx,
    rect: Rect,
    top: Color32,
    bottom: Color32,
) {
    let at = |y: f32| {
        let t = ((y - rect.top()) / rect.height().max(1.0)).clamp(0.0, 1.0);
        top.lerp_to_gamma(bottom, t)
    };
    fn times(a: Color32, b: Color32) -> Color32 {
        let m = |x: u8, y: u8| ((u16::from(x) * u16::from(y) + 127) / 255) as u8;
        Color32::from_rgba_premultiplied(
            m(a.r(), b.r()),
            m(a.g(), b.g()),
            m(a.b(), b.b()),
            m(a.a(), b.a()),
        )
    }
    let tint_mesh = |mesh: &mut egui::Mesh| {
        for y in [rect.top(), rect.bottom()] {
            cut_along(mesh, y);
        }
        for v in &mut mesh.vertices {
            v.color = times(v.color, at(v.pos.y));
        }
    };
    fn tint(shape: &mut egui::Shape, tint_mesh: &dyn Fn(&mut egui::Mesh)) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter_mut().for_each(|s| tint(s, tint_mesh)),
            egui::Shape::Mesh(mesh) => tint_mesh(std::sync::Arc::make_mut(mesh)),
            egui::Shape::Rect(r) if r.corner_radius == CornerRadius::ZERO => {
                let mut mesh = egui::Mesh::default();
                if let Some(brush) = &r.brush {
                    mesh.texture_id = brush.fill_texture_id;
                    mesh.add_rect_with_uv(r.rect, brush.uv, r.fill);
                } else {
                    mesh.add_colored_rect(r.rect, r.fill);
                }
                tint_mesh(&mut mesh);
                *shape = egui::Shape::mesh(mesh);
            }
            _ => {}
        }
    }
    if end.0 <= start.0 {
        return;
    }
    let layer = ui.layer_id();
    ui.ctx().graphics_mut(|graphics| {
        let list = graphics.entry(layer);
        for index in start.0..end.0 {
            list.mutate_shape(egui::layers::ShapeIdx(index), |clipped| {
                tint(&mut clipped.shape, &tint_mesh)
            });
        }
    });
}

/// Cuts the triangles of `mesh` that cross the height `y` along it, so that
/// a colour running down the mesh can turn there.
fn cut_along(mesh: &mut egui::Mesh, y: f32) {
    let crosses = |mesh: &egui::Mesh, corners: &[u32]| {
        let ys = || corners.iter().map(|i| mesh.vertices[*i as usize].pos.y);
        ys().any(|v| v < y - 0.01) && ys().any(|v| v > y + 0.01)
    };
    let (triangles, _) = mesh.indices.as_chunks::<3>();
    if !triangles.iter().any(|c| crosses(mesh, c)) {
        return;
    }
    let indices = std::mem::take(&mut mesh.indices);
    for corners in indices.as_chunks::<3>().0 {
        if !crosses(mesh, corners) {
            mesh.indices.extend(corners);
            continue;
        }
        let (above, below): (Vec<u32>, Vec<u32>) = corners
            .iter()
            .partition(|i| mesh.vertices[**i as usize].pos.y <= y);
        let (alone, pair) = if above.len() == 1 {
            (above[0], below)
        } else {
            (below[0], above)
        };
        let mut cut = |other: u32| {
            let (a, b) = (mesh.vertices[alone as usize], mesh.vertices[other as usize]);
            let t = (y - a.pos.y) / (b.pos.y - a.pos.y);
            mesh.vertices.push(egui::epaint::Vertex {
                pos: a.pos.lerp(b.pos, t),
                uv: a.uv.lerp(b.uv, t),
                color: a.color.lerp_to_gamma(b.color, t),
            });
            mesh.vertices.len() as u32 - 1
        };
        let (left, right) = (cut(pair[0]), cut(pair[1]));
        mesh.indices.extend([alone, left, right]);
        mesh.indices.extend([left, pair[0], pair[1]]);
        mesh.indices.extend([left, pair[1], right]);
    }
}

/// Fills `rect` with a vertical gradient from `top` to `bottom`.
pub fn paint_vertical_gradient(ui: &Ui, rect: Rect, top: Color32, bottom: Color32) {
    paint_vertical_gradient_rounded(ui, rect, CornerRadius::ZERO, top, bottom);
}

pub fn paint_vertical_gradient_rounded(
    ui: &Ui,
    rect: Rect,
    corner: CornerRadius,
    top: Color32,
    bottom: Color32,
) {
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.left_top(), top);
    mesh.colored_vertex(rect.right_top(), top);
    mesh.colored_vertex(rect.right_bottom(), bottom);
    mesh.colored_vertex(rect.left_bottom(), bottom);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    let mesh = if corner == CornerRadius::ZERO {
        mesh
    } else {
        super::plugin_dom::clip_mesh_rounded(&mesh, rect, corner)
    };
    ui.painter().add(egui::Shape::mesh(mesh));
}

/// Lays out only the rows that intersect the visible area of the enclosing
/// scroll view. Every row must occupy exactly `row_height`.
pub fn virtual_rows(
    ui: &mut Ui,
    count: usize,
    row_height: f32,
    mut row: impl FnMut(&mut Ui, usize),
) {
    if count == 0 {
        return;
    }
    let previous_spacing = ui.spacing().item_spacing;
    ui.spacing_mut().item_spacing.y = 0.0;
    let clip = ui.clip_rect();
    let start_y = ui.cursor().top();
    let width = ui.available_width();
    // Retain a neighbour on either side so Tab can focus it and scroll it in.
    let first = (((clip.top() - start_y) / row_height).floor().max(0.0) as usize)
        .min(count)
        .saturating_sub(1);
    let last = (((clip.bottom() - start_y) / row_height).ceil().max(0.0) as usize + 1).min(count);
    if first > 0 {
        ui.allocate_space(vec2(width, first as f32 * row_height));
    }
    for index in first..last {
        row(ui, index);
    }
    if last < count {
        ui.allocate_space(vec2(width, (count - last) as f32 * row_height));
    }
    ui.spacing_mut().item_spacing = previous_spacing;
}

/// A wrapping grid of cards, laid out row by row so only visible cards are
/// measured and painted.
pub fn virtual_wrapped_cards(
    ui: &mut Ui,
    count: usize,
    card_height: f32,
    mut card: impl FnMut(&mut Ui, usize),
) {
    if count == 0 {
        return;
    }
    let spacing = CARD_GAP;
    let row_width = ui.available_width();
    let cards_per_row = card_columns(row_width);
    set_card_width(ui, card_width_for(row_width));
    let row_count = count.div_ceil(cards_per_row);
    // CARD_GAP is already in the row height. Do not also inherit item_spacing.y.
    let previous_spacing = ui.spacing().item_spacing;
    ui.spacing_mut().item_spacing.y = 0.0;
    let grid_id = ui.unique_id().with("virtual-card");
    virtual_rows(ui, row_count, card_height + CARD_GAP, |ui, row| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(spacing, CARD_GAP);
            let start = row * cards_per_row;
            let end = (start + cards_per_row).min(count);
            for index in start..end {
                ui.scope_builder(UiBuilder::new().id(grid_id.with(index)), |ui| {
                    card(ui, index);
                });
            }
        });
        ui.allocate_space(vec2(row_width, CARD_GAP));
    });
    ui.spacing_mut().item_spacing = previous_spacing;
}

/// Asks for the next page when the user scrolls near the end of a list.
pub fn load_more_when_near_end(ui: &Ui, app: &mut App, page: Page, can_load: bool) {
    if !can_load {
        return;
    }
    let clip = ui.clip_rect();
    let cursor = ui.cursor().top();
    if cursor - clip.bottom() < 900.0 {
        app.actions.push(Action::LoadMore(page));
    }
}

/// One entry in a popup menu. Closes the menu when chosen.
pub fn menu_item(ui: &mut Ui, palette: &Palette, icon: Option<Icon>, label: &str) -> bool {
    menu_item_enabled(ui, palette, icon, label, true)
}

pub fn menu_item_enabled(
    ui: &mut Ui,
    palette: &Palette,
    icon: Option<Icon>,
    label: &str,
    enabled: bool,
) -> bool {
    menu_item_response(ui, palette, icon, label, enabled, false).1
}

/// A menu item that may be highlighted as the keyboard's choice, as the
/// pointer would highlight it. Returns its response and whether it was
/// clicked.
fn menu_item_response(
    ui: &mut Ui,
    palette: &Palette,
    icon: Option<Icon>,
    label: &str,
    enabled: bool,
    highlighted: bool,
) -> (egui::Response, bool) {
    menu_row(ui, palette, icon, label, enabled, highlighted, true)
}

/// A menu entry. TIDAL's are text only, 42 high, the label 12-point
/// semibold white 12 in; the pointer's row turns white 15 % at once (its
/// `transition: all 0s`). `close` leaves the menu open when it is false.
pub(crate) fn menu_row(
    ui: &mut Ui,
    palette: &Palette,
    icon: Option<Icon>,
    label: &str,
    enabled: bool,
    highlighted: bool,
    close: bool,
) -> (egui::Response, bool) {
    menu_row_tinted(ui, palette, icon, label, enabled, highlighted, close, None)
}

/// [`menu_row`] with its own label colour (the avatar menu's red Log out).
#[allow(clippy::too_many_arguments)]
pub(crate) fn menu_row_tinted(
    ui: &mut Ui,
    palette: &Palette,
    icon: Option<Icon>,
    label: &str,
    enabled: bool,
    highlighted: bool,
    close: bool,
    tint: Option<Color32>,
) -> (egui::Response, bool) {
    menu_row_tinted_with_pad(
        ui,
        palette,
        icon,
        label,
        enabled,
        highlighted,
        close,
        tint,
        0.0,
        1,
    )
}

/// [`menu_row_tinted`] with optional extra leading indent (e.g. for a custom
/// plugin SVG icon drawn at the row's left edge), whose label may have up to
/// `lines` lines.
#[allow(clippy::too_many_arguments)]
pub(crate) fn menu_row_tinted_with_pad(
    ui: &mut Ui,
    palette: &Palette,
    icon: Option<Icon>,
    label: &str,
    enabled: bool,
    highlighted: bool,
    close: bool,
    tint: Option<Color32>,
    leading_pad: f32,
    lines: usize,
) -> (egui::Response, bool) {
    let row = MenuRow {
        disabled: !enabled,
        ..MenuRow::default()
    };
    if let Some(gone) = super::plugin_dom::menu_row_gone(ui, palette, label, row) {
        return (gone, false);
    }
    super::plugin_dom::menu_row_start(ui, palette);
    // The words a plugin wrote over the row's DOM label (a translation);
    // the DOM keeps the native label.
    let native = label;
    let label = super::plugin_dom::next_menu_label(ui, native);
    let label = label.as_ref();
    let lines: Vec<&str> = if lines > 1 {
        label.lines().take(lines).collect()
    } else {
        vec![label]
    };
    // The rows of a label of more than one line (TIDAL: 18 points each).
    let more = MENU_LINE_HEIGHT * lines.len().saturating_sub(1) as f32;
    let need = ui
        .painter()
        .layout_no_wrap(
            label.to_string(),
            super::plugin_dom::menu_text_font(),
            palette.text,
        )
        .size()
        .x
        + 24.0
        + leading_pad;
    let width = menu_row_width(ui, need);
    let (rect, response) = ui.allocate_exact_size(
        vec2(width, MENU_ITEM_HEIGHT + more),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    if ui.is_rect_visible(rect) {
        // A theme's rules for the row (`._actionItem_ { background;
        // border-radius }`, its `:hover`, `_actionTextInner_ { color }`).
        let themed = super::plugin_dom::next_menu_row_style(ui);
        let mut corner = native_button_radius(9);
        if let Some(radius) = themed.and_then(|s| s.radius) {
            corner = CornerRadius::same(radius.clamp(0.0, 255.0).round() as u8);
        }
        if let Some(fill) = themed.and_then(|s| s.fill) {
            if fill.a() > 0 && enabled {
                ui.painter().rect_filled(rect, corner, fill);
            }
        } else if (response.hovered() || highlighted) && enabled {
            ui.painter()
                .rect_filled(rect, corner, action_hover(palette));
        }
        let color = if !enabled {
            menu_disabled_color(palette)
        } else {
            let bg = effective_menu_bg(palette);
            tint.or(themed.and_then(|s| s.color))
                .and_then(|c| super::plugin_dom::readable_text(c, Color32::TRANSPARENT, bg))
                .unwrap_or_else(|| menu_text_color(palette))
        };
        // TIDAL's menus are text only.
        let _ = icon;
        let x = rect.left() + 12.0 + leading_pad;
        for (i, line) in lines.iter().enumerate() {
            let y = rect.center().y - more / 2.0 + MENU_LINE_HEIGHT * i as f32;
            // A playlist can be named a paragraph; the label ends at the
            // menu's edge instead of running past it.
            let galley = crate::bidi::layout(
                ui.painter(),
                line,
                super::plugin_dom::menu_text_font(),
                color,
                (rect.right() - 12.0 - x).max(0.0),
                1,
                Some(crate::bidi::ELLIPSIS),
            );
            let text_rect = Rect::from_min_max(
                pos2(x, y - galley.size().y / 2.0),
                pos2(rect.right() - 12.0, y + galley.size().y / 2.0),
            );
            ui.painter()
                .galley(crate::bidi::galley_pos(text_rect, &galley), galley, color);
        }
    }
    response.widget_info(|| {
        let mut info =
            egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled && ui.is_enabled(), label);
        if highlighted {
            info.selected = Some(true);
        }
        info
    });
    theme::focus_ring(ui, &response);
    if enabled {
        crate::autoscroll::row(ui, &response);
    }
    // Luna's `[data-test=contextmenu]` items.
    let by_script = super::plugin_dom::menu_row(ui, native, row, &response);
    let clicked = by_script || (enabled && response.clicked());
    if clicked && close {
        ui.close();
    }
    (response, clicked)
}

/// A choice in a sort list: its label, and the accent check TIDAL ends the
/// chosen row with.
pub(crate) fn menu_choice(ui: &mut Ui, palette: &Palette, label: &str, selected: bool) -> bool {
    let palette = &menu_palette(palette);
    let (response, clicked) = menu_row(ui, palette, None, label, true, false, true);
    if selected && ui.is_rect_visible(response.rect) {
        let at = pos2(response.rect.right() - 16.0, response.rect.center().y);
        theme::paint_icon(
            ui,
            Icon::Check,
            Rect::from_center_size(at, Vec2::splat(16.0)),
            16.0,
            palette.accent,
        );
    }
    clicked
}

/// An entry with its icon in front: TIDAL's create menu (a note with a plus,
/// a folder with a plus), the 16-point glyph 16 in and the label 44 in.
pub(crate) fn menu_icon_row(ui: &mut Ui, palette: &Palette, icon: Icon, label: &str) -> bool {
    let row = MenuRow {
        icon: Some(icon),
        ..MenuRow::default()
    };
    if super::plugin_dom::menu_row_gone(ui, palette, label, row).is_some() {
        return false;
    }
    super::plugin_dom::menu_row_start(ui, palette);
    let native = label;
    let label = super::plugin_dom::next_menu_label(ui, native);
    let label = label.as_ref();
    let need = ui
        .painter()
        .layout_no_wrap(label.to_string(), theme::semibold(12.0), palette.text)
        .size()
        .x
        + 44.0
        + 12.0;
    let width = menu_row_width(ui, need);
    let (rect, response) = ui.allocate_exact_size(vec2(width, MENU_ITEM_HEIGHT), Sense::click());
    if ui.is_rect_visible(rect) {
        // TIDAL 2.46.0's create menu rows are its context menu's rows
        // (`div._actionItem_ > button > span._extraLeftIconContainer_ >
        // svg._icon_`, `span._actionTextInner_`, captured): the hovered one
        // is TIDAL's white wash or a theme's `:hover` rule, the icon and
        // words take a theme's rules for menu icons and words (Cotton Candy
        // Nights' black).
        if response.hovered() {
            super::plugin_dom::paint_menu_hover(ui, rect, action_hover(palette));
        }
        let words = menu_text_color(palette);
        let glyph = menu_leading_icon_color(palette, words);
        theme::paint_icon(
            ui,
            icon,
            Rect::from_center_size(
                pos2(rect.left() + 16.0 + 8.0, rect.center().y),
                Vec2::splat(16.0),
            ),
            16.0,
            glyph,
        );
        let x = rect.left() + 44.0;
        let galley = crate::bidi::layout(
            ui.painter(),
            label,
            theme::semibold(12.0),
            words,
            (rect.right() - 12.0 - x).max(0.0),
            1,
            Some(crate::bidi::ELLIPSIS),
        );
        let text_rect = Rect::from_min_max(
            pos2(x, rect.center().y - galley.size().y / 2.0),
            pos2(rect.right() - 12.0, rect.center().y + galley.size().y / 2.0),
        );
        ui.painter()
            .galley(crate::bidi::galley_pos(text_rect, &galley), galley, words);
    }
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), label)
    });
    theme::focus_ring(ui, &response);
    crate::autoscroll::row(ui, &response);
    let clicked = super::plugin_dom::menu_row(ui, native, row, &response) || response.clicked();
    if clicked {
        ui.close();
    }
    clicked
}

/// One entry in a popup menu that opens a child submenu.
pub fn menu_submenu<R>(
    ui: &mut Ui,
    palette: &Palette,
    icon: Option<Icon>,
    label: &str,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> Option<egui::InnerResponse<R>> {
    submenu(ui, palette, icon, label, None, add_contents)
}

/// A submenu that holds a field to type in. A click inside it focuses the
/// field or scrolls its list instead of closing the menu; its entries still
/// close the menu when chosen.
pub(crate) fn menu_submenu_with_field<R>(
    ui: &mut Ui,
    palette: &Palette,
    icon: Option<Icon>,
    label: &str,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> Option<egui::InnerResponse<R>> {
    submenu(
        ui,
        palette,
        icon,
        label,
        Some(egui::PopupCloseBehavior::CloseOnClickOutside),
        add_contents,
    )
}

fn submenu<R>(
    ui: &mut Ui,
    palette: &Palette,
    icon: Option<Icon>,
    label: &str,
    close_behavior: Option<egui::PopupCloseBehavior>,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> Option<egui::InnerResponse<R>> {
    let row = MenuRow {
        opens: true,
        ..MenuRow::default()
    };
    if super::plugin_dom::menu_row_gone(ui, palette, label, row).is_some() {
        return None;
    }
    super::plugin_dom::menu_row_start(ui, palette);
    let native = label;
    let label = super::plugin_dom::next_menu_label(ui, native);
    let label = label.as_ref();
    let need = ui
        .painter()
        .layout_no_wrap(label.to_string(), theme::semibold(12.0), palette.text)
        .size()
        .x
        + 24.0
        + 22.0;
    let width = menu_row_width(ui, need);
    let (rect, response) = ui.allocate_exact_size(vec2(width, MENU_ITEM_HEIGHT), Sense::click());
    let is_in_menu = egui::menu::is_in_menu(ui);
    let submenu_id = egui::menu::SubMenu::id_from_widget_id(response.id);
    let is_open = if is_in_menu {
        egui::menu::MenuState::from_ui(ui, |state, _| state.open_item == Some(submenu_id))
    } else {
        crate::ui::widgets::menu_popup(&response).is_open()
    };

    if ui.is_rect_visible(rect) {
        if response.hovered() || is_open {
            super::plugin_dom::paint_menu_hover(ui, rect, action_hover(palette));
        }
        // As the menu's other words: a theme's rule for TIDAL's row words,
        // else its contrast token checked against the effective menu surface.
        let color = menu_text_color(palette);
        // TIDAL's menus are text only, a grey 16-point chevron 8 from the
        // row's end closing a submenu (a theme's fill for it, else TIDAL's
        // grey).
        let _ = icon;
        let chevron_color = menu_chevron_color(palette);
        let x = rect.left() + 12.0;
        let arrow_width = 16.0;
        let chevron = if ui.layout().prefer_right_to_left() {
            Icon::ChevronLeft
        } else {
            Icon::ChevronRight
        };
        theme::paint_icon(
            ui,
            chevron,
            Rect::from_center_size(
                pos2(rect.right() - 8.0 - 8.0, rect.center().y),
                Vec2::splat(16.0),
            ),
            12.0,
            chevron_color,
        );

        let max_text_width = (rect.right() - 12.0 - arrow_width - 6.0 - x).max(0.0);
        let galley = crate::bidi::layout(
            ui.painter(),
            label,
            theme::semibold(12.0),
            color,
            max_text_width,
            1,
            Some(crate::bidi::ELLIPSIS),
        );
        let text_rect = Rect::from_min_max(
            pos2(x, rect.center().y - galley.size().y / 2.0),
            pos2(
                rect.right() - 12.0 - arrow_width - 6.0,
                rect.center().y + galley.size().y / 2.0,
            ),
        );
        ui.painter()
            .galley(crate::bidi::galley_pos(text_rect, &galley), galley, color);
    }
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), label)
    });
    theme::focus_ring(ui, &response);
    // Luna: TIDAL's row that opens it (`button[data-test=add-to-playlist]`,
    // `[data-test=share]`).
    let by_script = super::plugin_dom::menu_row(ui, native, row, &response);
    let add_contents = |ui: &mut Ui| {
        let shown = add_contents(ui);
        super::plugin_dom::submenu_end(ui);
        shown
    };
    let mut config = egui::menu::MenuConfig::find(ui);
    if let Some(close_behavior) = close_behavior {
        config = config.close_behavior(close_behavior);
    }
    if is_in_menu {
        if by_script {
            egui::menu::MenuState::from_ui(ui, |state, _| state.open_item = Some(submenu_id));
        }
        // egui draws the submenu's frame from the style: the box of the menu
        // it comes out of, as TIDAL's.
        let style = std::sync::Arc::clone(ui.style());
        let menu = if super::plugin_dom::submenu_box_look().is_some() {
            // Marked while a theme gives TIDAL's submenu box a look, which is
            // laid into it at the frame's end (Cotton Candy Nights' gradient).
            let menu = menu_box(palette);
            super::plugin_dom::note_menu_fill(menu.fill);
            super::plugin_dom::marked(menu, super::plugin_dom::SUBMENU_BOX_MARK)
        } else {
            super::theme_boxes::menu(menu_box(palette))
        };
        let own = ui.style_mut();
        own.spacing.menu_margin = menu.inner_margin;
        own.visuals.menu_corner_radius = menu.corner_radius;
        own.visuals.popup_shadow = menu.shadow;
        own.visuals.window_stroke = menu.stroke;
        own.visuals.window_fill = menu.fill;
        let shown = egui::menu::SubMenu::new()
            .config(config)
            .show(ui, &response, add_contents);
        ui.set_style(style);
        shown
    } else {
        crate::ui::widgets::menu_popup(&response)
            .close_behavior(config.close_behavior)
            .style(config.style.clone())
            .info(
                egui::UiStackInfo::new(egui::UiKind::Menu)
                    .with_tag_value(egui::menu::MenuConfig::MENU_CONFIG_TAG, config),
            )
            .show(add_contents)
    }
}

pub fn menu_separator(ui: &mut Ui, palette: &Palette) {
    let palette = &menu_palette(palette);
    let (rect, _) = ui.allocate_exact_size(vec2(menu_row_width(ui, 0.0), 9.0), Sense::hover());
    ui.painter().hline(
        rect.x_range().shrink(6.0),
        rect.center().y,
        Stroke::new(1.0, palette.menu_separator()),
    );
}

/// The popup menu of `button`: where a plugin or theme places the open
/// menu's box ([`super::plugin_dom::menu_box_place`]), else under the
/// button as egui lays it. Anchors are clamped to the viewport with flip
/// alternatives so async plugin entries never clip off the screen.
pub fn menu_popup(button: &egui::Response) -> egui::Popup<'_> {
    if button.clicked() {
        super::plugin_dom::menu_begin();
    }
    let popup = egui::Popup::menu(button).close_behavior(menu_closing(&button.ctx));
    match super::plugin_dom::menu_box_place(button.rect) {
        Some(at) => {
            let bounds = button.ctx.content_rect().shrink(4.0);
            let pos = if bounds.is_positive() {
                pos2(
                    at.min.x.clamp(bounds.left(), bounds.right()),
                    at.min.y.clamp(bounds.top(), bounds.bottom()),
                )
            } else {
                at.min
            };
            popup
                .anchor(Rect::from_min_size(pos, Vec2::ZERO))
                .align(egui::RectAlign::BOTTOM_START)
                .align_alternatives(&[
                    egui::RectAlign::TOP_START,
                    egui::RectAlign::BOTTOM_END,
                    egui::RectAlign::TOP_END,
                ])
        }
        None => popup,
    }
}

/// Paints a native-themed card, modal, or popover background into a
/// pre-reserved painter slot (`ShapeIdx`) so GPU frosted-glass backdrop,
/// fill, shadow, and stroke render behind children whose final height was
/// not known upfront.
#[allow(clippy::too_many_arguments)]
pub(crate) fn paint_native_region_into(
    ui: &Ui,
    slot: egui::layers::ShapeIdx,
    rect: Rect,
    corners: CornerRadius,
    kind: crate::native_theme::RegionKind,
    nt: &crate::native_theme::ResolvedTheme,
    fallback_fill: Color32,
    fallback_stroke: Stroke,
    shadow: egui::epaint::Shadow,
) {
    let own = (nt.region(kind), nt.edge_of(kind));
    paint_native_box_into(
        ui,
        slot,
        rect,
        corners,
        own,
        fallback_fill,
        fallback_stroke,
        shadow,
    );
}

/// The box of a card whose words are the page's own, under them.
pub(crate) fn paint_page_card_into(
    ui: &Ui,
    slot: egui::layers::ShapeIdx,
    rect: Rect,
    corners: CornerRadius,
    nt: &crate::native_theme::ResolvedTheme,
    fallback_fill: Color32,
    fallback_stroke: Stroke,
) {
    let edge = nt.edge_of(crate::native_theme::RegionKind::Cards);
    let own = (&nt.regions.page_cards, edge);
    let shadow = egui::epaint::Shadow::NONE;
    paint_native_box_into(
        ui,
        slot,
        rect,
        corners,
        own,
        fallback_fill,
        fallback_stroke,
        shadow,
    );
}

#[allow(clippy::too_many_arguments)]
fn paint_native_box_into(
    ui: &Ui,
    slot: egui::layers::ShapeIdx,
    rect: Rect,
    corners: CornerRadius,
    (reg, edge): (&crate::native_theme::ResolvedRegion, RegionEdge),
    fallback_fill: Color32,
    fallback_stroke: Stroke,
    shadow: egui::epaint::Shadow,
) {
    let opacity = ui.painter().opacity();
    if opacity <= 0.0 {
        return;
    }
    let mut shapes = Vec::with_capacity(4);
    let gpu_glass = reg.backdrop.is_some() && super::backdrop::available();
    if shadow != egui::epaint::Shadow::NONE && (!reg.has_fill || reg.fill.a() >= 200 || !gpu_glass)
    {
        shapes.push(egui::Shape::from(shadow.as_shape(rect, corners)));
    }
    let painted_region = if reg.has_fill {
        if let (true, Some(bd)) = (gpu_glass, reg.backdrop.as_ref())
            && let Some(cb) = super::backdrop::shape(rect, corners, bd, opacity)
        {
            shapes.push(cb);
        }
        let fill = if reg.has_glass && !gpu_glass {
            let base = if reg.fill.a() < 24 {
                reg.fallback_fill.unwrap_or(reg.fill)
            } else {
                reg.fill
            };
            let [r, g, b, a] = base.to_srgba_unmultiplied();
            Color32::from_rgba_unmultiplied(r, g, b, a.max(235))
        } else {
            reg.fill
        };
        if fill.a() > 0 {
            shapes.push(egui::Shape::rect_filled(rect, corners, fill));
        }
        true
    } else {
        if fallback_fill.a() > 0 {
            shapes.push(egui::Shape::rect_filled(rect, corners, fallback_fill));
        }
        false
    };
    if painted_region || fallback_fill.a() > 0 {
        match edge {
            RegionEdge::Line(border) => shapes.push(edge_shape(rect, corners, border)),
            RegionEdge::Unsaid if fallback_stroke.color.a() > 0 => {
                let inside = egui::StrokeKind::Inside;
                shapes.push(egui::Shape::rect_stroke(
                    rect,
                    corners,
                    fallback_stroke,
                    inside,
                ));
            }
            _ => {}
        }
    }
    // `Painter::set` runs `transform_shape`, which multiplies every color in
    // `Shape::Vec` (fill, shadow, border) by `ui.painter().opacity()` once,
    // while `backdrop::shape` above takes `opacity` directly.
    ui.painter().set(slot, egui::Shape::Vec(shapes));
}

/// The context menu of `response`, where a right-click opens it.
pub fn context_popup(response: &egui::Response) -> egui::Popup<'_> {
    if response.secondary_clicked() {
        super::plugin_dom::menu_begin();
    }
    egui::Popup::context_menu(response).close_behavior(menu_closing(&response.ctx))
}

/// Show the popup menu of `button` only when the button was clicked or the
/// menu is already open, skipping [`menu_frame`] work while closed.
pub fn show_menu_popup(
    button: &egui::Response,
    id: Option<egui::Id>,
    palette: Palette,
    add_contents: impl FnOnce(&mut Ui),
) {
    let popup_id = id.unwrap_or_else(|| egui::Popup::default_response_id(button));
    if !button.clicked() && !egui::Popup::is_id_open(&button.ctx, popup_id) {
        return;
    }
    menu_popup(button)
        .id(popup_id)
        .frame(menu_frame(&palette))
        .show(|ui| {
            add_contents(ui);
            super::plugin_dom::menu_end(ui);
        });
}

/// Show a context menu for `response` only when secondary-clicked or already
/// open, skipping [`menu_frame`] work while closed.
pub fn show_context_menu(
    response: &egui::Response,
    id: Option<egui::Id>,
    palette: Palette,
    add_contents: impl FnOnce(&mut Ui),
) {
    let popup_id = id.unwrap_or_else(|| egui::Popup::default_response_id(response));
    if !response.secondary_clicked() && !egui::Popup::is_id_open(&response.ctx, popup_id) {
        return;
    }
    context_popup(response)
        .id(popup_id)
        .frame(menu_frame(&palette))
        .show(|ui| {
            add_contents(ui);
            super::plugin_dom::menu_end(ui);
        });
}

fn staying_row_id() -> egui::Id {
    egui::Id::new("menu-row-staying")
}

/// The pointer is over a menu row that a click leaves the menu open for.
pub(crate) fn menu_row_stays(ctx: &egui::Context) {
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| d.insert_temp(staying_row_id(), pass));
}

/// A click closes the menu, but one on a row that said it stays
/// ([`menu_row_stays`], in the pass before: the row is drawn after this).
fn menu_closing(ctx: &egui::Context) -> egui::PopupCloseBehavior {
    let over: Option<u64> = ctx.data(|d| d.get_temp(staying_row_id()));
    if over.is_some_and(|pass| pass + 1 >= ctx.cumulative_pass_nr()) {
        egui::PopupCloseBehavior::CloseOnClickOutside
    } else {
        egui::PopupCloseBehavior::CloseOnClick
    }
}

/// How far inside a menu's edge its rows start (TIDAL's 4).
pub const MENU_INSET: i8 = 4;

/// The page's `palette` as it is on menus and the popups like them.
pub(crate) fn menu_palette(palette: &Palette) -> Palette {
    super::plugin_dom::see_through_menu().unwrap_or_else(|| {
        super::on_region::palette(palette, crate::native_theme::RegionKind::Menu)
    })
}

/// TIDAL's box for its menus and their submenus: #2d2d2d, radius 12, 4
/// inside, a 0 4 20 black 30 % shadow, no border (the light theme keeps its
/// own surface). Under a native theme it is the theme's.
pub(crate) fn menu_box(palette: &Palette) -> egui::Frame {
    let palette = menu_palette(palette);
    let own = palette.menu_border();
    let (stroke, radius) = match crate::native_theme::active() {
        Some(nt) => (
            nt.edge_of(crate::native_theme::RegionKind::Menu)
                .stroke(own),
            nt.corners.popup.clamp(0.0, 255.0).round() as u8,
        ),
        None => (own, 12),
    };
    egui::Frame::new()
        .fill(palette.menu_bg())
        .stroke(stroke)
        .corner_radius(CornerRadius::same(radius))
        .inner_margin(egui::Margin::same(MENU_INSET))
        .shadow(egui::epaint::Shadow {
            offset: [0, 4],
            blur: 20,
            spread: 0,
            color: Color32::from_black_alpha(77),
        })
}

/// The frame every popup menu uses: `menu_box`, as plugins restyle it.
pub fn menu_frame(palette: &Palette) -> egui::Frame {
    let own = menu_box(palette);
    let frame = restyled_menu_frame(own);
    // The theme's box, whatever its corners are now.
    if frame == own.corner_radius(frame.corner_radius) {
        super::theme_boxes::menu(frame)
    } else {
        frame
    }
}

fn restyled_menu_frame(frame: egui::Frame) -> egui::Frame {
    let context_key = crate::luna::dom_anchors::keys::CONTEXT_MENU;
    let context_look = super::plugin_dom::anchor_look(context_key);
    let context_clear = context_look
        .as_ref()
        .is_some_and(|l| l.fill.is_some_and(|c| c.a() == 0))
        || super::plugin_dom::clears_fill(context_key);
    let context_fill = if context_clear {
        Color32::TRANSPARENT
    } else {
        context_look
            .as_ref()
            .and_then(|l| l.fill)
            .filter(|c| c.a() > 0)
            .unwrap_or_else(|| super::plugin_dom::surface(context_key, frame.fill))
    };
    let frame = frame.fill(context_fill);
    // A theme's box for TIDAL's menus: see-through, without the shadow,
    // its corners (Tidal TUI's rows floating over the page).
    let frame = match super::plugin_dom::menu_look() {
        Some(look) => themed_menu_frame(frame, look),
        None => frame,
    };
    // A theme's box beyond one colour (gradients, borders, a `::before`
    // fill): the frame is marked, and the box laid into it at the frame's
    // end, over the menu's colour.
    if let Some([outer, menu]) = super::plugin_dom::menu_box_looks() {
        super::plugin_dom::note_menu_fill(frame.fill);
        let frame = super::plugin_dom::marked(
            frame.stroke(egui::Stroke::NONE),
            super::plugin_dom::MENU_BOX_MARK,
        );
        // egui's frame shadow lies under the whole box too: under a menu
        // the theme makes see-through or gives its own outer shadow, drop
        // egui's default black shadow so the theme's shadow is not doubled.
        let custom_shadow = outer.as_ref().is_some_and(|l| l.has_outer_shadow())
            || menu.as_ref().is_some_and(|l| l.has_outer_shadow());
        return if super::plugin_dom::menu_see_through() || custom_shadow {
            frame.shadow(egui::epaint::Shadow::NONE)
        } else {
            frame
        };
    }
    if frame.fill.a() > 0 {
        super::plugin_dom::claim_fill_of(context_key);
    }
    frame
}

fn themed_menu_frame(mut frame: egui::Frame, look: super::plugin_dom::MenuLook) -> egui::Frame {
    if look.clear {
        frame = frame.fill(Color32::TRANSPARENT).stroke(egui::Stroke::NONE);
    }
    if !look.shadow {
        frame = frame.shadow(egui::epaint::Shadow::NONE);
    }
    if let Some(r) = look.radius {
        frame = frame.corner_radius(CornerRadius::same(r.clamp(0.0, 24.0).round() as u8));
    }
    frame
}

/// A menu's narrowest content width (TIDAL: 200 less its 4 inside).
pub const MENU_MIN_CONTENT: f32 = 192.0;
/// A menu's widest content width (TIDAL: about 320 less its 4 inside); longer
/// titles ellipsize.
pub const MENU_MAX_CONTENT: f32 = 312.0;

/// The width of a menu row: the widest row of the menu (this frame's so far,
/// or last frame's), kept within [`MENU_MIN_CONTENT`] and
/// [`MENU_MAX_CONTENT`], never the width the screen leaves free. A menu that
/// sets its own width keeps it. `need` is this row's own width.
pub(crate) fn menu_row_width(ui: &Ui, need: f32) -> f32 {
    let id = ui.id().with("menu-row-need");
    let pass = ui.ctx().cumulative_pass_nr();
    let (stored_pass, last, acc) = ui
        .data(|data| data.get_temp::<(u64, f32, f32)>(id))
        .unwrap_or((pass, 0.0, 0.0));
    let (last, acc) = if stored_pass == pass {
        (last, acc)
    } else {
        (acc, 0.0)
    };
    let acc = acc.max(need);
    ui.data_mut(|data| data.insert_temp(id, (pass, last, acc)));
    let target = last
        .max(acc)
        .clamp(MENU_MIN_CONTENT, MENU_MAX_CONTENT)
        .max(ui.min_rect().width());
    target.min(ui.available_width())
}

/// A menu entry's height (TIDAL: 42), and of each line of its label, where a
/// plugin's has more than one.
pub const MENU_ITEM_HEIGHT: f32 = 42.0;
const MENU_LINE_HEIGHT: f32 = 18.0;

/// A menu entry under the pointer: TIDAL's white 15 %.
pub(crate) fn menu_hover(palette: &Palette) -> Color32 {
    palette.menu_hover()
}

/// The actual rendered menu background colour, factoring in Luna `THEME_MENU`
/// or `THEME_MENU_BOX` overrides when present.
pub(crate) fn effective_menu_bg(palette: &Palette) -> Color32 {
    let under = menu_palette(palette).menu_bg();
    // Already what shows under the words: the rule's fill over the page.
    if super::plugin_dom::see_through_menu().is_some() {
        return under;
    }
    let explicit = super::plugin_dom::anchor_look(crate::luna::dom_anchors::keys::THEME_MENU)
        .and_then(|look| look.fill)
        .filter(|color| color.a() > 0)
        .or_else(|| {
            super::plugin_dom::anchor_look(crate::luna::dom_anchors::keys::THEME_MENU_BOX)
                .and_then(|look| look.fill)
                .filter(|color| color.a() > 0)
        });
    match explicit {
        Some(fill) if fill.a() == u8::MAX => fill,
        Some(fill) => {
            let [br, bg_g, bb, _] = under.to_srgba_unmultiplied();
            let [fr, fg, fb, fa] = fill.to_srgba_unmultiplied();
            let a = f32::from(fa) / 255.0;
            let mix = |b: u8, f: u8| (f32::from(b) * (1.0 - a) + f32::from(f) * a).round() as u8;
            Color32::from_rgb(mix(br, fr), mix(bg_g, fg), mix(bb, fb))
        }
        None => under,
    }
}

pub(crate) fn menu_surface_is_dark(bg: Color32) -> bool {
    super::plugin_dom::contrast(bg, Color32::WHITE)
        >= super::plugin_dom::contrast(bg, Color32::BLACK)
}

pub(crate) fn ensure_menu_contrast(fg: Color32, bg: Color32, min_ratio: f32) -> Color32 {
    let fg_opaque = super::plugin_dom::opaque_over(fg, bg);
    if super::plugin_dom::contrast(fg_opaque, bg) >= min_ratio {
        return fg;
    }
    let pole = if menu_surface_is_dark(bg) {
        Color32::WHITE
    } else {
        Color32::BLACK
    };
    let [fr, fg_g, fb, _] = fg_opaque.to_srgba_unmultiplied();
    let [pr, pg, pb, _] = pole.to_srgba_unmultiplied();
    let mix = |t: f32| {
        let ch = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * t).round() as u8;
        Color32::from_rgb(ch(fr, pr), ch(fg_g, pg), ch(fb, pb))
    };
    let mut lo = 0.0_f32;
    let mut hi = 1.0_f32;
    for _ in 0..14 {
        let mid = 0.5 * (lo + hi);
        if super::plugin_dom::contrast(mix(mid), bg) >= min_ratio {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    mix(hi)
}

pub(crate) fn menu_text_color(palette: &Palette) -> Color32 {
    let palette = &menu_palette(palette);
    let under = palette.menu_bg();
    let bg = effective_menu_bg(palette);
    let fallback = if menu_surface_is_dark(bg) {
        Palette::dark().text
    } else {
        Palette::light().text
    };
    super::plugin_dom::menu_row_words(under)
        .or_else(|| super::plugin_dom::menu_words(under))
        .or_else(|| super::plugin_dom::token_contrast_text(bg))
        .and_then(|c| super::plugin_dom::readable_text(c, Color32::TRANSPARENT, bg))
        .or_else(|| super::plugin_dom::readable_text(palette.text, Color32::TRANSPARENT, bg))
        .unwrap_or(fallback)
}

pub(crate) fn menu_disabled_color(palette: &Palette) -> Color32 {
    let palette = &menu_palette(palette);
    let bg = effective_menu_bg(palette);
    let candidate = if super::plugin_dom::contrast(
        super::plugin_dom::opaque_over(palette.dim, bg),
        bg,
    ) >= 3.0
    {
        palette.dim
    } else if menu_surface_is_dark(bg) {
        Palette::dark().dim
    } else {
        Palette::light().dim
    };
    ensure_menu_contrast(candidate, bg, 3.0)
}

pub(crate) fn menu_secondary_color(palette: &Palette) -> Color32 {
    let palette = &menu_palette(palette);
    let bg = effective_menu_bg(palette);
    let secondary = if palette.unstyled_dark_menu() {
        Palette::dark().menu_secondary()
    } else {
        palette.menu_secondary()
    };
    let candidate =
        if super::plugin_dom::contrast(super::plugin_dom::opaque_over(secondary, bg), bg) >= 4.5 {
            secondary
        } else if menu_surface_is_dark(bg) {
            Palette::dark().menu_secondary()
        } else {
            Palette::light().secondary
        };
    ensure_menu_contrast(candidate, bg, 4.5)
}

pub(crate) fn menu_leading_icon_color(palette: &Palette, fallback_words: Color32) -> Color32 {
    let bg = effective_menu_bg(palette);
    super::plugin_dom::menu_icon(false)
        .and_then(|c| super::plugin_dom::readable_text(c, Color32::TRANSPARENT, bg))
        .unwrap_or(fallback_words)
}

/// The chevron closing a menu row that opens a submenu: a theme's fill for
/// TIDAL's menu icons, else TIDAL's grey.
pub(crate) fn menu_chevron_color(palette: &Palette) -> Color32 {
    let bg = effective_menu_bg(palette);
    super::plugin_dom::menu_icon(true)
        .and_then(|c| super::plugin_dom::readable_text(c, Color32::TRANSPARENT, bg))
        .unwrap_or_else(|| {
            let grey = if menu_surface_is_dark(bg) {
                Palette::dark().menu_chevron()
            } else {
                Palette::light().secondary
            };
            ensure_menu_contrast(grey, bg, 3.0)
        })
}

/// A context menu row under the pointer (TIDAL's `div._actionItem_`): white
/// at 15 % on dark menus, and a dark wash when the menu surface is light.
pub(crate) fn action_hover(palette: &Palette) -> Color32 {
    let palette = &menu_palette(palette);
    let bg = effective_menu_bg(palette);
    let wash = action_wash(palette, bg);
    // The words of a theme's own menu may not bear TIDAL's wash.
    let lit = super::plugin_dom::opaque_over(wash, bg);
    if crate::native_theme::is_active()
        && super::plugin_dom::contrast(menu_text_color(palette), lit) < 4.5
    {
        return palette.surface_hover;
    }
    wash
}

fn action_wash(palette: &Palette, bg: Color32) -> Color32 {
    let own = !palette.themed || super::plugin_dom::light_look(palette);
    if !menu_surface_is_dark(bg) && (own || palette.own_menu) {
        if palette.themed && palette.own_menu {
            Color32::from_black_alpha(20)
        } else {
            palette.menu_hover()
        }
    } else if palette.themed || palette.tidal_dark() {
        Color32::from_white_alpha(38)
    } else {
        palette.menu_hover()
    }
}

/// Shared by single-item and selection menus. Filtering is local and keeps
/// the existing playlist edit permissions and library order.
pub(crate) fn playlist_picker(
    ui: &mut Ui,
    app: &mut App,
    items: &[PlayableItem],
    query: &mut String,
) -> egui::Response {
    let palette = menu_palette(&app.palette);
    let locale = app.locale;
    ui.set_min_width(super::menus::SUBMENU_WIDTH);
    ui.set_max_width(super::menus::SUBMENU_WIDTH);
    ui.spacing_mut().item_spacing.y = 0.0;
    let width = ui.available_width();
    let field_id = ui.make_persistent_id("playlist-filter");
    let highlight_id = ui.make_persistent_id("playlist-highlight");
    let playlists = app.editable_playlists();
    let matching = |query: &str| {
        let needle = query.trim().to_lowercase();
        playlists
            .iter()
            .filter(move |(_, name)| name.to_lowercase().contains(&needle))
            .count()
    };
    // The keyboard's choice among the matches, for the filter it was made
    // under. Typing chooses the first match; Up and Down move the choice
    // and Enter adds to it. The keys are taken before the field sees them.
    // Like the filter itself, the choice lasts while the menu is drawn.
    let frame = ui.ctx().cumulative_frame_nr();
    let (mut highlighted, chosen_for) = ui
        .data(|data| data.get_temp::<(u64, Option<usize>, String)>(highlight_id))
        .filter(|(last_frame, _, _)| frame.saturating_sub(*last_frame) <= 1)
        .map(|(_, highlighted, query)| (highlighted, query))
        .unwrap_or_default();
    let mut moved = false;
    let mut enter = false;
    if ui.memory(|memory| memory.has_focus(field_id)) {
        let count = matching(query);
        let (down, up, pressed) = ui.input_mut(|input| {
            (
                input.count_and_consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown),
                input.count_and_consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp),
                highlighted.is_some_and(|index| index < count)
                    && input.consume_key(egui::Modifiers::NONE, egui::Key::Enter),
            )
        });
        enter = pressed;
        if count > 0 && down + up > 0 {
            moved = true;
            let last = count - 1;
            let mut index = highlighted.map(|index| index.min(last));
            for _ in 0..down {
                index = Some(index.map_or(0, |index| (index + 1).min(last)));
            }
            for _ in 0..up {
                index = Some(index.map_or(last, |index| index.saturating_sub(1)));
            }
            highlighted = index;
        }
    }
    // TIDAL's playlist chooser has a search field of its own, which themes
    // style apart from the header's pill.
    let field = search_field_as(
        ui,
        &palette,
        locale,
        field_id,
        query,
        &gettext(locale, "Filter playlists"),
        width,
        CHOOSER_SEARCH,
    );
    if *query != chosen_for {
        highlighted = (!query.trim().is_empty()).then_some(0);
    }
    ui.add_space(4.0);
    let needle = query.trim().to_lowercase();
    let matches: Vec<_> = playlists
        .iter()
        .filter(|(_, name)| name.to_lowercase().contains(&needle))
        .collect();
    highlighted = highlighted.filter(|index| *index < matches.len());
    ui.data_mut(|data| data.insert_temp(highlight_id, (frame, highlighted, query.clone())));
    if enter && let Some((id, name)) = highlighted.and_then(|index| matches.get(index)) {
        app.actions.push(Action::AddToPlaylist {
            playlist_id: id.clone(),
            playlist_name: name.clone(),
            items: items.to_vec(),
        });
        ui.close();
    }
    if matches.is_empty() {
        theme::subtle(
            ui,
            &palette,
            &if needle.is_empty() {
                gettext(locale, "No editable playlists")
            } else {
                gettext(locale, "No matching playlists")
            },
        );
    }
    // The popup lays out within last frame's size, so a list a filter has
    // shrunk would stay that short once the filter is cleared. Asking for
    // the full height lets it grow back; it still shrinks to fit its rows.
    let list_height = 320.0;
    crate::autoscroll::show(
        ui,
        egui::ScrollArea::vertical()
            .id_salt("filtered-playlists")
            .max_height(list_height)
            .min_scrolled_height(list_height),
        egui::Vec2b::new(false, true),
        |ui| {
            for (index, (id, name)) in matches.into_iter().enumerate() {
                ui.push_id(id, |ui| {
                    let chosen = highlighted == Some(index);
                    super::plugin_dom::next_menu_playlist(id);
                    let (row, clicked) =
                        menu_item_response(ui, &palette, Some(Icon::ListMusic), name, true, chosen);
                    if chosen && moved {
                        row.scroll_to_me(None);
                    }
                    if clicked {
                        app.actions.push(Action::AddToPlaylist {
                            playlist_id: id.clone(),
                            playlist_name: name.clone(),
                            items: items.to_vec(),
                        });
                    }
                });
            }
        },
    );
    field
}

pub use super::menus::{
    album_menu, artist_menu, context_menu_items, item_menu, mix_menu, picked_menu, playing_menu,
    playlist_menu,
};

/// Whether a row can start playback through TIDAL. Unknown availability
/// remains playable, while local files and missing entries cannot be requested.
pub(crate) fn row_playable(item: &PlayableItem) -> bool {
    !item.uri().is_empty()
        && !item.uri().starts_with("tidal:local:")
        && !matches!(item, PlayableItem::Track(track)
            if track.is_local || track.is_playable == Some(false))
}

/// [`row_playable`] and the account's content settings (explicit, AI):
/// what a list greys out and playback and the queue skip.
pub(crate) fn row_allowed(
    item: &PlayableItem,
    filter: crate::content_filter::ContentFilter,
) -> bool {
    row_playable(item)
        && match item {
            PlayableItem::Track(track) => filter.allows(track),
        }
}

/// How much of a disabled row shows: TIDAL's `tableRowIsDisabled` is
/// `opacity: .5`.
pub(crate) const DISABLED_ROW_OPACITY: f32 = 0.5;

/// Describes one row of a track table.
pub struct TrackRow<'a> {
    pub index: usize,
    pub number: Option<usize>,
    pub item: &'a PlayableItem,
    pub context: &'a RowContext,
    pub show_cover: bool,
    /// TIDAL's # column; mixes and an artist's top tracks go without it.
    pub numbered: bool,
    pub show_album: bool,
    pub added_at: Option<&'a str>,
    /// Whether the table has a Date added column. Decided once for the whole
    /// table, never from this row's own date, so every row lies in the same
    /// columns as the header and the rows after it.
    pub show_added: bool,
    /// Who put the song here, on playlists made together.
    pub added_by: Option<&'a str>,
    pub show_added_by: bool,
    pub compact: bool,
    /// Vertical offset while rows part around the slot a dragged row
    /// would land in; 0.0 everywhere else.
    pub shift: f32,
    /// Whether this row is one of the picked-out ones.
    pub picked: bool,
    /// Every picked-out song in this table, in the order they sit in it, so
    /// the menu can update a destination playlist before TIDAL answers.
    /// Empty where a list does not offer picking.
    pub picked_songs: &'a [PlayableItem],
}

/// Draw each credited artist separately so its TIDAL id remains clickable.
pub(crate) fn artist_links(
    ui: &mut Ui,
    app: &mut App,
    artists: &[ArtistRef],
    font: egui::FontId,
    color: Color32,
) -> bool {
    let spacing = ui.spacing().item_spacing;
    let mut clicked = false;
    ui.spacing_mut().item_spacing.x = 0.0;
    for (index, artist) in artists.iter().enumerate() {
        if index > 0 {
            theme::text(ui, ", ", font.clone(), color);
        }
        // egui advances the cursor with the spacing of the widget just
        // drawn. The final artist needs the surrounding gap before the
        // next metadata separator, while commas between artists stay snug.
        if index + 1 == artists.len() {
            ui.spacing_mut().item_spacing = spacing;
        }
        let drawn = if let Some(id) = &artist.id {
            let response = theme::link(ui, &artist.name, font.clone(), color);
            if response.clicked() {
                app.actions.push(Action::Open(Page::Artist(id.clone())));
                clicked = true;
            }
            response.rect
        } else {
            theme::text(ui, &artist.name, font.clone(), color).rect
        };
        // Each name's box, for a caller that notes them (Luna's links).
        // Only while Luna is active and a caller collects them.
        if super::plugin_dom::on() {
            ui.data_mut(|d| {
                let id = egui::Id::new(ARTIST_LINK_RECTS);
                if let Some(mut links) = d.get_temp::<Vec<Rect>>(id) {
                    links.push(drawn);
                    d.insert_temp(id, links);
                }
            });
        }
    }
    ui.spacing_mut().item_spacing = spacing;
    clicked
}

/// Where [`artist_links`] leaves the boxes of the names it drew.
const ARTIST_LINK_RECTS: &str = "artist-link-rects";

/// Runs `draw` and returns the boxes of the names [`artist_links`] drew in
/// it.
pub(crate) fn collect_artist_links(ui: &mut Ui, draw: impl FnOnce(&mut Ui)) -> Vec<Rect> {
    if !super::plugin_dom::on() {
        draw(ui);
        return Vec::new();
    }
    let id = egui::Id::new(ARTIST_LINK_RECTS);
    let outer = ui.data_mut(|d| d.remove_temp::<Vec<Rect>>(id));
    ui.data_mut(|d| d.insert_temp(id, Vec::<Rect>::new()));
    draw(ui);
    let links = ui
        .data_mut(|d| d.remove_temp::<Vec<Rect>>(id))
        .unwrap_or_default();
    if let Some(outer) = outer {
        ui.data_mut(|d| d.insert_temp(id, outer));
    }
    links
}

/// [`artist_links`] in a cell of fixed width: when every name does not fit,
/// the whole names that do are kept and an ellipsis ends the line, so no
/// name is cut off half way after a comma.
pub(crate) fn artist_links_clipped(
    ui: &mut Ui,
    app: &mut App,
    artists: &[ArtistRef],
    font: egui::FontId,
    color: Color32,
) -> bool {
    if artists.is_empty() {
        return false;
    }
    // Single-artist fast path: zero Vec allocation and zero pre-measurement;
    // `theme::link` / `theme::text` already truncate cleanly with an ellipsis.
    if artists.len() == 1 {
        return artist_links(ui, app, artists, font, color);
    }
    let available = ui.available_width();
    let comma_galley = ui
        .painter()
        .layout_no_wrap(", ".to_string(), font.clone(), color);
    let comma_w = comma_galley.size().x;
    // Lay out each artist once into its final `Arc<Galley>`, stopping as soon
    // as cumulative width exceeds `available` so hidden artists are never shaped.
    let mut galleys: Vec<std::sync::Arc<egui::Galley>> = Vec::with_capacity(artists.len());
    let mut total_w = 0.0f32;
    let mut fits_all = true;
    for (index, artist) in artists.iter().enumerate() {
        let g = if crate::bidi::is_rtl(&artist.name) {
            crate::bidi::layout(
                ui.painter(),
                &artist.name,
                font.clone(),
                color,
                f32::INFINITY,
                1,
                None,
            )
        } else {
            ui.painter()
                .layout_no_wrap(artist.name.clone(), font.clone(), color)
        };
        let step = g.size().x + if index > 0 { comma_w } else { 0.0 };
        total_w += step;
        galleys.push(g);
        if total_w > available {
            fits_all = false;
            break;
        }
    }
    let (kept, ellipsis_galley) = if fits_all {
        (artists.len(), None)
    } else {
        let ell = ui
            .painter()
            .layout_no_wrap(", \u{2026}".to_string(), font.clone(), color);
        let mut used = ell.size().x;
        let mut count = 0usize;
        for (i, g) in galleys.iter().enumerate() {
            let need = g.size().x + if i > 0 { comma_w } else { 0.0 };
            used += need;
            if used <= available {
                count += 1;
            } else {
                break;
            }
        }
        if count == 0 {
            // The first name alone is too long: let `artist_links` truncate it.
            return artist_links(ui, app, &artists[..1], font, color);
        }
        (count, Some(ell))
    };
    let spacing = ui.spacing().item_spacing;
    let mut clicked = false;
    let track_rects = super::plugin_dom::on();
    ui.spacing_mut().item_spacing.x = 0.0;
    for index in 0..kept {
        if index > 0 {
            ui.add(egui::Label::new(std::sync::Arc::clone(&comma_galley)).selectable(false));
        }
        if index + 1 == kept && ellipsis_galley.is_none() {
            ui.spacing_mut().item_spacing = spacing;
        }
        let artist = &artists[index];
        let galley = std::sync::Arc::clone(&galleys[index]);
        let drawn = if let Some(id) = &artist.id {
            let response = theme::link_galley(ui, galley, color);
            if response.clicked() {
                app.actions.push(Action::Open(Page::Artist(id.clone())));
                clicked = true;
            }
            response.rect
        } else {
            ui.add(egui::Label::new(galley).selectable(false)).rect
        };
        if track_rects {
            ui.data_mut(|d| {
                let id = egui::Id::new(ARTIST_LINK_RECTS);
                if let Some(mut links) = d.get_temp::<Vec<Rect>>(id) {
                    links.push(drawn);
                    d.insert_temp(id, links);
                }
            });
        }
    }
    if let Some(ell) = ellipsis_galley {
        ui.spacing_mut().item_spacing = spacing;
        ui.add(egui::Label::new(ell).selectable(false));
    }
    ui.spacing_mut().item_spacing = spacing;
    clicked
}

/// Column widths of the track table, computed from the available width.
struct Columns {
    number: f32,
    cover: f32,
    album: f32,
    added_by: f32,
    added: f32,
    heart: f32,
    duration: f32,
    more: f32,
}

fn columns(width: f32, row: &TrackRow<'_>) -> Columns {
    let extra_wide = width > 920.0;
    let wide = width > 760.0;
    let medium = width > 560.0;
    Columns {
        number: if row.compact { 0.0 } else { 44.0 },
        cover: if row.show_cover {
            if row.compact { 44.0 } else { 52.0 }
        } else {
            0.0
        },
        album: if row.show_album && medium {
            (width * 0.28).clamp(140.0, 360.0)
        } else {
            0.0
        },
        added_by: if row.show_added_by && extra_wide {
            130.0
        } else {
            0.0
        },
        added: if row.show_added && wide { 120.0 } else { 0.0 },
        heart: if row.compact { 0.0 } else { 36.0 },
        duration: if row.compact { 44.0 } else { 56.0 },
        more: if row.compact { 0.0 } else { 36.0 },
    }
}

/// Whether the latest input was a key press rather than a mouse press, which
/// decides if a focused row shows its highlight.
pub(crate) fn keyboard_driven(ctx: &egui::Context) -> bool {
    let id = egui::Id::new("keyboard-driven");
    let latest = ctx.input(|input| {
        let keyed = input
            .events
            .iter()
            .any(|event| matches!(event, egui::Event::Key { pressed: true, .. }));
        let clicked = input.pointer.any_pressed();
        (keyed || clicked).then_some(keyed && !clicked)
    });
    match latest {
        Some(value) => {
            ctx.data_mut(|data| data.insert_temp(id, value));
            value
        }
        None => ctx.data(|data| data.get_temp(id).unwrap_or(false)),
    }
}

/// Draws one song in a list.
///
/// Returns the selection behavior for a row-body click. The caller supplies
/// the display index because sorting and filtering change row positions.
pub fn track_row(ui: &mut Ui, app: &mut App, row: TrackRow<'_>) -> Option<RowPick> {
    track_row_response(ui, app, row).1
}

/// Also exposes the row body so a collection can navigate between whole songs.
pub(crate) fn track_row_response(
    ui: &mut Ui,
    app: &mut App,
    row: TrackRow<'_>,
) -> (egui::Response, Option<RowPick>) {
    track_row_response_in_playlist(ui, app, row, None, None)
}

/// Also exposes playlist-index removal targets when drawn inside a playlist table.
pub(crate) fn track_row_response_in_playlist(
    ui: &mut Ui,
    app: &mut App,
    row: TrackRow<'_>,
    playlist_index: Option<u32>,
    picked_indices: Option<&[u32]>,
) -> (egui::Response, Option<RowPick>) {
    // Virtual lists reuse the visible slots as they scroll. Keep focus and
    // accessibility actions attached to the song and its occurrence instead.
    // Now playing and Next up can both contain the same song at index zero.
    // Their actions have different meanings, so they must not share an ID.
    let id = ui.unique_id().with((
        "track-row",
        std::mem::discriminant(row.context),
        row.item.uri(),
        // Playback can omit unavailable rows; the displayed occurrence keeps
        // a distinct identity even when playback positions are compacted.
        row.number
            .map(|number| number.saturating_sub(1))
            .unwrap_or(row.index),
    ));
    ui.scope_builder(UiBuilder::new().id(id), |ui| {
        track_row_contents(ui, app, row, playlist_index, picked_indices)
    })
    .inner
}

fn tidal_row_height_id() -> egui::Id {
    egui::Id::new("tidal-row-height")
}

/// Draws TIDAL track rows `height` points high instead of 48 (the artist's
/// Top Tracks: 54).
pub fn with_row_height<R>(ui: &mut Ui, height: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.data_mut(|data| data.insert_temp(tidal_row_height_id(), height));
    let result = add(ui);
    ui.data_mut(|data| data.remove::<f32>(tidal_row_height_id()));
    result
}

fn track_row_contents(
    ui: &mut Ui,
    app: &mut App,
    row: TrackRow<'_>,
    playlist_index: Option<u32>,
    picked_indices: Option<&[u32]>,
) -> (egui::Response, Option<RowPick>) {
    let palette = app.palette;
    // TIDAL's track tables use 48-point rows; the queue keeps its compact
    // row.
    let tidal = !row.compact;
    let row_height = if tidal
        && let Some(height) = ui.data(|data| data.get_temp::<f32>(tidal_row_height_id()))
    {
        height
    } else if row.compact || tidal {
        theme::COMPACT_ROW_HEIGHT
    } else {
        theme::ROW_HEIGHT
    };
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(vec2(width, row_height), Sense::click_and_drag());
    let rect = rect.translate(vec2(0.0, row.shift));
    let unavailable = !row_allowed(
        row.item,
        crate::content_filter::ContentFilter::from_settings(&app.settings),
    ) || (!app.network_reachable && !app.downloads.is_kept(row.item.uri()));
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::Button,
            ui.is_enabled() && !unavailable,
            row.picked,
            gettext(
                app.locale,
                // Translators: {title} is a song name, {subtitle} its artists.
                "Play {title}, {subtitle}",
            )
            .replace("{title}", row.item.name())
            .replace("{subtitle}", &row.item.subtitle()),
        )
    });
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
    if !ui.is_rect_visible(rect) && !response.has_focus() && !response.clicked() {
        return (response, None);
    }
    // Start a sidebar drag only after egui's drag threshold.
    if ui.is_enabled() && response.drag_started_by(egui::PointerButton::Primary) {
        let items = dragged_items(row.item, row.picked, row.picked_songs);
        let source_playlist = match row.context {
            RowContext::Context {
                editable_playlist: Some((id, _)),
                ..
            } => Some(id.clone()),
            _ => None,
        };
        // Keep the source index for moves within an editable playlist, or
        // within the manually queued section while it can be rewritten.
        let from = (items.len() == 1)
            .then(|| match row.context {
                RowContext::Context {
                    editable_playlist: Some((id, _)),
                    ..
                } => Some((id.clone(), row.index as u32)),
                RowContext::Queue
                    if row.index < app.queued_rows_len() && app.queue_locally_reorderable() =>
                {
                    Some(("queue".to_string(), row.index as u32))
                }
                _ => None,
            })
            .flatten();
        let preview = items.first().unwrap_or(row.item);
        egui::DragAndDrop::set_payload(
            ui.ctx(),
            DragTrack {
                title: preview.name().to_string(),
                image: preview.image(64).map(str::to_string),
                items,
                from,
                source_playlist,
            },
        );
    }
    // A queue row is a position, not the song itself: the same song can
    // sit in the queue while it plays (a repeat wrapping around, a song
    // queued twice), and only the Now playing row is the playing one.
    let is_current =
        !matches!(row.context, RowContext::Queue) && app.is_current_track(row.item.uri());
    let playing = is_current && app.believed_playing();
    // Luna's `div[data-test=tracklist-row]` for the rows on screen. The
    // row's anchor key is made once for its lookups.
    let row_on = super::plugin_dom::on();
    let row_list_owned = if row_on {
        let pre_list = super::plugin_dom::row_list(row.context, row.index);
        // The heart's state and the index column's number (TIDAL's
        // `add-to-favorites-button`, `mt-index-col`).
        let saved = app.is_saved(row.item.uri());
        let number = row.numbered.then(|| row.number.unwrap_or(row.index + 1));
        // A theme's borders on the boxes round the row take their room
        // inside `rect`, as in TIDAL: the row is the box within them.
        let pre_walls = super::plugin_dom::row_wrapper_borders_cached(&pre_list, row.index);
        let has_pre_walls = pre_walls.iter().any(Option::is_some);
        let inset = |r: Rect, slot: bool| {
            pre_walls
                .iter()
                .flatten()
                .filter(|w| w.3 == slot)
                .fold(r, |r, (s, ..)| {
                    Rect::from_min_max(
                        pos2(r.left() + s[3], r.top() + s[0]),
                        pos2(r.right() - s[1], r.bottom() - s[2]),
                    )
                })
        };
        let inner = inset(rect, true);
        let inside = inset(inner, false);
        let row_rect = if !has_pre_walls { rect } else { inside };
        super::plugin_dom::row(
            ui,
            super::plugin_dom::list_id(row.context),
            row.index,
            row_rect,
            |r| {
                super::plugin_dom::fill_row(r, row.item, row.picked, is_current);
                r.title_rect = super::plugin_dom::rect(row_rect);
                if has_pre_walls {
                    r.wrapper_rects =
                        Some([rect, inner].map(|b| [b.left(), b.top(), b.width(), b.height()]));
                }
                r.saved = saved;
                r.number = number;
            },
        );
        // Placed: the row reads its own table from here on (`tracks#2`
        // for a page's second table of songs given one by one).
        let list = super::plugin_dom::row_list(row.context, row.index);
        let walls = if *list == *pre_list {
            pre_walls
        } else {
            super::plugin_dom::row_wrapper_borders_cached(&list, row.index)
        };
        let decor = super::plugin_dom::row_decor_cached(&list, row.index, app.palette.accent);
        let row_corners = super::plugin_dom::row_fill_corners_cached(&list, row.index);
        if let Some(fill) = decor.fill {
            ui.painter().rect_filled(rect, row_corners, fill);
        }
        // An inset edge (scroll-to-playing's bar down the playing row).
        if let Some((width, color)) = decor.inset_edge {
            let (bar, corners) = if width > 0.0 {
                (
                    Rect::from_min_size(rect.min, vec2(width, rect.height())),
                    CornerRadius {
                        nw: row_corners.nw,
                        sw: row_corners.sw,
                        ne: 0,
                        se: 0,
                    },
                )
            } else {
                (
                    Rect::from_min_max(pos2(rect.right() + width, rect.top()), rect.max),
                    CornerRadius {
                        ne: row_corners.ne,
                        se: row_corners.se,
                        nw: 0,
                        sw: 0,
                    },
                )
            };
            ui.painter().rect_filled(bar, corners, color);
        }
        if let Some((sides, color)) = decor.outline {
            // A `border-image` paints the border's sides in its picture
            // instead of the colour (corners take no rounding then).
            let radius = f32::from(
                row_corners
                    .nw
                    .max(row_corners.ne)
                    .max(row_corners.sw)
                    .max(row_corners.se),
            );
            match decor.border_image.as_deref() {
                Some(g) => paint_border_image(ui.painter(), rect, sides, g),
                None => paint_border(ui.painter(), rect, sides, color, radius),
            }
        }
        let row_hidden = decor.hidden;
        // The boxes TIDAL's virtual list holds the row in, then the row's own.
        for (sides, color, radius, slot) in walls.into_iter().flatten() {
            // An album's or playlist's first row shares its outer box with
            // the heading.
            let joined = (slot && row.index == 0 && joins_heading(&list))
                .then(|| joined_header_top(ui.ctx(), &list))
                .flatten()
                .filter(|top| *top < rect.top());
            let boxed = joined.map_or(rect, |top| {
                Rect::from_min_max(pos2(rect.left(), top), rect.max)
            });
            paint_border(ui.painter(), boxed, sides, color, radius);
        }
        // A plugin hid the row (`display: none`): its place stays, empty. Its
        // anchor was noted above, so the rule keeps matching it.
        if row_hidden {
            return (response, None);
        }
        Some(list)
    } else {
        None
    };
    let row_list_ref = row_list_owned.as_deref();
    // TIDAL rows have an instant hover fill and nothing for a press: a row a
    // mouse click focused keeps no highlight once the pointer leaves; only
    // keyboard navigation does.
    let hovered = ui.is_enabled()
        && (ui.rect_contains_pointer(rect) || (response.has_focus() && keyboard_driven(ui.ctx())));
    let mut cells = |ui: &mut Ui| {
        if tidal {
            Some(tidal_row_cells(
                ui,
                app,
                &row,
                rect,
                hovered,
                is_current,
                playing,
                unavailable,
                row_list_ref,
                playlist_index,
            ))
        } else {
            classic_row_cells(
                ui,
                app,
                &row,
                rect,
                row_height,
                hovered,
                is_current,
                playing,
                unavailable,
                playlist_index,
            )
        }
    };
    // TIDAL's `tableRowIsDisabled`: the whole row at half opacity.
    let control = if unavailable {
        ui.scope(|ui| {
            ui.multiply_opacity(DISABLED_ROW_OPACITY);
            cells(ui)
        })
        .inner
    } else {
        cells(ui)
    };
    if tidal {
        super::theme_boxes::song_line(ui.painter(), rect);
    }

    // Row interactions.
    let mut pick = None;
    let accessible_click = response.clicked() && response.interact_pointer_pos().is_none();
    if ui.is_enabled() && (response.double_clicked() || accessible_click) && !unavailable {
        app.actions.push(Action::PlayFromRow {
            context: row.context.clone(),
            uri: row.item.uri().to_string(),
            index: row.index as u32,
        });
    } else if ui.is_enabled() && response.clicked() {
        let on_control = control.is_some_and(|control_rect| {
            response
                .interact_pointer_pos()
                .is_some_and(|pos| control_rect.contains(pos))
        });
        if on_control && !unavailable {
            if is_current {
                app.actions.push(Action::TogglePlay);
            } else {
                app.actions.push(Action::PlayFromRow {
                    context: row.context.clone(),
                    uri: row.item.uri().to_string(),
                    index: row.index as u32,
                });
            }
        } else if !on_control {
            // The body of the row, which plays nothing on a single click.
            response.request_focus();
            let modifiers = ui.input(|input| input.modifiers);
            pick = Some(if modifiers.shift {
                RowPick::Range
            } else if modifiers.command {
                RowPick::Toggle
            } else {
                RowPick::Only
            });
        }
    }
    show_context_menu(&response, None, palette, |ui| {
        // Right-clicking one of several picked rows acts on all of
        // them; on anything else it is the ordinary single-song menu,
        // including a picked row that is the only one picked.
        if row.picked && row.picked_songs.len() > 1 {
            // Every picked row shares this table's context, so one
            // editable playlist covers the whole selection, including
            // a sorted or filtered view where removal stays URI-based.
            let editable = match row.context {
                RowContext::Context {
                    editable_playlist: Some(playlist),
                    ..
                }
                | RowContext::View {
                    editable_playlist: Some(playlist),
                    ..
                } => Some(playlist),
                _ => None,
            };
            super::menus::picked_menu_at(ui, app, row.picked_songs, editable, picked_indices);
        } else {
            super::menus::item_menu_at(
                ui,
                app,
                row.item,
                Some(row.context),
                Some(row.index),
                playlist_index,
            );
        }
    });
    crate::autoscroll::row(ui, &response);
    (response, pick)
}

/// The queue's cells. Answers with the cell that
/// holds the play control, if the row has one.
#[expect(clippy::too_many_arguments)]
fn classic_row_cells(
    ui: &mut Ui,
    app: &mut App,
    row: &TrackRow<'_>,
    rect: Rect,
    row_height: f32,
    hovered: bool,
    is_current: bool,
    playing: bool,
    unavailable: bool,
    playlist_index: Option<u32>,
) -> Option<Rect> {
    let palette = app.palette;
    let playing_ink = super::player_bar::title_ink(app, is_current);
    let width = rect.width();
    let list = super::plugin_dom::on().then(|| super::plugin_dom::row_list(row.context, row.index));
    let row_fill = if row.picked {
        // Keep the existing translucent selection, using a neutral palette
        // color so selecting a song does not mark it as playing.
        palette
            .secondary
            .gamma_multiply(if hovered { 0.30 } else { 0.20 })
    } else if hovered {
        palette
            .surface_hover
            .gamma_multiply(if palette.dark { 0.7 } else { 1.0 })
    } else {
        Color32::TRANSPARENT
    };
    let row_radius = native_button_radius(6);
    if let Some(l) = list.as_deref() {
        let row_key = crate::luna::dom_anchors::keys::row(l, row.index);
        super::plugin_dom::paint_part(ui, &row_key, rect, row_radius, row_fill);
    } else if row_fill.a() > 0 {
        ui.painter().rect_filled(rect, row_radius, row_fill);
    }
    // The row highlight also shows keyboard focus. Do not add an outline
    // when a mouse click gives the row focus for arrow-key navigation.
    let cols = columns(width, row);
    let painter = ui.painter().clone();
    let mut x = rect.left() + 8.0;

    // Number / play.
    if cols.number > 0.0 {
        let cell = Rect::from_min_size(pos2(x, rect.top()), vec2(cols.number, row_height));
        if app.play_pending(row.item.uri()) {
            let mut child = ui.new_child(
                UiBuilder::new()
                    .max_rect(cell)
                    .layout(Layout::centered_and_justified(egui::Direction::LeftToRight)),
            );
            theme::spinner(&mut child, 16.0, palette.accent);
        } else if hovered && !unavailable {
            let icon = if playing {
                Icon::PauseFilled
            } else {
                Icon::PlayFilled
            };
            if let Some(l) = list.as_deref() {
                super::plugin_dom::with_row_cell_key(l, row.index, "play", |key| {
                    super::plugin_dom::paint_themed_icon(ui, key, icon, cell, 14.0, palette.text);
                });
            } else {
                theme::paint_icon(ui, icon, cell, 14.0, palette.text);
            }
        } else if playing {
            if let Some(l) = list.as_deref() {
                super::plugin_dom::with_row_cell_key(l, row.index, "play", |key| {
                    super::plugin_dom::paint_themed_icon(
                        ui,
                        key,
                        Icon::AudioLines,
                        cell,
                        16.0,
                        playing_ink,
                    );
                });
            } else {
                theme::paint_icon(ui, Icon::AudioLines, cell, 16.0, playing_ink);
            }
        } else {
            let default_color = if is_current {
                playing_ink
            } else {
                palette.secondary
            };
            let color = if let Some(l) = list.as_deref() {
                let num_key =
                    crate::luna::dom_anchors::keys::row_cell(l, row.index, "index-number");
                let num_look = super::plugin_dom::anchor_look(&num_key);
                super::plugin_dom::look_text(&num_key, num_look.as_deref(), default_color)
            } else {
                default_color
            };
            let label = row.number.unwrap_or(row.index + 1).to_string();
            painter.text(
                cell.center(),
                egui::Align2::CENTER_CENTER,
                label,
                theme::regular(14.0),
                color,
            );
        }
        x += cols.number;
    }
    // Cover.
    if cols.cover > 0.0 {
        let size = if row.compact { 36.0 } else { 40.0 };
        let cover_rect = Rect::from_center_size(
            pos2(x + size / 2.0 + 2.0, rect.center().y),
            Vec2::splat(size),
        );
        // A theme's rules for the thumbnail (TIDAL's `._imageContainer_`):
        // corners, filters, opacity.
        let (themed, plugin_image) = if let Some(l) = list.as_deref() {
            (
                super::plugin_dom::row_image(l, row.index, cover_rect),
                super::plugin_dom::picture(|| {
                    crate::luna::dom_anchors::keys::row_cell(l, row.index, "image-img")
                }),
            )
        } else {
            (None, None)
        };
        let id = egui::Id::new(("row-cover", row.index));
        paint_themed_cover(
            ui,
            &palette,
            themed,
            id,
            plugin_image
                .as_deref()
                .or_else(|| row.item.image(app.art_px(size))),
            cover_rect,
            4.0,
            false,
            Icon::Music,
            Some(app.backend.art()),
        );
        // Without a number column the cover carries the play control:
        // hover shows it, a click uses it, and what plays shows there.
        if cols.number == 0.0 {
            let scrim = |alpha: u8| {
                painter.rect_filled(
                    cover_rect,
                    CornerRadius::same(4),
                    Color32::from_black_alpha(alpha),
                );
            };
            if app.play_pending(row.item.uri()) {
                scrim(140);
                let mut child = ui.new_child(
                    UiBuilder::new()
                        .max_rect(cover_rect)
                        .layout(Layout::centered_and_justified(egui::Direction::LeftToRight)),
                );
                theme::spinner(&mut child, 16.0, Color32::WHITE);
            } else if hovered && !unavailable {
                scrim(140);
                let icon = if playing {
                    Icon::PauseFilled
                } else {
                    Icon::PlayFilled
                };
                if let Some(l) = list.as_deref() {
                    super::plugin_dom::with_row_cell_key(l, row.index, "play", |key| {
                        super::plugin_dom::paint_themed_icon(
                            ui,
                            key,
                            icon,
                            cover_rect,
                            16.0,
                            Color32::WHITE,
                        );
                    });
                } else {
                    theme::paint_icon(ui, icon, cover_rect, 16.0, Color32::WHITE);
                }
            } else if playing {
                scrim(110);
                let eq_color = palette.on_cover(playing_ink);
                if let Some(l) = list.as_deref() {
                    super::plugin_dom::with_row_cell_key(l, row.index, "play", |key| {
                        super::plugin_dom::paint_themed_icon(
                            ui,
                            key,
                            Icon::AudioLines,
                            cover_rect,
                            16.0,
                            eq_color,
                        );
                    });
                } else {
                    theme::paint_icon(ui, Icon::AudioLines, cover_rect, 16.0, eq_color);
                }
            }
        }
        x += cols.cover;
    }
    let right_fixed = cols.heart + cols.duration + cols.more + 8.0;
    let text_right = rect.right() - right_fixed - cols.added - cols.added_by - cols.album;
    let title_rect = Rect::from_min_max(
        pos2(x, rect.top()),
        pos2((text_right - 12.0).max(x), rect.bottom()),
    );

    // Title and artists.
    let base_title_color = if is_current && !unavailable {
        playing_ink
    } else {
        palette.text
    };
    let base_subtitle_color = if hovered {
        palette.text
    } else {
        palette.secondary
    };
    let title_color = if let Some(l) = list.as_deref() {
        super::plugin_dom::with_row_cell_key(l, row.index, "title-text", |key| {
            let look = super::plugin_dom::anchor_look(key);
            super::plugin_dom::look_text(key, look.as_deref(), base_title_color)
        })
    } else {
        base_title_color
    };
    let subtitle_color = if let Some(l) = list.as_deref() {
        super::plugin_dom::with_row_cell_key(l, row.index, "artist", |key| {
            let look = super::plugin_dom::anchor_look(key);
            super::plugin_dom::look_text(key, look.as_deref(), base_subtitle_color)
        })
    } else {
        base_subtitle_color
    };
    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(title_rect)
            .layout(Layout::top_down(Align::LEFT)),
    );
    child.set_clip_rect(title_rect.intersect(ui.clip_rect()));
    child.spacing_mut().item_spacing = vec2(6.0, 1.0);
    child.spacing_mut().interact_size.y = 16.0;
    let vertical_pad = ((row_height - 37.0) / 2.0).max(4.0);
    child.add_space(vertical_pad);
    child.horizontal(|ui| {
        ui.set_max_width(title_rect.width());
        theme::text(
            ui,
            app.row_title(row.item),
            theme::medium(14.5),
            title_color,
        );
    });
    child.horizontal(|ui| {
        ui.set_max_width(title_rect.width());
        let PlayableItem::Track(track) = row.item;
        if track.explicit {
            explicit_badge(ui, &palette);
        }
        if track.ai {
            ai_badge(ui, &palette);
        }
        if track.upload {
            upload_badge(ui, &palette);
        }
        offline_badge(ui, &app.downloads, &palette, &track.uri);
        artist_links(
            ui,
            app,
            &track.artists,
            theme::regular(12.5),
            subtitle_color,
        );
        if let Some(added) = row.added_at.filter(|a| !a.starts_with("1970-01-01"))
            && cols.added == 0.0
        {
            theme::text(
                ui,
                "•",
                theme::regular(12.0),
                palette.secondary.gamma_multiply(0.6),
            );
            let label = util::format_relative_date(app.locale, added, jiff::Timestamp::now());
            theme::text(ui, &label, theme::regular(12.0), palette.secondary);
            repaint_when_relative_date_changes(ui, added);
        }
    });
    x = text_right;

    // Album.
    if cols.album > 0.0 {
        if let PlayableItem::Track(track) = row.item
            && let Some(album) = &track.album
        {
            let album_rect = Rect::from_min_max(
                pos2(x, rect.top()),
                pos2(x + cols.album - 12.0, rect.bottom()),
            );
            let mut child = ui.new_child(
                UiBuilder::new()
                    .max_rect(album_rect)
                    .layout(Layout::left_to_right(Align::Center)),
            );
            child.set_clip_rect(album_rect.intersect(ui.clip_rect()));
            let response = theme::link(
                &mut child,
                album.name.clone(),
                theme::regular(13.0),
                subtitle_color,
            );
            if response.clicked() && !album.id.is_empty() {
                app.actions
                    .push(Action::Open(Page::Album(album.id.clone())));
            }
        }
        x += cols.album;
    }
    // Added by.
    if cols.added_by > 0.0 {
        if let Some(adder) = row.added_by {
            let cell = Rect::from_min_max(
                pos2(x, rect.top()),
                pos2(x + cols.added_by - 12.0, rect.bottom()),
            );
            let clipped = painter.with_clip_rect(cell.intersect(ui.clip_rect()));
            crate::bidi::paint_line(
                &clipped,
                cell.left(),
                cell.right(),
                cell.center().y,
                adder,
                theme::regular(13.0),
                palette.secondary,
            );
        }
        x += cols.added_by;
    }
    // Date added.
    if cols.added > 0.0 {
        // TIDAL stamps the epoch on dates it never recorded; an empty
        // cell is truer than January 1970.
        if let Some(added) = row
            .added_at
            .filter(|added| !added.starts_with("1970-01-01"))
        {
            let cell = Rect::from_min_size(pos2(x, rect.top()), vec2(cols.added, row_height));
            let label = util::format_relative_date(app.locale, added, jiff::Timestamp::now());
            painter.text(
                pos2(cell.left(), cell.center().y),
                egui::Align2::LEFT_CENTER,
                &label,
                theme::regular(13.0),
                palette.secondary,
            );
            // Relative labels cross a boundary while the table is idle, so
            // keep the visible value in step with the clock.
            repaint_when_relative_date_changes(ui, added);
        }
        x += cols.added;
    }

    // Heart.
    if cols.heart > 0.0 {
        let saved = app.is_saved(row.item.uri());
        let heart_rect = Rect::from_min_size(pos2(x, rect.top()), vec2(cols.heart, row_height));
        let mut child = ui.new_child(
            UiBuilder::new()
                .max_rect(heart_rect)
                .layout(Layout::centered_and_justified(egui::Direction::LeftToRight)),
        );
        if !hovered
            && saved != Some(true)
            && !child.memory(|memory| memory.has_focus(child.next_auto_id()))
        {
            child.set_opacity(0.0);
        }
        // A liked heart stays green under the pointer.
        let (icon, color, hover) = if saved == Some(true) {
            (Icon::HeartFilled, palette.accent, palette.accent_hover)
        } else {
            (Icon::Heart, palette.secondary, palette.text)
        };
        let (color, hover) = match list.as_deref() {
            Some(l) => match super::plugin_dom::row_glyph_cached(l, row.index, "favorite") {
                (Some(c), _) => (c, c),
                (None, Some(c)) => (c, hover),
                (None, None) => (color, hover),
            },
            None => (color, hover),
        };
        let tooltip = if saved == Some(true) {
            gettext(app.locale, "Remove from My Collection")
        } else {
            gettext(app.locale, "Add to My Collection")
        };
        if theme::icon_button(&mut child, icon, 16.0, color, hover, &tooltip).clicked() {
            app.actions
                .push(Action::ToggleSaved(row.item.uri().to_string()));
        }
        x += cols.heart;
    }

    // Duration.
    let duration_rect = Rect::from_min_size(pos2(x, rect.top()), vec2(cols.duration, row_height));
    let duration_color = if let Some(l) = list.as_deref() {
        super::plugin_dom::with_row_cell_key(l, row.index, "duration", |key| {
            let look = super::plugin_dom::anchor_look(key);
            super::plugin_dom::look_text(key, look.as_deref(), palette.secondary)
        })
    } else {
        palette.secondary
    };
    painter.text(
        pos2(duration_rect.right() - 6.0, duration_rect.center().y),
        egui::Align2::RIGHT_CENTER,
        util::format_duration_ms(row.item.duration_ms()),
        theme::regular(13.0),
        duration_color,
    );
    x += cols.duration;

    // More.
    // The row's menu stays alive while it is open: when the button existed
    // only on a hovered row, the pointer's trip to the menu could leave
    // the row and close it before anything was clicked.
    let menu_id = ui.id().with(("row-menu", row.index));
    if cols.more > 0.0 {
        let more_rect = Rect::from_min_size(pos2(x, rect.top()), vec2(cols.more, row_height));
        let mut child = ui.new_child(
            UiBuilder::new()
                .max_rect(more_rect)
                .layout(Layout::centered_and_justified(egui::Direction::LeftToRight)),
        );
        if !hovered
            && !egui::Popup::is_id_open(ui.ctx(), menu_id)
            && !child.memory(|memory| memory.has_focus(child.next_auto_id()))
        {
            child.set_opacity(0.0);
        }
        let (more_color, more_hover) = match list.as_deref() {
            Some(l) => match super::plugin_dom::row_glyph_cached(l, row.index, "menu") {
                (Some(c), _) => (c, c),
                (None, Some(c)) => (c, palette.text),
                (None, None) => (palette.secondary, palette.text),
            },
            None => (palette.secondary, palette.text),
        };
        let more = theme::icon_button(
            &mut child,
            Icon::Ellipsis,
            18.0,
            more_color,
            more_hover,
            &gettext(app.locale, "More"),
        );
        show_menu_popup(&more, Some(menu_id), palette, |ui| {
            super::menus::item_menu_at(
                ui,
                app,
                row.item,
                Some(row.context),
                Some(row.index),
                playlist_index,
            );
        });
    }

    // The cell that holds the play control: the number column when there
    // is one, the cover when there is not.
    if cols.number > 0.0 {
        Some(Rect::from_min_size(
            pos2(rect.left() + 8.0, rect.top()),
            vec2(cols.number, row_height),
        ))
    } else if cols.cover > 0.0 {
        Some(Rect::from_min_size(
            pos2(rect.left() + 8.0, rect.top()),
            vec2(cols.cover, row_height),
        ))
    } else {
        None
    }
}

/// Scroll the enclosing list while a held drag approaches its visible edges.
/// Call only from a list that accepts the current payload.
pub(crate) fn scroll_during_drag(ui: &Ui) {
    let viewport = ui.clip_rect();
    let Some(pos) = ui.ctx().pointer_hover_pos() else {
        return;
    };
    if !ui.is_enabled()
        || !ui.rect_contains_pointer(viewport)
        || !ui.input(|input| input.focused && input.pointer.primary_down())
    {
        return;
    }
    let edge = 48.0_f32.min(viewport.height() / 2.0);
    if edge <= 0.0 {
        return;
    }
    let strength = if pos.y < viewport.top() + edge {
        (viewport.top() + edge - pos.y) / edge
    } else if pos.y > viewport.bottom() - edge {
        -(pos.y - viewport.bottom() + edge) / edge
    } else {
        return;
    };
    // Logical pixels per second, independent of display scale and frame rate.
    // No animation tail: moving away from the edge or dropping stops at once.
    let delta = strength * 900.0 * ui.input(|input| input.stable_dt.min(0.05));
    ui.scroll_with_delta_animation(vec2(0.0, delta), egui::style::ScrollAnimation::none());
    ui.ctx().request_repaint();
}

fn dragged_items(
    item: &PlayableItem,
    picked: bool,
    picked_songs: &[PlayableItem],
) -> Vec<PlayableItem> {
    if picked && !picked_songs.is_empty() {
        picked_songs.to_vec()
    } else {
        vec![item.clone()]
    }
}

fn drag_label(locale: Locale, track: &DragTrack) -> String {
    match track.items.as_slice() {
        [] => track.title.clone(),
        [item] => item.name().to_string(),
        items => ngettext(
            locale,
            // Translators: The label beside the pointer while several items are dragged. {count} is how many.
            "{count} item",
            "{count} items",
            items.len() as u32,
        )
        .replace("{count}", &items.len().to_string()),
    }
}

/// The id of the context menu of the item `key` in a card, one per card
/// even where the page shows the item twice. The uis of a page's shelves
/// carry one and the same id, so an id made from the item alone is shared
/// by its cards in two shelves (a favourite artist is also on a later
/// shelf): the second card's popup then shuts the menu the first just
/// opened. Call once per card and pass, in the same order every frame.
pub fn menu_id(ui: &Ui, id_key: &str, key: &str) -> egui::Id {
    let base = ui.make_persistent_id((id_key, key));
    let pass = ui.ctx().cumulative_pass_nr();
    let nth = ui.ctx().data_mut(|data| {
        let seen = data.get_temp_mut_or_insert_with(base.with("seen"), || (pass, 0_u32));
        if seen.0 != pass {
            *seen = (pass, 0);
        }
        seen.1 += 1;
        seen.1 - 1
    });
    base.with(nth)
}

/// Makes a card or row of an album, playlist, mix or artist a drag source,
/// carrying its URI to the sidebar's playlists and collection and to the
/// queue. Call after drawing it, with the card's response.
pub fn context_drag_source(
    ui: &Ui,
    response: &egui::Response,
    uri: &str,
    title: &str,
    image: Option<&str>,
) {
    if ui.is_enabled() && response.drag_started_by(egui::PointerButton::Primary) {
        egui::DragAndDrop::set_payload(
            ui.ctx(),
            DragContext {
                uri: uri.to_string(),
                title: title.to_string(),
                image: image.map(str::to_string),
            },
        );
    }
}

/// Makes a track or video row a drag source, carrying its `PlayableItem`
/// payload to the sidebar's playlists, collection, and queue.
pub fn track_drag_source(
    ui: &Ui,
    response: &egui::Response,
    item: &PlayableItem,
    image: Option<&str>,
) {
    if ui.is_enabled() && response.drag_started_by(egui::PointerButton::Primary) {
        egui::DragAndDrop::set_payload(
            ui.ctx(),
            DragTrack {
                title: item.name().to_string(),
                image: image.map(str::to_string),
                items: vec![item.clone()],
                from: None,
                source_playlist: None,
            },
        );
    }
}

/// Esc abandons a drag in progress: no target takes it on release.
pub fn cancel_drag_on_escape(ctx: &egui::Context) {
    if egui::DragAndDrop::has_any_payload(ctx)
        && ctx.input(|input| input.key_pressed(egui::Key::Escape))
    {
        egui::DragAndDrop::clear_payload(ctx);
    }
}

/// The chip that rides the pointer while a song is being dragged.
pub fn drag_ghost(ctx: &egui::Context, palette: &Palette, locale: Locale) {
    // A song and a sidebar row ride the pointer the same way.
    let chip = egui::DragAndDrop::payload::<DragTrack>(ctx)
        .map(|track| (drag_label(locale, &track), track.image.clone()))
        .or_else(|| {
            egui::DragAndDrop::payload::<DragEntry>(ctx)
                .map(|entry| (entry.title.clone(), entry.image.clone()))
        })
        .or_else(|| {
            egui::DragAndDrop::payload::<DragContext>(ctx)
                .map(|card| (card.title.clone(), card.image.clone()))
        });
    let Some((title, image)) = chip else {
        return;
    };
    // The payload lives through the release frame; the chip should not.
    if !ctx.input(|input| input.pointer.any_down()) {
        return;
    }
    let Some(pos) = ctx.pointer_latest_pos() else {
        return;
    };
    let palette = &menu_palette(palette);
    let fill = palette.overlay;
    let ghost = super::dialogs::overlay_palette(palette, fill);
    egui::Area::new(egui::Id::new("drag-ghost"))
        .order(egui::Order::Tooltip)
        .interactable(false)
        .fixed_pos(pos + vec2(16.0, 6.0))
        .show(ctx, |ui| {
            ui.set_opacity(0.9);
            egui::Frame::new()
                .fill(fill)
                .stroke(Stroke::new(1.0, ghost.outline))
                .corner_radius(CornerRadius::same(theme::RADIUS))
                .inner_margin(egui::Margin::symmetric(10, 6))
                .shadow(egui::epaint::Shadow {
                    offset: [0, 4],
                    blur: 16,
                    spread: 0,
                    color: ghost.shadow,
                })
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.set_max_width(280.0);
                        ui.spacing_mut().item_spacing.x = 8.0;
                        cover(ui, &ghost, image.as_deref(), 24.0, 4.0, Icon::Music);
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(&title)
                                    .font(theme::medium(13.0))
                                    .color(ghost.text),
                            )
                            .truncate()
                            .selectable(false),
                        );
                    });
                });
        });
}

/// TIDAL's explicit badge: 16 x 16, radius 4. The logged-in player draws it
/// as a light square behind a dark bold "E" (the stylesheet's #141414 fill
/// with a white 35 % glyph only shows logged out).
pub fn explicit_badge(ui: &mut Ui, palette: &Palette) -> Rect {
    explicit_badge_key(ui, palette, None)
}

pub(crate) fn explicit_badge_key(ui: &mut Ui, palette: &Palette, key: Option<&str>) -> Rect {
    let (rect, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
    paint_explicit_key(ui, palette, rect, key);
    rect
}

/// [`explicit_badge`] painted in a 16 x 16 `rect` the caller placed.
pub fn paint_explicit(ui: &Ui, palette: &Palette, rect: Rect) {
    paint_explicit_key(ui, palette, rect, None);
}

pub(crate) fn paint_explicit_key(ui: &Ui, palette: &Palette, rect: Rect, key: Option<&str>) {
    let luna = key.is_some() && super::plugin_dom::on();
    let look = key
        .filter(|_| luna)
        .and_then(super::plugin_dom::anchor_look);
    // Real TIDAL paints its explicit chip light neutral (`#e6e6e6`) with dark
    // ink on both dark and light Luna themes (`tidal-light`, `tidalcustomtheme`),
    // while keeping Tidalfast's un-themed light look identical when no theme runs.
    // A native theme marks the palette as themed too, but its badge is the one
    // drawn without Luna.
    let native = crate::native_theme::is_active();
    let themed = palette.themed && !native && !super::plugin_dom::light_look(palette);
    let themed_badge = luna && (look.is_some() || themed);
    let (default_fill, default_ink) = if palette.dark || themed_badge {
        (
            Color32::from_gray(0xe6),
            Color32::from_rgb(0x10, 0x10, 0x10),
        )
    } else {
        (palette.secondary, palette.window)
    };
    let (fill, ink) = if let Some(key) = key
        && luna
    {
        let explicit_fill = look.as_ref().and_then(|l| l.fill).filter(|c| c.a() > 0);
        let ink = super::plugin_dom::look_text(key, look.as_deref(), default_ink);
        let fill = explicit_fill.unwrap_or_else(|| {
            if !themed_badge || super::plugin_dom::contrast(default_fill, ink) >= 2.0 {
                default_fill
            } else {
                Color32::from_rgb(0x18, 0x18, 0x1b)
            }
        });
        super::plugin_dom::claim_fill_of(key);
        super::plugin_dom::claim_words_of(key);
        (fill, ink)
    } else {
        (default_fill, default_ink)
    };
    ui.painter().rect_filled(rect, CornerRadius::same(4), fill);
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        "E",
        theme::bold(10.0),
        ink,
    );
}

/// TIDAL's upload badge after an uploaded song's title: the 16-point chip
/// (white at 10 %, radius 4) with a grey up arrow, as on upload cards.
pub fn upload_badge(ui: &mut Ui, palette: &Palette) {
    let (rect, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
    ui.painter().rect_filled(
        rect,
        CornerRadius::same(4),
        palette.text.gamma_multiply(0.1),
    );
    Icon::ArrowUp
        .image(palette.secondary, 14.0)
        .paint_at(ui, Rect::from_center_size(rect.center(), Vec2::splat(14.0)));
}

/// The "AI" badge TIDAL puts after a track made with AI, drawn like the
/// explicit badge.
pub fn ai_badge(ui: &mut Ui, palette: &Palette) {
    let (rect, _) = ui.allocate_exact_size(vec2(22.0, 16.0), Sense::hover());
    let (fill, ink) = if palette.dark {
        (
            Color32::from_gray(0xe6),
            Color32::from_rgb(0x10, 0x10, 0x10),
        )
    } else {
        (palette.secondary, palette.window)
    };
    ui.painter().rect_filled(rect, CornerRadius::same(4), fill);
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        "AI",
        theme::bold(10.0),
        ink,
    );
}

/// TIDAL's downloaded mark after a song's title: the download arrow in the
/// accent once kept, a filling ring while it downloads, nothing otherwise.
pub fn offline_badge(
    ui: &mut Ui,
    downloads: &crate::model::Downloads,
    palette: &Palette,
    uri: &str,
) {
    let kept = downloads.is_kept(uri);
    let pending = downloads.pending.get(uri).copied();
    if !kept && pending.is_none() {
        return;
    }
    let (rect, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
    if kept {
        theme::paint_icon(ui, Icon::Download, rect, 14.0, palette.accent);
    } else if let Some((received, total)) = pending {
        let progress = total
            .filter(|total| *total > 0)
            .map_or(0.0, |total| received as f32 / total as f32);
        super::collection::progress_ring(ui, rect.center(), 6.0, progress, palette);
    }
}

/// The column widths of TIDAL's track table for one table width.
#[derive(Clone, Copy, Debug)]
pub(crate) struct TidalColumns {
    pub number: f32,
    pub cover: f32,
    pub title: f32,
    pub artist: f32,
    pub album: f32,
    pub added_by: f32,
    pub added: f32,
    pub time: f32,
    /// The BPM and KEY columns after the time, 0 unless
    /// [`with_dj_columns`] is on.
    pub bpm: f32,
    pub key: f32,
    /// Columns Luna plugins insert before the time (Tidal Tags), 0 without.
    pub extra: f32,
    /// The row buttons ("…", "+" and the heart) have their own cell after
    /// the time. In a narrow table they have none: the "…" alone shows
    /// over the row's right end under the pointer.
    pub buttons: bool,
}

/// TIDAL's track tables give columns up in a narrow page (a 1000-point
/// window, or a page beside the open play queue) rather than squeeze them.
/// Narrower than this the table keeps its #, cover and title, and the "…"
/// over the row's end under the pointer (TIDAL's album, playlist, mix and
/// Tracks pages, 314 wide beside the queue).
pub(crate) const TABLE_TITLE_ONLY: f32 = 600.0;
/// Narrower than this the artist sits beside the title, the time and the
/// row buttons still gone (TIDAL's album at 662: title 315, artist 305).
/// TIDAL showed every column at 1104; where between 662 and 1104 the time
/// comes back was not captured, and 800 is an estimate.
pub(crate) const TABLE_NO_TIME: f32 = 800.0;

thread_local! {
    static DJ_COLUMNS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static TOP_TRACKS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Runs `draw` with the track tables it paints laid out as an artist's Top
/// Tracks: narrow, TIDAL keeps their title, artist and album side by side
/// (only the time, BPM, key and buttons go).
pub(crate) fn with_top_tracks_columns<R>(draw: impl FnOnce() -> R) -> R {
    TOP_TRACKS.with(|on| on.set(true));
    let result = draw();
    TOP_TRACKS.with(|on| on.set(false));
    result
}

/// [`tidal_columns`] in a table narrower than [`TABLE_NO_TIME`].
fn narrow_columns(width: f32, number: f32, show_cover: bool, show_album: bool) -> TidalColumns {
    let cover = if show_cover { 54.0 } else { 0.0 };
    let rest = (width - number - cover).max(0.0);
    let (title, artist, album) = if TOP_TRACKS.with(std::cell::Cell::get) {
        if show_album {
            (rest / 3.0, rest / 3.0, rest / 3.0)
        } else {
            (rest / 2.0, rest / 2.0, 0.0)
        }
    } else if width < TABLE_TITLE_ONLY {
        (rest, 0.0, 0.0)
    } else {
        // TIDAL at 662: the title 10 wider than the artist.
        ((rest + 10.0) / 2.0, (rest - 10.0) / 2.0, 0.0)
    };
    TidalColumns {
        number,
        cover,
        title,
        artist,
        album,
        added_by: 0.0,
        added: 0.0,
        time: 0.0,
        bpm: 0.0,
        key: 0.0,
        extra: 0.0,
        buttons: false,
    }
}

/// Runs `draw` with TIDAL's BPM and KEY columns added to the track tables
/// it paints (an artist's Top Tracks).
pub(crate) fn with_dj_columns<R>(draw: impl FnOnce() -> R) -> R {
    DJ_COLUMNS.with(|on| on.set(true));
    let result = draw();
    DJ_COLUMNS.with(|on| on.set(false));
    result
}

/// The least a cell keeps (its 16-point gap included) before an optional
/// column makes way: the title, the artist and the album.
const MIN_TITLE: f32 = 150.0;
const MIN_ARTIST: f32 = 120.0;
const MIN_ALBUM: f32 = 110.0;

/// TIDAL's widths: # 42, a cover cell of 54 on playlists, time 77, the
/// three row buttons 100, a date column of 140; the title runs 58 wider
/// than the artist column and an album column takes three quarters of the
/// artist's width (album page at 1472: title 655, artist 597; playlist at
/// 1104: title 288, artist 230, album 172).
pub(crate) fn tidal_columns(
    width: f32,
    numbered: bool,
    show_cover: bool,
    show_album: bool,
    show_added: bool,
    show_added_by: bool,
) -> TidalColumns {
    // Without the # column (a mix) TIDAL's buttons cell is 130 wide.
    let number = if numbered { 42.0 } else { 0.0 };
    if width < TABLE_NO_TIME {
        return narrow_columns(width, number, show_cover, show_album);
    }
    // With the BPM and KEY columns the time cell is 104 wide, BPM 102 and
    // KEY 34 before the buttons.
    let dj = DJ_COLUMNS.with(std::cell::Cell::get);
    let time = if dj { 104.0 } else { 77.0 };
    let (bpm, key) = if dj { (102.0, 34.0) } else { (0.0, 0.0) };
    let actions = if numbered { 100.0 } else { 130.0 } + super::plugin_dom::row_actions_width();
    let extra = super::plugin_dom::extra_columns(time);
    let fixed = number + time + bpm + key + actions + extra;
    // The optional columns TIDAL shows once the table is wide enough, each
    // dropped in turn (Added by, Date added, Album) when what is left
    // would cut the title, artist or album down to a stub, and at the
    // narrowest the covers go too (where a # column carries the play
    // control; without one the cover is that control).
    let mut with_added_by = show_added_by && width > 920.0;
    let mut with_added = show_added && width > 760.0;
    let mut with_album = show_album && width > 560.0;
    let mut with_cover = show_cover;
    loop {
        let cover = if with_cover { 54.0 } else { 0.0 };
        // TIDAL: 140 at 1104, 184 at 1472.
        let added = if with_added {
            (width * 0.125).round()
        } else {
            0.0
        };
        let added_by = if with_added_by { 130.0 } else { 0.0 };
        let rest = (width - fixed - cover - added - added_by).max(0.0);
        // Three quarters of the artist column at 1104, 0.83 at 1472.
        let album_share = if with_album {
            (0.75 + (width - 1104.0) * 0.000212).clamp(0.7, 0.9)
        } else {
            0.0
        };
        let artist = ((rest - 58.0) / (2.0 + album_share)).max(rest * 0.2);
        let album = artist * album_share;
        let fits = artist >= MIN_ARTIST
            && (!with_album || album >= MIN_ALBUM)
            && rest - artist - album >= MIN_TITLE;
        if !fits && with_added_by {
            with_added_by = false;
        } else if !fits && with_added {
            with_added = false;
        } else if !fits && with_album {
            with_album = false;
        } else if !fits && with_cover && numbered {
            with_cover = false;
        } else {
            // Nothing left to drop: the title and artist share what there is.
            let artist = artist.max(MIN_ARTIST.min(rest * 0.4));
            let album = if with_album {
                artist * album_share
            } else {
                0.0
            };
            let title = (rest - artist - album).max(0.0);
            return TidalColumns {
                number,
                cover,
                title,
                artist,
                album,
                added_by,
                added,
                time,
                bpm,
                key,
                extra,
                buttons: true,
            };
        }
    }
}

/// The Camelot badge colours of a code such as "5A": TIDAL's tag fills
/// and texts by wheel number.
/// A row's BPM cell: the number, or "-" when TIDAL has none, as TIDAL shows it.
fn bpm_label(bpm: Option<u32>) -> String {
    bpm.map_or_else(|| "-".to_owned(), |bpm| bpm.to_string())
}

/// Standard musical key label for TIDAL's `key` and `key_scale` when
/// "Alphanumeric keys" (Camelot notation) is turned off (e.g. `"CSharp"` +
/// `"MINOR"` -> `"C#m"`, `"A"` + `"MAJOR"` -> `"A"`). Returns `"-"` for
/// unknown values.
fn musical_key_label(key: &str, scale: &str) -> String {
    let root = match key {
        "A" => "A",
        "Ab" => "Ab",
        "ASharp" | "A#" => "A#",
        "B" => "B",
        "Bb" => "Bb",
        "C" => "C",
        "Cb" => "Cb",
        "CSharp" | "C#" => "C#",
        "D" => "D",
        "Db" => "Db",
        "DSharp" | "D#" => "D#",
        "E" => "E",
        "Eb" => "Eb",
        "F" => "F",
        "FSharp" | "F#" => "F#",
        "G" => "G",
        "Gb" => "Gb",
        "GSharp" | "G#" => "G#",
        _ => return "-".to_owned(),
    };
    match scale.to_ascii_uppercase().as_str() {
        "MAJOR" => root.to_owned(),
        "MINOR" => format!("{root}m"),
        _ => "-".to_owned(),
    }
}

/// TIDAL 2.49.0 `MarketPill` status variant for a Camelot code (`1A`..`12B`).
fn camelot_status(code: &str) -> &'static str {
    let number: u32 = code
        .trim_end_matches(['A', 'B'])
        .parse()
        .unwrap_or_default();
    match number {
        10 | 11 => "insight",
        12 | 1 => "emphasis",
        2 | 3 => "success",
        4 | 5 => "warning",
        6 | 7 => "critical",
        8 | 9 => "alpha",
        _ => "normal",
    }
}

fn camelot_colors(code: &str, dark: bool) -> (Color32, Color32) {
    let (fill, text) = match camelot_status(code) {
        "insight" => ((30, 0, 51), (194, 110, 255)),
        "emphasis" => ((0, 21, 51), (74, 149, 255)),
        "success" => ((0, 51, 17), (22, 217, 86)),
        "warning" => ((51, 26, 0), (255, 159, 64)),
        "critical" => ((51, 0, 9), (255, 90, 118)),
        "alpha" => ((51, 0, 38), (255, 67, 208)),
        _ => {
            return if dark {
                (
                    Color32::from_white_alpha(20),
                    Color32::from_white_alpha(140),
                )
            } else {
                (
                    Color32::from_black_alpha(16),
                    Color32::from_black_alpha(160),
                )
            };
        }
    };
    (
        Color32::from_rgb(fill.0, fill.1, fill.2),
        Color32::from_rgb(text.0, text.1, text.2),
    )
}

/// Applies an optional CSS `filter` color matrix and opacity multiplier to an
/// egui premultiplied `Color32`.
fn apply_css_color_filter(
    color: Color32,
    filter: Option<&crate::css_filter::ColorFilter>,
    opacity: f32,
) -> Color32 {
    if filter.is_none() && (opacity - 1.0).abs() <= 1e-4 {
        return color;
    }
    let [r, g, b, a] = color.to_srgba_unmultiplied();
    let [nr, ng, nb] = filter.map_or([r, g, b], |f| f.apply_color([r, g, b]));
    let na = (f32::from(a) * opacity.clamp(0.0, 1.0))
        .round()
        .clamp(0.0, 255.0) as u8;
    Color32::from_rgba_unmultiplied(nr, ng, nb, na)
}

/// Resolved visual properties for a Camelot `MarketPill` badge after applying
/// `--market-pill-*` CSS variables, anchor styles, and CSS `filter` rules
/// (such as `filter: grayscale(1)` for monochrome themes or plugins).
struct KeyPillStyle {
    fill: Color32,
    ink: Color32,
    radius: CornerRadius,
    border: Option<(f32, Color32)>,
}

fn resolve_key_pill_style(
    code: &str,
    dark: bool,
    key_anchor: Option<&str>,
    pill_anchor: Option<&str>,
    label_anchor: Option<&str>,
) -> KeyPillStyle {
    let status = camelot_status(code);
    let (mut fill, mut ink) = camelot_colors(code, dark);
    let mut radius = CornerRadius::same(10);
    let mut border: Option<(f32, Color32)> = None;

    if super::plugin_dom::on() {
        let (tok_bg, tok_fg) = super::plugin_dom::market_pill_colors(status, dark);
        if let Some(bg) = tok_bg {
            fill = bg;
        }
        if let Some(fg) = tok_fg {
            ink = fg;
        }
        let cell_look = key_anchor.and_then(super::plugin_dom::anchor_look);
        let pill_look = pill_anchor.and_then(super::plugin_dom::anchor_look);
        let label_look = label_anchor.and_then(super::plugin_dom::anchor_look);
        if let Some(pl) = pill_look.as_deref() {
            pl.claim_fill();
            pl.claim_border();
            pl.claim_layers();
            if let Some(bg) = pl.fill {
                fill = bg;
            }
            if let Some(corners) = pl.corners {
                radius = corners;
            }
            if let Some((widths, color)) = pl.sides {
                let w = widths.into_iter().fold(0.0_f32, f32::max);
                if w > 0.0 && color.a() > 0 {
                    border = Some((w, color));
                }
            } else if let Some(styled) = &pl.sides_styled
                && let Some((&w, &color)) = styled
                    .widths
                    .iter()
                    .zip(styled.colors.iter())
                    .find(|&(&w, &c)| w > 0.0 && c.a() > 0)
            {
                border = Some((w, color));
            }
        }
        if let Some(fg) = label_look
            .as_deref()
            .and_then(|l| l.text)
            .or_else(|| pill_look.as_deref().and_then(|l| l.text))
            .or_else(|| cell_look.as_deref().and_then(|l| l.text))
        {
            ink = fg;
        }
        let mut opacity = 1.0_f32;
        if let Some(op) = cell_look.as_deref().and_then(|l| l.opacity) {
            opacity *= op;
        }
        if let Some(op) = pill_look.as_deref().and_then(|l| l.opacity) {
            opacity *= op;
        }
        // Apply CSS `filter` from cell -> pill -> label so rules like
        // `[data-test="track-row-key"] { filter: grayscale(1); }` or
        // `[class*="marketPill"] { filter: saturate(0); }` work natively.
        for anchor in [key_anchor, pill_anchor, label_anchor]
            .into_iter()
            .flatten()
        {
            if let Some((flt, f_op)) = super::plugin_dom::host_filter(anchor) {
                fill = apply_css_color_filter(fill, flt.as_ref(), f_op);
                ink = apply_css_color_filter(ink, flt.as_ref(), f_op);
                if let Some((w, bc)) = border {
                    border = Some((w, apply_css_color_filter(bc, flt.as_ref(), f_op)));
                }
            }
        }
        if (opacity - 1.0).abs() > 1e-4 {
            fill = apply_css_color_filter(fill, None, opacity);
            ink = apply_css_color_filter(ink, None, opacity);
            if let Some((w, bc)) = border {
                border = Some((w, apply_css_color_filter(bc, None, opacity)));
            }
        }
    }

    KeyPillStyle {
        fill,
        ink,
        radius,
        border,
    }
}

/// The column headings above a track table. Answers with the heading that
/// was clicked, so the table can sort by it.
// The column switches and the language are independent inputs of one
// drawing call; a struct would exist only to carry them here.
#[expect(clippy::fn_params_excessive_bools, clippy::too_many_arguments)]
pub fn table_header(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    show_album: bool,
    show_added: bool,
    show_added_by: bool,
    show_cover: bool,
    numbered: bool,
    sort: Option<crate::model::TableSort>,
    list: Option<&str>,
) -> Option<crate::model::SortColumn> {
    use crate::model::SortColumn;
    let width = ui.available_width();
    // Luna: the list's heading row (`list:<l>:header`) and its column
    // headings, whose words a plugin may rewrite or hide (uwu-ifier's
    // "Titwe"); drawn in TIDAL's capitals.
    let list_key = list.map(crate::luna::dom_anchors::keys::list);
    let border = table_header_border(list);
    let [top, bottom] = border.as_ref().map_or([0.0; 2], |(s, ..)| [s[0], s[2]]);
    // TIDAL: 36 high, 12-point semibold capitals in white at 60 %; a theme's
    // border lies inside the 36 (see [`table_header_height`]).
    let outer_height = table_header_height(list);
    let (outer, _) = ui.allocate_exact_size(vec2(width, outer_height), Sense::hover());
    if let Some((sides, color, radius)) = border {
        paint_border(ui.painter(), outer, sides, color, radius);
    }
    // An album's or playlist's heading shares its first row's box, whose
    // top border lies over the heading's words (the row draws the box, see
    // [`joined_header_top`]).
    let joined = joined_header_box(list).map_or(0.0, |(sides, ..)| sides[0]);
    if let Some(list) = list {
        let frame = ui.ctx().cumulative_pass_nr();
        ui.data_mut(|d| d.insert_temp(joined_header_id(list), (frame, outer.top())));
    }
    let rect = Rect::from_min_size(
        outer.min + vec2(0.0, top + joined),
        vec2(width, (outer_height - top - bottom).max(0.0)),
    );
    let mut time_rect = None;
    let mut album_rect = None;
    let mut added_rect = None;
    let font = theme::semibold(12.0);
    let color =
        super::plugin_dom::list_heading_ink().unwrap_or_else(|| palette.text.gamma_multiply(0.6));
    let cols = tidal_columns(
        width,
        numbered,
        show_cover,
        show_album,
        show_added,
        show_added_by,
    );
    let mut clicked = None;
    let mut header_cells: Vec<(String, Rect, Rect)> = Vec::new();
    let mut heading =
        |ui: &mut Ui, x: f32, text: &str, column: SortColumn, label: String, cell: Option<&str>| {
            let anchor = list_key.as_ref().zip(cell).map(|(l, c)| format!("{l}:{c}"));
            let label_key = anchor.as_ref().map(|a| format!("{a}:label"));
            let hidden = anchor
                .iter()
                .chain(label_key.iter())
                .any(|k| super::plugin_dom::hidden(k));
            let own = label_key
                .as_deref()
                .and_then(|k| match super::plugin_dom::text(k, "") {
                    std::borrow::Cow::Owned(t) => Some(t.to_uppercase()),
                    std::borrow::Cow::Borrowed(_) => None,
                });
            let text = own.as_deref().unwrap_or(text);
            let active = sort.filter(|sort| sort.column == column);
            let galley = ui.painter().layout_no_wrap(
                text.to_string(),
                font.clone(),
                egui::Color32::PLACEHOLDER,
            );
            let size = galley.size();
            let arrow_room = if active.is_some() { 13.0 } else { 0.0 };
            let top_left = pos2(x, rect.center().y - size.y / 2.0);
            let head =
                Rect::from_min_size(top_left, size + vec2(arrow_room, 0.0)).expand2(vec2(4.0, 8.0));
            // The heading's box and its words', for Luna's document.
            if let Some(cell) = cell {
                header_cells.push((cell.to_string(), head, Rect::from_min_size(top_left, size)));
            }
            // A hidden heading keeps its box, so its element stays.
            match cell {
                Some("time-col") => time_rect = Some(head),
                Some("album-col") => album_rect = Some(head),
                Some("added-col") => added_rect = Some(head),
                _ => {}
            }
            if hidden {
                return;
            }
            let response = ui.interact(head, ui.id().with(("table-header", text)), Sense::click());
            response.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), label.clone())
            });
            theme::focus_ring(ui, &response);
            let color = if active.is_some() {
                palette.accent
            } else if response.hovered() {
                palette.text
            } else if super::plugin_dom::on() {
                let sort_key = anchor.as_ref().map(|a| format!("{a}:sort"));
                let after_sort = sort_key
                    .as_deref()
                    .and_then(|k| {
                        super::plugin_dom::anchor_look(k)
                            .map(|l| super::plugin_dom::look_text(k, Some(&l), color))
                    })
                    .unwrap_or(color);
                label_key
                    .as_deref()
                    .and_then(|k| {
                        super::plugin_dom::anchor_look(k)
                            .map(|l| super::plugin_dom::look_text(k, Some(&l), after_sort))
                    })
                    .unwrap_or(after_sort)
            } else {
                color
            };
            ui.painter().galley(top_left, galley, color);
            if let Some(sort) = active {
                // Drawn, not typed: an arrow glyph relies on the loaded fonts
                // and rendered as a hollow box on some machines.
                let center = pos2(top_left.x + size.x + 8.0, rect.center().y);
                let (wing, tip) = if sort.ascending {
                    (2.8, -3.2)
                } else {
                    (-2.8, 3.2)
                };
                ui.painter().add(egui::Shape::convex_polygon(
                    vec![
                        center + vec2(-4.0, wing),
                        center + vec2(4.0, wing),
                        center + vec2(0.0, tip),
                    ],
                    color,
                    egui::Stroke::NONE,
                ));
            }
            if response.clicked() {
                clicked = Some(column);
            }
        };
    let sort_by = |text: &str| {
        gettext(
            locale,
            // Translators: {column} is a column heading of a song list, such as Title.
            "Sort by {column}",
        )
        .replace("{column}", text)
    };
    let mut x = rect.left();
    let title = pgettext(locale, "column heading", "TITLE");
    if numbered {
        heading(
            ui,
            x + 16.0,
            "#",
            SortColumn::Index,
            gettext(locale, "Sort by playlist order").into_owned(),
            Some("index-col"),
        );
        // TITLE heads the cover cell too.
        x += cols.number;
        heading(
            ui,
            x,
            &title,
            SortColumn::Title,
            sort_by(&title),
            Some("title-col"),
        );
    } else {
        // Without the #, TITLE heads its own column.
        heading(
            ui,
            x + cols.cover,
            &title,
            SortColumn::Title,
            sort_by(&title),
            Some("title-col"),
        );
    }
    x += cols.cover + cols.title;
    if cols.artist > 0.0 {
        let artist = pgettext(locale, "column heading", "ARTIST");
        heading(
            ui,
            x,
            &artist,
            SortColumn::Artist,
            sort_by(&artist),
            Some("artist-col"),
        );
        x += cols.artist;
    }
    if cols.album > 0.0 {
        let album = pgettext(locale, "column heading", "ALBUM");
        heading(
            ui,
            x,
            &album,
            SortColumn::Album,
            sort_by(&album),
            Some("album-col"),
        );
        x += cols.album;
    }
    if cols.added_by > 0.0 {
        let added_by = pgettext(locale, "column heading", "ADDED BY");
        heading(
            ui,
            x,
            &added_by,
            SortColumn::AddedBy,
            sort_by(&added_by),
            None,
        );
        x += cols.added_by;
    }
    if cols.added > 0.0 {
        let added = pgettext(locale, "column heading", "DATE ADDED");
        heading(
            ui,
            x,
            &added,
            SortColumn::Added,
            sort_by(&added),
            Some("added-col"),
        );
        x += cols.added;
    }
    if cols.extra > 0.0 {
        // Luna: columns plugins put before the time heading, cloned from
        // it (Tidal Tags), so read as headings.
        super::plugin_dom::extra_header(
            ui,
            pos2(x, rect.center().y),
            &super::plugin_dom::extra_column_widths(cols.time),
            super::plugin_slots::Look {
                color,
                size: 12.0,
                weight: 600,
                upper: true,
            },
        );
        x += cols.extra;
    }
    if cols.time > 0.0 {
        let time = pgettext(locale, "column heading", "TIME");
        heading(
            ui,
            x,
            &time,
            SortColumn::Duration,
            gettext(locale, "Sort by duration").into_owned(),
            Some("time-col"),
        );
        x += cols.time;
    }
    let mut music_rects = [None, None];
    if cols.bpm > 0.0 {
        for (i, (text, left, cell)) in [
            (pgettext(locale, "column heading", "BPM"), x, "bpm-col"),
            (
                pgettext(locale, "column heading", "KEY"),
                x + cols.bpm,
                "key-col",
            ),
        ]
        .into_iter()
        .enumerate()
        {
            // Luna: words a plugin rewrites or hides, as the other headings'.
            let anchor = list_key.as_ref().map(|l| format!("{l}:{cell}"));
            let sort_key = anchor.as_ref().map(|a| format!("{a}:sort"));
            let label_key = anchor.as_ref().map(|a| format!("{a}:label"));
            let own = label_key
                .as_deref()
                .and_then(|k| match super::plugin_dom::text(k, "") {
                    std::borrow::Cow::Owned(t) => Some(t.to_uppercase()),
                    std::borrow::Cow::Borrowed(_) => None,
                });
            let words_text = own.unwrap_or_else(|| text.into_owned());
            let ink = if super::plugin_dom::on() {
                let after_sort = sort_key
                    .as_deref()
                    .and_then(|k| {
                        super::plugin_dom::anchor_look(k)
                            .map(|l| super::plugin_dom::look_text(k, Some(&l), color))
                    })
                    .unwrap_or(color);
                label_key
                    .as_deref()
                    .and_then(|k| {
                        super::plugin_dom::anchor_look(k)
                            .map(|l| super::plugin_dom::look_text(k, Some(&l), after_sort))
                    })
                    .unwrap_or(after_sort)
            } else {
                color
            };
            let galley = ui.painter().layout_no_wrap(words_text, font.clone(), ink);
            let top_left = pos2(left, rect.center().y - galley.size().y / 2.0);
            let drawn = Rect::from_min_size(top_left, galley.size());
            let head = drawn.expand2(vec2(4.0, 8.0));
            music_rects[i] = Some(head);
            header_cells.push((cell.to_string(), head, drawn));
            if anchor
                .iter()
                .chain(sort_key.iter())
                .chain(label_key.iter())
                .any(|k| super::plugin_dom::hidden(k))
            {
                continue;
            }
            ui.painter().galley(top_left, galley, ink);
        }
    }
    if let Some(list) = list {
        super::plugin_dom::list_header(
            list,
            outer,
            super::plugin_dom::ListHeadings {
                time: time_rect,
                album: album_rect,
                added: added_rect,
                bpm: music_rects[0],
                key: music_rects[1],
            },
        );
        let cells: Vec<_> = header_cells
            .into_iter()
            .filter_map(|(cell, head, words)| {
                Some((
                    cell,
                    super::plugin_dom::rect(head)?,
                    super::plugin_dom::rect(words)?,
                ))
            })
            .collect();
        super::plugin_dom::note(|f| {
            if let Some(l) = f.lists.iter_mut().rev().find(|l| {
                l.id == list || l.id.strip_prefix(list).is_some_and(|r| r.starts_with('#'))
            }) {
                l.header_cells = cells;
            }
        });
    }
    clicked
}

/// A theme's border on `list`'s heading row. An album's table is in the
/// page's flow, so it takes room; a theme's rule also reaches a playlist's
/// heading, which is laid out the same.
pub(crate) fn table_header_border(list: Option<&str>) -> Option<([f32; 4], Color32, f32)> {
    let key = crate::luna::dom_anchors::keys::list(list?);
    super::plugin_dom::box_border(&format!("{key}:header"))
}

/// A theme's borders on the boxes TIDAL's virtual list wraps a track row
/// in (`div[k] > div > div._tableRow_`): Abyss Neptune's
/// `[data-test="media-table"] > div > div > div { border: 1px solid ... }`
/// lines each row and its macOS variant's `> div > div { border-radius:
/// 8px; border: 1px solid ... }` boxes it, round the row's rect with the
/// box's own corners; the last field is `true` for the outer box. Empty
/// without a theme.
pub(crate) fn row_wrapper_borders(list: &str, index: usize) -> Vec<([f32; 4], Color32, f32, bool)> {
    super::plugin_dom::row_wrapper_borders_cached(list, index)
        .into_iter()
        .flatten()
        .collect()
}

/// Whether `list`'s heading row sits in its first row's box: TIDAL 2.47.0's
/// album (the first `div._nativeRowWrapper_20e35be` holds `div._tableHeader_`
/// and the first `div[data-type=mediaItem]`) and playlist (its virtual
/// list's first `div[style]` holds the heading and the first
/// `div[draggable]`).
fn joins_heading(list: &str) -> bool {
    list.starts_with("album:") || list.starts_with("playlist:")
}

/// The height of `list`'s heading row with a theme's border: TIDAL's
/// `._tableHeader_ebaf366 { height: 36px }` under its `*, ::before, ::after
/// { box-sizing: border-box }` holds the border inside the 36 (Abyss
/// Neptune's 1-point lines round it leave its rows where TIDAL has them);
/// only a theme's `box-sizing: content-box` adds the border to it.
pub(crate) fn table_header_height(list: Option<&str>) -> f32 {
    let Some((sides, ..)) = table_header_border(list) else {
        return 36.0;
    };
    let key = format!(
        "{}:header",
        crate::luna::dom_anchors::keys::list(list.unwrap_or_default())
    );
    if super::plugin_dom::content_box(&key) {
        36.0 + sides[0] + sides[2]
    } else {
        36.0_f32.max(sides[0] + sides[2])
    }
}

/// A theme's border on the box an album's or playlist's heading row shares
/// with its first row ([`joins_heading`]).
pub(crate) fn joined_header_box(list: Option<&str>) -> Option<([f32; 4], Color32, f32)> {
    let list = list.filter(|l| joins_heading(l))?;
    super::plugin_dom::box_border(&crate::luna::dom_anchors::keys::row_cell(list, 0, "slot"))
}

/// A theme's border on the box TIDAL 2.47.0 lays a playlist's virtual list
/// in (`div[role=table] > div[style]`, the heading and every row inside
/// it), painted round `rect`, the heading and the rows.
pub(crate) fn paint_list_sizer(ui: &Ui, list: &str, rect: Rect) {
    if !list.starts_with("playlist:") {
        return;
    }
    let key = format!("{}:sizer", crate::luna::dom_anchors::keys::list(list));
    if let Some((sides, color, radius)) = super::plugin_dom::box_border(&key) {
        paint_border(ui.painter(), rect, sides, color, radius);
    }
}

fn joined_header_id(list: &str) -> egui::Id {
    egui::Id::new(("list-heading-top", list))
}

/// Where `list`'s heading row began this pass, for the box its first row
/// shares with it: the first row draws that box from there.
pub(crate) fn joined_header_top(ctx: &egui::Context, list: &str) -> Option<f32> {
    let frame = ctx.cumulative_pass_nr();
    ctx.data(|d| d.get_temp::<(u64, f32)>(joined_header_id(list)))
        .filter(|(drawn, _)| *drawn == frame)
        .map(|(_, top)| top)
}

/// A border of `sides` (top, right, bottom, left) round `rect` painted in
/// the gradient `g`, as `border-image: <gradient> 1` paints it: each side's
/// strip shows the part of the gradient laid over the whole box.
fn paint_border_image(
    painter: &egui::Painter,
    rect: Rect,
    sides: [f32; 4],
    g: &super::theme_gradient::Angled,
) {
    // Stops at lengths sit along the whole box's line, not the strip's.
    let g =
        &*super::theme_gradient::for_line(g, super::theme_gradient::line_length(g, rect.size()));
    let [t, r, b, l] = sides;
    for (side, (w, strip)) in [
        (
            t,
            Rect::from_min_max(rect.min, pos2(rect.max.x, rect.min.y + t)),
        ),
        (
            r,
            Rect::from_min_max(pos2(rect.max.x - r, rect.min.y), rect.max),
        ),
        (
            b,
            Rect::from_min_max(pos2(rect.min.x, rect.max.y - b), rect.max),
        ),
        (
            l,
            Rect::from_min_max(rect.min, pos2(rect.min.x + l, rect.max.y)),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        if w <= 0.0 {
            continue;
        }
        // The strip's share of the gradient over the whole row.
        let horizontal = (g.angle - 90.0).abs() < 0.01 || (g.angle - 270.0).abs() < 0.01;
        let (from, to) = if horizontal {
            (
                (strip.min.x - rect.min.x) / rect.width().max(1.0),
                (strip.max.x - rect.min.x) / rect.width().max(1.0),
            )
        } else {
            (
                (strip.min.y - rect.min.y) / rect.height().max(1.0),
                (strip.max.y - rect.min.y) / rect.height().max(1.0),
            )
        };
        let part: std::borrow::Cow<'_, super::theme_gradient::Angled> = if (to - from) < 1.0 - 1e-3
        {
            let mut sliced = g.clone();
            sliced.stops = (0..=8)
                .map(|i| {
                    let at = i as f32 / 8.0;
                    (
                        at,
                        super::theme_gradient::color_at(g, from + (to - from) * at),
                    )
                })
                .collect();
            std::borrow::Cow::Owned(sliced)
        } else {
            std::borrow::Cow::Borrowed(g)
        };
        // A strip across the gradient's line (a top or bottom one under a
        // gradient to the right, a side one under one downward) lies at
        // the row's fractional place: Chromium covers the pixels it partly
        // reaches in part (TIDAL's list rows sit at fractional offsets),
        // where a mesh fills only the pixels whose centres it holds.
        let vertical = (g.angle % 180.0).abs() < 0.01;
        let across_y = horizontal && side % 2 == 0;
        let across_x = vertical && side % 2 == 1;
        if across_y || across_x {
            let ppp = painter.ctx().pixels_per_point();
            for (piece, cover) in pixel_cover(strip, across_y, ppp).into_iter().flatten() {
                if (cover - 1.0).abs() < 1e-3 {
                    super::theme_gradient::paint(
                        painter,
                        piece,
                        None,
                        &part,
                        part.angle,
                        part.position,
                    );
                } else {
                    let mut shaded = part.as_ref().clone();
                    for s in &mut shaded.stops {
                        s.1 = s.1.gamma_multiply(cover);
                    }
                    super::theme_gradient::paint(
                        painter,
                        piece,
                        None,
                        &shaded,
                        shaded.angle,
                        shaded.position,
                    );
                }
            }
        } else {
            super::theme_gradient::paint(painter, strip, None, &part, part.angle, part.position);
        }
    }
}

/// `strip` cut along y (`along_y`) or x into whole device pixels, each with
/// the share of it the strip covers: the partly covered pixel at each end,
/// and the fully covered ones between. A strip on whole pixels is itself.
fn pixel_cover(strip: Rect, along_y: bool, ppp: f32) -> [Option<(Rect, f32)>; 3] {
    let (a, b) = if along_y {
        (strip.min.y * ppp, strip.max.y * ppp)
    } else {
        (strip.min.x * ppp, strip.max.x * ppp)
    };
    let piece = |from: f32, to: f32| {
        if along_y {
            Rect::from_min_max(pos2(strip.min.x, from / ppp), pos2(strip.max.x, to / ppp))
        } else {
            Rect::from_min_max(pos2(from / ppp, strip.min.y), pos2(to / ppp, strip.max.y))
        }
    };
    const EPS: f32 = 1e-3;
    let (first, last) = (a.floor(), b.ceil());
    if b - a <= EPS {
        return [None; 3];
    }
    if (a - a.round()).abs() < EPS && (b - b.round()).abs() < EPS {
        return [Some((strip, 1.0)), None, None];
    }
    if last - first <= 1.0 {
        return [Some((piece(first, last), b - a)), None, None];
    }
    let mut out = [None; 3];
    let mut len = 0;
    let (inner_a, inner_b) = (a.ceil(), b.floor());
    if inner_a - a > EPS {
        out[len] = Some((piece(first, inner_a), inner_a - a));
        len += 1;
    }
    if inner_b > inner_a {
        out[len] = Some((piece(inner_a, inner_b), 1.0));
        len += 1;
    }
    if b - inner_b > EPS {
        out[len] = Some((piece(inner_b, last), b - inner_b));
    }
    out
}

/// A border of `sides` (top, right, bottom, left) round `rect`: one stroke
/// with `radius` corners when the sides match, else a line on each side
/// that has one.
pub(crate) fn paint_border(
    painter: &egui::Painter,
    rect: Rect,
    sides: [f32; 4],
    color: Color32,
    radius: f32,
) {
    let [top, right, bottom, left] = sides;
    if sides.iter().all(|w| (w - top).abs() < 0.01) {
        if top > 0.0 {
            // `Inside` lays the stroke within `rect`, as CSS lays a
            // border within its box.
            painter.rect_stroke(
                rect,
                radius,
                egui::Stroke::new(top, color),
                egui::StrokeKind::Inside,
            );
        }
        return;
    }
    let v_top = (rect.top() + top).min(rect.bottom());
    let v_bottom = (rect.bottom() - bottom).max(v_top);
    let edges = [
        (top, Rect::from_min_max(rect.min, pos2(rect.right(), v_top))),
        (
            right,
            Rect::from_min_max(
                pos2((rect.right() - right).max(rect.left()), v_top),
                pos2(rect.right(), v_bottom),
            ),
        ),
        (
            bottom,
            Rect::from_min_max(pos2(rect.left(), v_bottom), rect.max),
        ),
        (
            left,
            Rect::from_min_max(
                pos2(rect.left(), v_top),
                pos2((rect.left() + left).min(rect.right()), v_bottom),
            ),
        ),
    ];
    for (width, edge) in edges {
        if width > 0.0 && edge.width() > 0.0 && edge.height() > 0.0 {
            painter.rect_filled(edge, 0.0, color);
        }
    }
}

/// The corners of a track row's hover and picked fill: TIDAL paints it on
/// the row's cells, so its ends take the first and the last cell's radius
/// (Tidal TUI's `div:first-child`, `div:last-child { border-radius }`
/// squares them), TIDAL's 5 where no theme gives one.
#[cfg(test)]
pub(crate) fn row_fill_corners(list: &str, index: usize) -> CornerRadius {
    super::plugin_dom::row_fill_corners_cached(list, index)
}

/// Paints TIDAL's cells of one track row: #, cover, title, artist, album,
/// added by, date added, time, and the "…", "+" and heart buttons. Answers
/// with the cell holding the play control.
#[expect(clippy::too_many_arguments)]
fn tidal_row_cells(
    ui: &mut Ui,
    app: &mut App,
    row: &TrackRow<'_>,
    rect: Rect,
    hovered: bool,
    is_current: bool,
    playing: bool,
    unavailable: bool,
    list: Option<&str>,
    playlist_index: Option<u32>,
) -> Rect {
    let palette = app.palette;
    let playing_ink = super::player_bar::title_ink(app, is_current);
    let painter = ui.painter().clone();
    let cols = tidal_columns(
        rect.width(),
        row.numbered,
        row.show_cover,
        row.show_album,
        row.show_added,
        row.show_added_by,
    );
    // TIDAL fills each cell white at 10 % under the pointer and on the
    // picked rows, rounding the row's two ends by 5.
    // A disabled row does not light up as playable.
    let lit = hovered && !unavailable;
    if row.picked || lit {
        let corners = list.map_or(CornerRadius::same(5), |l| {
            super::plugin_dom::row_fill_corners_cached(l, row.index)
        });
        if let Some((own, round)) = super::theme_boxes::lit_song(corners).filter(|_| lit) {
            painter.rect_filled(rect, round, own);
            if row.picked {
                let picked = if palette.dark {
                    Color32::from_white_alpha(12)
                } else {
                    Color32::from_black_alpha(10)
                };
                painter.rect_filled(rect, round, picked);
            }
        } else {
            let fill = if palette.dark {
                Color32::from_white_alpha(if row.picked && lit { 38 } else { 26 })
            } else {
                Color32::from_black_alpha(if row.picked && lit { 24 } else { 14 })
            };
            painter.rect_filled(rect, corners, fill);
        }
    }
    let text_font = theme::semibold(14.0);
    let text_color = palette.text;
    // A theme's colours for the cells (`[id^="titleCell"] { color }`), kept
    // off the rows that are unavailable (dim) or playing (accent title).
    let themed_text = (!unavailable)
        .then(|| list.and_then(|l| super::plugin_dom::row_text(l, row.index, palette.window)))
        .flatten()
        .unwrap_or_default();
    let title_color = themed_text.title.unwrap_or(text_color);
    let artist_color = themed_text.artist.unwrap_or(text_color);
    let album_color = themed_text.album.unwrap_or(text_color);
    let time_color = themed_text.time.unwrap_or(text_color);
    let added_by_color = themed_text.added_by.unwrap_or(text_color);
    let added_color = themed_text.added.unwrap_or(text_color);
    let mut x = rect.left();
    // Number, or the play control; without the # column (a mix) the
    // control sits on the cover.
    let number = if cols.number > 0.0 || cols.cover == 0.0 {
        Rect::from_min_size(pos2(x, rect.top()), vec2(cols.number, rect.height()))
    } else {
        Rect::from_min_size(pos2(x, rect.center().y - 21.0), Vec2::splat(42.0))
    };
    let pending = app.play_pending(row.item.uri());
    // The row's own anchors a plugin hid (`mt-index-col`, its number and
    // Play button, the "…", add and heart buttons) are not painted.
    let drawn = |cell: &str| {
        list.is_none_or(|l| {
            super::plugin_dom::with_row_cell_key(l, row.index, cell, |k| {
                super::plugin_dom::shown(k) == super::plugin_dom::Shown::Drawn
            })
        })
    };
    let mut painted_num_width: Option<f32> = None;
    if cols.number == 0.0 || !drawn("index-col") || !drawn("index") {
        // Painted over the cover below, or hidden.
    } else if pending {
        let mut child = ui.new_child(
            UiBuilder::new()
                .max_rect(number)
                .layout(Layout::centered_and_justified(egui::Direction::LeftToRight)),
        );
        theme::spinner(&mut child, 16.0, palette.accent);
    } else if hovered && !unavailable && drawn("play") {
        let icon = if playing {
            Icon::PauseFilled
        } else {
            Icon::PlayFilled
        };
        // As the theme scales the button (the cotton candy family's
        // `._playButton_4942431 { transform: scale(.8) }`).
        match list {
            Some(l) => {
                super::plugin_dom::with_row_cell_key(l, row.index, "play", |key| {
                    super::plugin_dom::scaled(ui, key, number, |ui| {
                        super::plugin_dom::paint_themed_icon(
                            ui,
                            key,
                            icon,
                            number,
                            16.0,
                            palette.text,
                        );
                    });
                });
            }
            None => theme::paint_icon(ui, icon, number, 16.0, palette.text),
        }
    } else if playing {
        match list {
            Some(l) => {
                super::plugin_dom::with_row_cell_key(l, row.index, "play", |key| {
                    super::plugin_dom::paint_themed_icon(
                        ui,
                        key,
                        Icon::AudioLines,
                        number,
                        16.0,
                        playing_ink,
                    );
                });
            }
            None => theme::paint_icon(ui, Icon::AudioLines, number, 16.0, playing_ink),
        }
    } else if drawn("index-number") {
        let base_num = if is_current { playing_ink } else { palette.dim };
        let num_color = list
            .map(|l| {
                let after_col =
                    super::plugin_dom::with_row_cell_key(l, row.index, "index-col", |k| {
                        let look = super::plugin_dom::anchor_look(k);
                        super::plugin_dom::look_text(k, look.as_deref(), base_num)
                    });
                super::plugin_dom::with_row_cell_key(l, row.index, "index-number", |k| {
                    let look = super::plugin_dom::anchor_look(k);
                    super::plugin_dom::look_text(k, look.as_deref(), after_col)
                })
            })
            .unwrap_or(base_num);
        let text_rect = painter.text(
            number.center(),
            egui::Align2::CENTER_CENTER,
            row.number.unwrap_or(row.index + 1).to_string(),
            theme::medium(14.0),
            num_color,
        );
        painted_num_width = Some(text_rect.width());
    }
    // The number's words, TIDAL's `span[data-test=mt-index-col]`, on its
    // 20-point line. Reuse the width already laid out when the number was painted.
    if let Some(l) = list
        && cols.number > 0.0
    {
        let width = painted_num_width.unwrap_or_else(|| {
            painter
                .layout_no_wrap(
                    row.number.unwrap_or(row.index + 1).to_string(),
                    theme::medium(14.0),
                    Color32::PLACEHOLDER,
                )
                .size()
                .x
        });
        let words =
            super::plugin_dom::rect(Rect::from_center_size(number.center(), vec2(width, 20.0)));
        super::plugin_dom::row_note(l, row.index, |r| r.number_words = words);
    }
    x += cols.number;
    if cols.cover > 0.0 {
        let cover = Rect::from_min_size(pos2(x, rect.center().y - 21.0), Vec2::splat(42.0));
        // The cover is the row's `img` for plugins: one they hid is not
        // painted, and a picture they put in it is the one shown.
        let (hidden, plugin_image) = if let Some(l) = list {
            let themed = super::plugin_dom::row_image(l, row.index, cover);
            (
                themed.is_some_and(|s| s.opacity <= 0.0),
                super::plugin_dom::picture(|| {
                    crate::luna::dom_anchors::keys::row_cell(l, row.index, "image-img")
                }),
            )
        } else {
            (false, None)
        };
        if !hidden {
            paint_cover(
                ui,
                &palette,
                plugin_image
                    .as_deref()
                    .or_else(|| row.item.image(app.art_px(42.0))),
                cover,
                2.0,
                Icon::Music,
                Some(app.backend.art()),
            );
        }
        if cols.number == 0.0 {
            let busy = pending || (hovered && !unavailable) || playing;
            if busy {
                painter.rect_filled(cover, CornerRadius::same(2), Color32::from_black_alpha(140));
            }
            if pending {
                let mut child = ui.new_child(
                    UiBuilder::new()
                        .max_rect(cover)
                        .layout(Layout::centered_and_justified(egui::Direction::LeftToRight)),
                );
                theme::spinner(&mut child, 16.0, palette.accent);
            } else if hovered && !unavailable {
                let icon = if playing {
                    Icon::PauseFilled
                } else {
                    Icon::PlayFilled
                };
                if let Some(l) = list {
                    super::plugin_dom::with_row_cell_key(l, row.index, "play", |key| {
                        super::plugin_dom::paint_themed_icon(
                            ui,
                            key,
                            icon,
                            cover,
                            16.0,
                            Color32::WHITE,
                        );
                    });
                } else {
                    theme::paint_icon(ui, icon, cover, 16.0, Color32::WHITE);
                }
            } else if playing {
                let eq_color = palette.on_cover(playing_ink);
                if let Some(l) = list {
                    super::plugin_dom::with_row_cell_key(l, row.index, "play", |key| {
                        super::plugin_dom::paint_themed_icon(
                            ui,
                            key,
                            Icon::AudioLines,
                            cover,
                            16.0,
                            eq_color,
                        );
                    });
                } else {
                    theme::paint_icon(ui, Icon::AudioLines, cover, 16.0, eq_color);
                }
            }
        }
        x += cols.cover;
    }
    let cell = |x: f32, width: f32| {
        Rect::from_min_max(
            pos2(x, rect.top()),
            pos2((x + width - 16.0).max(x), rect.bottom()),
        )
    };
    // Title, the explicit badge after it.
    {
        let title_rect = cell(x, cols.title);
        if let Some(l) = list {
            super::plugin_dom::row_title_rect(l, row.index, title_rect);
        }
        let mut child = ui.new_child(
            UiBuilder::new()
                .max_rect(title_rect)
                .layout(Layout::left_to_right(Align::Center)),
        );
        child.set_clip_rect(title_rect.intersect(ui.clip_rect()));
        child.spacing_mut().item_spacing = vec2(4.0, 0.0);
        // The playing title takes its quality colour, or a theme's colour for it.
        let color = if is_current && !unavailable {
            list.and_then(|l| super::plugin_dom::playing_title(l, row.index, palette.window))
                .unwrap_or(playing_ink)
        } else {
            title_color
        };
        // A plugin that hid the title cell or its wrapper hides the title
        // and its badges with it.
        if let Some(l) = list
            && ["title", "title-wrap"].into_iter().any(|c| {
                super::plugin_dom::with_row_cell_key(l, row.index, c, |k| {
                    super::plugin_dom::shown(k) != super::plugin_dom::Shown::Drawn
                })
            })
        {
            child.set_invisible();
        }
        let raw_title = app.row_title(row.item);
        let title: std::borrow::Cow<'_, str> = match list {
            Some(l) => super::plugin_dom::with_row_cell_key(l, row.index, "title-text", |key| {
                match super::plugin_dom::text(key, raw_title) {
                    std::borrow::Cow::Borrowed(_) => std::borrow::Cow::Borrowed(raw_title),
                    std::borrow::Cow::Owned(s) => std::borrow::Cow::Owned(s),
                }
            }),
            None => std::borrow::Cow::Borrowed(raw_title),
        };
        // A plugin hid the title's text: `display: none` collapses its room
        // (badges shift left), while `visibility: hidden` keeps its room and
        // paints nothing so trailing badges stay in place.
        let mut title_words = None;
        let title_shown = list.map_or(super::plugin_dom::Shown::Drawn, |l| {
            super::plugin_dom::with_row_cell_key(
                l,
                row.index,
                "title-text",
                super::plugin_dom::shown,
            )
        });
        let PlayableItem::Track(track) = row.item;
        let spacing = child.spacing().item_spacing.x;
        // Reserve horizontal room for trailing badges (explicit/AI/upload/offline
        // and injected inline plugin badges) so long titles ellipsize cleanly
        // instead of pushing trailing badges past `title_rect.right()`.
        let mut trailing_w = 0.0_f32;
        if track.explicit {
            trailing_w += 16.0 + spacing;
        }
        if track.ai {
            trailing_w += 22.0 + spacing;
        }
        if track.upload {
            trailing_w += 16.0 + spacing;
        }
        if app.downloads.is_kept(row.item.uri())
            || app.downloads.pending.contains_key(row.item.uri())
        {
            trailing_w += 16.0 + spacing;
        }
        if let Some(l) = list
            && super::plugin_dom::has_injected()
            && let Some(overlay) = super::plugin_dom::overlay()
        {
            use crate::luna::dom::Position;
            for (part, pos) in [
                ("title-text", Position::After),
                ("title-wrap", Position::Append),
                ("title", Position::Append),
            ] {
                let w = super::plugin_dom::with_row_cell_key(l, row.index, part, |k| {
                    super::plugin_slots::inline_width_in(ui.ctx(), &overlay, k, pos)
                });
                if w > 0.5 {
                    trailing_w += w + spacing;
                }
            }
        }
        if title_shown != super::plugin_dom::Shown::Gone {
            let layout_title = |child: &mut egui::Ui| {
                let right = list.map_or(0.0, |l| {
                    let font = text_font.clone();
                    super::plugin_dom::with_row_cell_key(l, row.index, "title-text", |key| {
                        super::plugin_dom::paint_words_box(child, key, &title, font, color)
                    })
                });
                let title_cap = (child.available_width() - trailing_w - right).max(36.0);
                let title_rect_drawn = if trailing_w > 0.0 && title_cap < child.available_width() {
                    if crate::bidi::is_rtl(title.as_ref()) {
                        let galley = crate::bidi::layout(
                            child.painter(),
                            title.as_ref(),
                            text_font.clone(),
                            color,
                            title_cap,
                            1,
                            Some(crate::bidi::ELLIPSIS),
                        );
                        child.add(egui::Label::new(galley).selectable(false)).rect
                    } else {
                        let galley = child.painter().layout_no_wrap(
                            title.as_ref().to_owned(),
                            text_font.clone(),
                            color,
                        );
                        if galley.size().x <= title_cap {
                            child.add(egui::Label::new(galley).selectable(false)).rect
                        } else {
                            child
                                .allocate_ui_with_layout(
                                    vec2(title_cap, title_rect.height()),
                                    Layout::left_to_right(Align::Center),
                                    |ui| theme::text(ui, title.as_ref(), text_font.clone(), color),
                                )
                                .inner
                                .rect
                        }
                    }
                } else {
                    theme::text(child, title.as_ref(), text_font.clone(), color).rect
                };
                if right > 0.0 {
                    child.add_space(right);
                }
                title_rect_drawn
            };
            let title_rect_drawn = if title_shown == super::plugin_dom::Shown::Invisible {
                child
                    .scope_builder(egui::UiBuilder::new().invisible(), layout_title)
                    .inner
            } else {
                layout_title(&mut child)
            };
            title_words = Some(title_rect_drawn);
        }
        let explicit = track.explicit.then(|| match list {
            Some(l) => super::plugin_dom::with_row_cell_key(l, row.index, "explicit", |k| {
                explicit_badge_key(&mut child, &palette, Some(k))
            }),
            None => explicit_badge_key(&mut child, &palette, None),
        });
        if track.ai {
            ai_badge(&mut child, &palette);
        }
        if track.upload {
            upload_badge(&mut child, &palette);
        }
        offline_badge(&mut child, &app.downloads, &palette, row.item.uri());
        // The words' box and the box round them and their badges, TIDAL's
        // `span._titleText_` and `div._flexWrapper_`.
        if let Some(l) = list {
            let wrap = child.min_rect();
            super::plugin_dom::row_note(l, row.index, |r| {
                r.explicit_rect = explicit.and_then(super::plugin_dom::rect);
                r.title_words = title_words.and_then(super::plugin_dom::rect);
                r.title_wrap = wrap
                    .is_positive()
                    .then(|| super::plugin_dom::rect(wrap))
                    .flatten();
            });
            use crate::luna::dom::Position;
            super::plugin_dom::with_row_cell_key(l, row.index, "title-text", |link| {
                super::plugin_slots::inline(&mut child, link, Position::After);
            });
            // The end of TIDAL's `_textAndBadges_` box, which holds the
            // title and its badges (tidal-genres' tags go there), then the
            // end of the title cell.
            super::plugin_dom::with_row_cell_key(l, row.index, "title-wrap", |wrap| {
                super::plugin_slots::inline(&mut child, wrap, Position::Append);
            });
            super::plugin_dom::with_row_cell_key(l, row.index, "title", |title_cell| {
                super::plugin_slots::inline(&mut child, title_cell, Position::Append);
            });
            super::plugin_dom::with_row_cell_key(l, row.index, "actions", |actions| {
                if let Some(drawn) = super::plugin_slots::at(
                    ui,
                    actions,
                    Position::Prepend,
                    rect.right_center() - vec2(96.0, 0.0),
                    egui::Align2::RIGHT_CENTER,
                ) {
                    super::plugin_dom::note_row_actions(drawn.width());
                }
            });
        }
        x += cols.title;
    }
    // Artist.
    if cols.artist > 0.0 {
        let artist_rect = cell(x, cols.artist);
        let mut child = ui.new_child(
            UiBuilder::new()
                .max_rect(artist_rect)
                .layout(Layout::left_to_right(Align::Center)),
        );
        child.set_clip_rect(artist_rect.intersect(ui.clip_rect()));
        let PlayableItem::Track(track) = row.item;
        let artists = match list {
            Some(l) => super::plugin_dom::row_artist_names(&track.artists, l, row.index),
            None => std::borrow::Cow::Borrowed(track.artists.as_slice()),
        };
        let collect_links = super::plugin_dom::on();
        if collect_links {
            child.data_mut(|d| {
                d.insert_temp(egui::Id::new(ARTIST_LINK_RECTS), Vec::<Rect>::new());
            });
        }
        artist_links_clipped(&mut child, app, &artists, text_font.clone(), artist_color);
        let links: Vec<Rect> = if collect_links {
            child
                .data_mut(|d| d.remove_temp(egui::Id::new(ARTIST_LINK_RECTS)))
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        // The cell and its words, TIDAL's `div._artistColumn_ >
        // span._artistText_`.
        if let Some(l) = list {
            let words = child.min_rect();
            super::plugin_dom::row_note(l, row.index, |r| {
                r.artist_rect = super::plugin_dom::rect(artist_rect);
                r.artist_links = links.iter().map(|l| super::plugin_dom::rect(*l)).collect();
                r.artist_words = words
                    .is_positive()
                    .then(|| super::plugin_dom::rect(words))
                    .flatten();
            });
        }
        x += cols.artist;
    }
    // Album.
    if cols.album > 0.0 {
        if let PlayableItem::Track(track) = row.item
            && let Some(album) = &track.album
        {
            let album_rect = cell(x, cols.album);
            let mut child = ui.new_child(
                UiBuilder::new()
                    .max_rect(album_rect)
                    .layout(Layout::left_to_right(Align::Center)),
            );
            child.set_clip_rect(album_rect.intersect(ui.clip_rect()));
            let (name, hidden) = match list {
                Some(l) => {
                    super::plugin_dom::with_row_cell_key(l, row.index, "album-link", |key| {
                        let hidden = super::plugin_dom::hidden(key);
                        let name = if hidden {
                            String::new()
                        } else {
                            super::plugin_dom::text(key, &album.name).into_owned()
                        };
                        (name, hidden)
                    })
                }
                None => (album.name.clone(), false),
            };
            if !hidden {
                let link = theme::link(&mut child, name, text_font.clone(), album_color);
                if link.clicked() && !album.id.is_empty() {
                    app.actions
                        .push(Action::Open(Page::Album(album.id.clone())));
                }
                // The cell and its link's words, TIDAL's `div._albumColumn_
                // > a._albumText_`.
                if let Some(l) = list {
                    super::plugin_dom::row_note(l, row.index, |r| {
                        r.album_rect = super::plugin_dom::rect(album_rect);
                        r.album_words = super::plugin_dom::rect(link.rect);
                    });
                }
            }
        }
        x += cols.album;
    }
    // The words of the Added by and Date added cells, for their anchors.
    let shown_added_by = (cols.added_by > 0.0).then_some(row.added_by).flatten();
    // TIDAL stamps the epoch on dates it never recorded; an empty cell is
    // truer than January 1970. TIDAL writes the date out: "Feb 22, 2025".
    let shown_added = (cols.added > 0.0)
        .then_some(row.added_at)
        .flatten()
        .filter(|added| !added.starts_with("1970-01-01"))
        .map(|added| util::format_date(app.locale, added));
    if let Some(l) = list {
        super::plugin_dom::row_added(l, row.index, shown_added_by, shown_added.as_deref());
    }
    if cols.added_by > 0.0 {
        if let Some(adder) = shown_added_by {
            let added_by = cell(x, cols.added_by);
            crate::bidi::paint_line(
                &painter.with_clip_rect(added_by.intersect(ui.clip_rect())),
                added_by.left(),
                added_by.right(),
                added_by.center().y,
                adder,
                text_font.clone(),
                added_by_color,
            );
        }
        x += cols.added_by;
    }
    if cols.added > 0.0 {
        if let Some(label) = &shown_added {
            let added_rect = cell(x, cols.added);
            // The cell and its words, TIDAL's `div[track-row-date-added] >
            // time`, on a 20-point line.
            if let Some(l) = list {
                let width = painter
                    .layout_no_wrap(label.clone(), text_font.clone(), Color32::PLACEHOLDER)
                    .size()
                    .x
                    .min(added_rect.width());
                let words = Rect::from_min_size(
                    pos2(added_rect.left(), added_rect.center().y - 10.0),
                    vec2(width, 20.0),
                );
                let (cell_box, words) = (
                    super::plugin_dom::rect(added_rect),
                    super::plugin_dom::rect(words),
                );
                super::plugin_dom::row_note(l, row.index, |r| {
                    r.added_rect = cell_box;
                    r.added_words = words;
                });
            }
            crate::bidi::paint_line(
                &painter.with_clip_rect(added_rect.intersect(ui.clip_rect())),
                added_rect.left(),
                added_rect.right(),
                added_rect.center().y,
                label,
                text_font.clone(),
                added_color,
            );
        }
        x += cols.added;
    }
    if cols.extra > 0.0 {
        if let Some(l) = list {
            super::plugin_dom::with_row_cell_key(l, row.index, "duration", |dur_key| {
                super::plugin_dom::extra_cells(
                    ui,
                    dur_key,
                    pos2(x, rect.center().y),
                    &super::plugin_dom::extra_column_widths(cols.time),
                    super::plugin_slots::Look {
                        color: time_color,
                        size: 14.0,
                        weight: 600,
                        upper: false,
                    },
                );
            });
        }
        x += cols.extra;
    }
    if cols.time > 0.0 {
        let hidden = list.is_some_and(|l| {
            super::plugin_dom::with_row_cell_key(
                l,
                row.index,
                "duration",
                super::plugin_dom::hidden,
            )
        });
        let words = if hidden {
            None
        } else {
            Some(painter.text(
                pos2(x, rect.center().y),
                egui::Align2::LEFT_CENTER,
                util::format_duration_ms(row.item.duration_ms()),
                text_font,
                time_color,
            ))
        };
        // The cell and the words' 20-point line (TIDAL's `div[data-test=
        // duration] > time`).
        if let Some(l) = list {
            let cell_box = super::plugin_dom::rect(Rect::from_min_size(
                pos2(x, rect.top()),
                vec2(cols.time, rect.height()),
            ));
            let words = words.and_then(|w| {
                super::plugin_dom::rect(Rect::from_min_size(
                    pos2(w.left(), w.center().y - 10.0),
                    vec2(w.width(), 20.0),
                ))
            });
            super::plugin_dom::row_note(l, row.index, |r| {
                r.duration_rect = cell_box;
                r.duration_words = words;
            });
        }
        x += cols.time;
    }
    if cols.bpm > 0.0 {
        let PlayableItem::Track(track) = row.item;
        let analysis = track.audio_analysis.as_ref();
        // TIDAL shows "-" for a song without a BPM or a key.
        let bpm = analysis.and_then(|analysis| analysis.bpm);
        let luna_on = super::plugin_dom::on();
        let list_key = list.map(crate::luna::dom_anchors::keys::list);
        let bpm_key = list.map(|l| crate::luna::dom_anchors::keys::row_cell(l, row.index, "bpm"));
        let key_key = list.map(|l| crate::luna::dom_anchors::keys::row_cell(l, row.index, "key"));
        let key_wrap_key = luna_on
            .then_some(list)
            .flatten()
            .map(|l| crate::luna::dom_anchors::keys::row_cell(l, row.index, "key-wrap"));
        let key_pill_key = luna_on
            .then_some(list)
            .flatten()
            .map(|l| crate::luna::dom_anchors::keys::row_cell(l, row.index, "key-pill"));
        let key_label_key = luna_on
            .then_some(list)
            .flatten()
            .map(|l| crate::luna::dom_anchors::keys::row_cell(l, row.index, "key-pill-label"));
        let bpm_hidden = bpm_key.as_deref().is_some_and(super::plugin_dom::hidden)
            || list_key
                .as_deref()
                .is_some_and(|lk| super::plugin_dom::hidden(&format!("{lk}:bpm-col")));
        let key_hidden = key_key.as_deref().is_some_and(super::plugin_dom::hidden)
            || list_key
                .as_deref()
                .is_some_and(|lk| super::plugin_dom::hidden(&format!("{lk}:key-col")));
        let bpm_str = bpm_label(bpm);
        if !bpm_hidden {
            let mut bpm_ink = bpm_key
                .as_deref()
                .map(|k| {
                    let look = super::plugin_dom::anchor_look(k);
                    super::plugin_dom::look_text(k, look.as_deref(), text_color)
                })
                .unwrap_or(text_color);
            if let Some((flt, op)) = bpm_key.as_deref().and_then(super::plugin_dom::host_filter) {
                bpm_ink = apply_css_color_filter(bpm_ink, flt.as_ref(), op);
            }
            painter.text(
                pos2(x, rect.center().y),
                egui::Align2::LEFT_CENTER,
                &bpm_str,
                theme::semibold(14.0),
                bpm_ink,
            );
        }
        let keyed = analysis.filter(|analysis| analysis.camelot() != "-");
        let mut key_anchor_text: Option<String> = None;
        let mut key_pill_rect_out: Option<crate::luna::dom::Rect> = None;
        let mut key_pill_status_out: Option<&'static str> = None;
        if !key_hidden {
            let plain_key_ink = || {
                let mut ink = key_wrap_key
                    .as_deref()
                    .and_then(|k| {
                        let look = super::plugin_dom::anchor_look(k)?;
                        Some(super::plugin_dom::look_text(k, Some(&look), text_color))
                    })
                    .or_else(|| {
                        key_key.as_deref().map(|k| {
                            let look = super::plugin_dom::anchor_look(k);
                            super::plugin_dom::look_text(k, look.as_deref(), text_color)
                        })
                    })
                    .unwrap_or(text_color);
                for anchor in [key_key.as_deref(), key_wrap_key.as_deref()]
                    .into_iter()
                    .flatten()
                {
                    if let Some((flt, op)) = super::plugin_dom::host_filter(anchor) {
                        ink = apply_css_color_filter(ink, flt.as_ref(), op);
                    }
                }
                ink
            };
            match keyed {
                Some(analysis) if app.settings.alphanumeric_keys => {
                    let code = analysis.camelot();
                    let pill_hidden = key_pill_key
                        .as_deref()
                        .is_some_and(super::plugin_dom::hidden);
                    let badge_w = if code.len() >= 3 { 34.0 } else { 30.0 };
                    let badge = Rect::from_min_size(
                        pos2(x + cols.bpm, rect.center().y - 10.0),
                        vec2(badge_w, 20.0),
                    );
                    if !pill_hidden {
                        let style = resolve_key_pill_style(
                            code,
                            palette.dark,
                            key_key.as_deref(),
                            key_pill_key.as_deref(),
                            key_label_key.as_deref(),
                        );
                        if style.fill.a() > 0 {
                            painter.rect_filled(badge, style.radius, style.fill);
                        }
                        if let Some((bw, bc)) = style.border {
                            painter.rect_stroke(
                                badge,
                                style.radius,
                                Stroke::new(bw, bc),
                                egui::StrokeKind::Inside,
                            );
                        }
                        painter.text(
                            badge.center(),
                            egui::Align2::CENTER_CENTER,
                            code,
                            theme::semibold(12.0),
                            style.ink,
                        );
                    }
                    if luna_on {
                        key_anchor_text = Some(code.to_owned());
                        key_pill_rect_out = super::plugin_dom::rect(badge);
                        key_pill_status_out = Some(camelot_status(code));
                    }
                }
                Some(analysis) => {
                    // Match real TIDAL Desktop: standard musical keys render as
                    // plain monochrome text with no colored Camelot pill.
                    let label = musical_key_label(
                        analysis.key.as_deref().unwrap_or(""),
                        analysis.key_scale.as_deref().unwrap_or(""),
                    );
                    let ink = plain_key_ink();
                    let (pos, align) = if label == "-" {
                        (
                            pos2(x + cols.bpm + 15.0, rect.center().y),
                            egui::Align2::CENTER_CENTER,
                        )
                    } else {
                        (
                            pos2(x + cols.bpm, rect.center().y),
                            egui::Align2::LEFT_CENTER,
                        )
                    };
                    painter.text(pos, align, &label, theme::semibold(14.0), ink);
                    if luna_on {
                        key_anchor_text = Some(label);
                    }
                }
                None => {
                    let ink = plain_key_ink();
                    painter.text(
                        pos2(x + cols.bpm + 15.0, rect.center().y),
                        egui::Align2::CENTER_CENTER,
                        "-",
                        theme::semibold(14.0),
                        ink,
                    );
                    if luna_on {
                        key_anchor_text = Some("-".to_owned());
                    }
                }
            }
        }
        if let Some(l) = list {
            let bpm_box = super::plugin_dom::rect(Rect::from_min_size(
                pos2(x, rect.top()),
                vec2(cols.bpm, rect.height()),
            ));
            let key_box = super::plugin_dom::rect(Rect::from_min_size(
                pos2(x + cols.bpm, rect.top()),
                vec2(cols.key, rect.height()),
            ));
            let bpm_text_out = luna_on.then_some(bpm_str);
            super::plugin_dom::row_note(l, row.index, |r| {
                r.bpm_rect = bpm_box;
                r.bpm_text = bpm_text_out;
                r.key_rect = key_box;
                r.key_text = key_anchor_text;
                r.key_pill_rect = key_pill_rect_out;
                r.key_pill_status = key_pill_status_out;
            });
        }
        x += cols.bpm + cols.key;
    }
    // The row buttons: "…" while the row is hovered or its menu is open,
    // "+" (add to playlist) and the heart always, each 24 points, 8 apart,
    // in white at 60 %.
    let menu_id = ui.id().with(("row-menu", row.index));
    // What plugins put before the buttons (quick-queue's) has the room the
    // buttons column grew by on its left; the buttons keep the right edge.
    let x = x + super::plugin_dom::row_actions_width();
    // A plugin's `.click()` on the row's `[data-type=contextmenu-open]`.
    if let Some(l) = list
        && super::plugin_dom::with_row_cell_key(l, row.index, "menu", super::plugin_dom::take_click)
    {
        egui::Popup::open_id(ui.ctx(), menu_id);
    }
    if app.demo_open_menu && row.index == 0 {
        app.demo_open_menu = false;
        egui::Popup::open_id(ui.ctx(), menu_id);
    }
    let button = |index: f32| {
        // A narrow table's "…" centres 19 in from the row's end (TIDAL).
        let left = if cols.buttons {
            x + 1.0 + index * 32.0
        } else {
            rect.right() - 31.0
        };
        Rect::from_min_size(pos2(left, rect.center().y - 12.0), Vec2::splat(24.0))
    };
    // The index column and the buttons, for the row's anchors.
    if let Some(l) = list {
        super::plugin_dom::row_controls(
            l,
            row.index,
            (cols.number > 0.0).then_some(number),
            [
                Some(button(0.0)),
                cols.buttons.then(|| button(1.0)),
                cols.buttons.then(|| button(2.0)),
            ],
        );
    }
    let quiet = palette.text.gamma_multiply(0.6);
    let glyph = |name: &'static str, color: Color32, hover: Color32| match list {
        Some(l) => match super::plugin_dom::row_glyph_cached(l, row.index, name) {
            (Some(c), _) => (c, c),
            (None, Some(c)) => (c, hover),
            (None, None) => (color, hover),
        },
        None => (color, hover),
    };
    if drawn("menu") {
        let mut child = ui.new_child(
            UiBuilder::new()
                .max_rect(button(0.0))
                .layout(Layout::centered_and_justified(egui::Direction::LeftToRight)),
        );
        if !hovered
            && !egui::Popup::is_id_open(ui.ctx(), menu_id)
            && !child.memory(|memory| memory.has_focus(child.next_auto_id()))
        {
            child.set_opacity(0.0);
        }
        let (color, hover) = glyph("menu", quiet, palette.text);
        let more = row_icon_button_keyed(
            &mut child,
            Icon::Ellipsis,
            color,
            hover,
            &gettext(app.locale, "More"),
            list,
            row.index,
            "menu",
        );
        show_menu_popup(&more, Some(menu_id), palette, |ui| {
            super::menus::item_menu_at(
                ui,
                app,
                row.item,
                Some(row.context),
                Some(row.index),
                playlist_index,
            );
        });
    }
    if !cols.buttons {
        return number;
    }
    if drawn("add") {
        let add_id = ui.id().with(("row-add", row.index));
        let mut child = ui.new_child(
            UiBuilder::new()
                .max_rect(button(1.0))
                .layout(Layout::centered_and_justified(egui::Direction::LeftToRight)),
        );
        let (color, hover) = glyph("add", quiet, palette.text);
        let add = row_icon_button_keyed(
            &mut child,
            ROW_ADD,
            color,
            hover,
            &gettext(app.locale, "Add to playlist"),
            list,
            row.index,
            "add",
        );
        show_menu_popup(&add, Some(add_id), palette, |ui| {
            super::menus::add_to_playlist_menu(ui, app, std::slice::from_ref(row.item));
        });
    }
    if !drawn("favorite") {
        return number;
    }
    let saved = app.is_saved(row.item.uri()) == Some(true);
    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(button(2.0))
            .layout(Layout::centered_and_justified(egui::Direction::LeftToRight)),
    );
    let (icon, color, tooltip) = if saved {
        (
            Icon::HeartFilled,
            palette.text,
            gettext(app.locale, "Remove from My Collection"),
        )
    } else {
        (
            Icon::Heart,
            quiet,
            gettext(app.locale, "Add to My Collection"),
        )
    };
    let (color, hover) = glyph("favorite", color, palette.text);
    if row_icon_button_keyed(
        &mut child, icon, color, hover, &tooltip, list, row.index, "favorite",
    )
    .clicked()
    {
        app.actions
            .push(Action::ToggleSaved(row.item.uri().to_string()));
    }
    number
}

/// The colours (idle, hovered) of row button `name`'s glyph in `list`'s
/// row `index`, `color` and `hover` being Tidalfast's own. A theme's colour
/// for the glyph (its `svg`, which TIDAL's own rules leave uncoloured:
/// Meteor Night's `* { color }` reaches it) stays on it, hovered or not; a
/// theme's colour for the button that beats TIDAL's class rule (Sugarcoat's
/// nested `button { color }` in the table) is the glyph's until hovered.
#[cfg(test)]
pub(crate) fn row_glyph_colors(
    list: &str,
    index: usize,
    name: &str,
    color: Color32,
    hover: Color32,
) -> (Color32, Color32) {
    if !super::plugin_dom::on() {
        return (color, hover);
    }
    let icon = crate::luna::dom_anchors::keys::row_cell(list, index, &format!("{name}-icon"));
    let button = crate::luna::dom_anchors::keys::row_cell(list, index, name);
    match super::plugin_dom::icon_fill(&icon, &icon) {
        Some(c) => (c, c),
        None => (super::plugin_dom::color(&button).unwrap_or(color), hover),
    }
}

/// A row's "Add to playlist" glyph, TIDAL's `general__add`.
const ROW_ADD: Icon = Icon::RowAdd;

/// The size a row button draws `icon` at: 16, and TIDAL's `+`
/// (`general__add`, a 12 by 1.5 cross in its 24-point box) fills the button.
fn row_glyph(icon: Icon) -> f32 {
    if icon == Icon::RowAdd { 24.0 } else { 16.0 }
}

/// A 24-point row button with a 16-point glyph.
pub(crate) fn row_icon_button(
    ui: &mut Ui,
    icon: Icon,
    color: Color32,
    hover: Color32,
    tooltip: &str,
) -> egui::Response {
    row_icon_button_keyed(ui, icon, color, hover, tooltip, None, 0, "")
}

#[expect(clippy::too_many_arguments)]
fn row_icon_button_keyed(
    ui: &mut Ui,
    icon: Icon,
    color: Color32,
    hover: Color32,
    tooltip: &str,
    list: Option<&str>,
    index: usize,
    name: &str,
) -> egui::Response {
    thread_local! {
        static ACTIVE_ROW_TINTS: std::cell::RefCell<std::collections::HashSet<egui::Id>> =
            std::cell::RefCell::new(std::collections::HashSet::new());
    }
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), tooltip)
    });
    if let Some(l) = list
        && !name.is_empty()
    {
        super::plugin_dom::with_row_cell_key(l, index, name, |key| {
            super::plugin_dom::note_focus_widget(response.id, key, false);
        });
    }
    // TIDAL's row buttons: `color .15s`. Skip `animate_bool_with_time` for
    // non-hovered rows at rest so scrolling thousands of rows never bloats
    // egui's `AnimationManager`.
    let hovered = response.hovered();
    let tint_id = response.id.with("tint");
    let animate = hovered || ACTIVE_ROW_TINTS.with(|s| s.borrow().contains(&tint_id));
    let color = if animate {
        let t = crate::motion::progress(ui.ctx(), tint_id, hovered, crate::motion::tidal::ICON);
        ACTIVE_ROW_TINTS.with(|s| {
            let mut s = s.borrow_mut();
            if hovered || t > 0.0 {
                if s.len() > 256 {
                    s.clear();
                }
                s.insert(tint_id);
            } else {
                s.remove(&tint_id);
            }
        });
        crate::motion::blend(color, hover, t)
    } else {
        color
    };
    let size = row_glyph(icon);
    if let Some(l) = list
        && !name.is_empty()
    {
        let icon_cell = match name {
            "menu" => "menu-icon",
            "add" => "add-icon",
            "favorite" => "favorite-icon",
            _ => name,
        };
        super::plugin_dom::with_row_cell_key(l, index, icon_cell, |key| {
            super::plugin_dom::paint_themed_icon(ui, key, icon, rect, size, color);
        });
    } else {
        theme::paint_icon(ui, icon, rect, size, color);
    }
    theme::focus_ring(ui, &response);
    response.on_hover_text(tooltip)
}

/// Lays out text limited to `max_rows` lines, ending with an ellipsis.
pub fn ellipsized(
    ui: &Ui,
    text: &str,
    font: egui::FontId,
    color: Color32,
    width: f32,
    max_rows: usize,
) -> std::sync::Arc<egui::Galley> {
    crate::bidi::layout(
        ui.painter(),
        text,
        font,
        color,
        width,
        max_rows,
        Some(crate::bidi::ELLIPSIS),
    )
}

pub struct CardResponse {
    /// Give attached menus an item-based ID: hovering a Play button can shift
    /// later cards' automatic response IDs.
    pub response: egui::Response,
    pub clicked: bool,
    pub play: bool,
    pub heart: bool,
    pub more: Option<egui::Response>,
}

/// The cover a [`card`] shows: its shape and what its play control does.
#[derive(Clone, Copy, Default)]
pub struct CardCover {
    /// A circular cover, as an artist's portrait.
    pub circular: bool,
    /// Hover offers a play control; cards that only navigate leave it off.
    pub playable: bool,
    /// The card's context is the one playing, so the control pauses.
    pub playing: bool,
    /// Badges after the title (an upload's arrow, a price tag).
    pub mark: crate::api::models::CardMark,
    /// `Some(saved)` shows a bottom-right Heart button on square cards
    /// (`Some(true)` = saved, `Some(false)` or `None` = unsaved/unknown).
    pub heart: Option<Option<bool>>,
    /// Popup ID for a bottom-right `...` context-menu trigger on square cards.
    pub more_menu: Option<egui::Id>,
}

impl CardCover {
    /// A square cover that plays on hover.
    pub fn square(playing: bool) -> Self {
        Self {
            playable: true,
            playing,
            ..Self::default()
        }
    }

    /// A circular artist portrait that plays on hover.
    pub fn portrait(playing: bool) -> Self {
        Self {
            circular: true,
            ..Self::square(playing)
        }
    }
}

/// The badges a [`crate::api::models::CardMark`] asks for, in TIDAL's
/// order: the upload arrow (boxed when the editors picked it), the tag.
pub fn mark_icons(mark: crate::api::models::CardMark) -> Vec<(Icon, bool)> {
    let mut icons = Vec::new();
    if mark.upload || mark.spotlighted {
        icons.push((Icon::ArrowUp, mark.spotlighted));
    }
    if mark.purchase {
        icons.push((Icon::Tag, false));
    }
    icons
}

/// The room [`paint_marks`] takes after a title for `count` badges.
pub fn marks_width(count: usize) -> f32 {
    if count == 0 {
        0.0
    } else {
        11.0 + 18.0 * count as f32
    }
}

/// The room a card's badges take after its title: the E (8 after the
/// title, 16 wide) and then [`marks_width`] for the [`mark_icons`].
pub fn card_marks_width(mark: crate::api::models::CardMark) -> f32 {
    let explicit = if mark.explicit { 24.0 } else { 0.0 };
    explicit + marks_width(mark_icons(mark).len())
}

/// Paints a card's badges after the title in `after`: TIDAL's E first, 8
/// after the title (as on its compact song cards), then [`paint_marks`].
/// Returns the E's box, when there is one.
pub fn paint_card_marks(
    ui: &Ui,
    palette: &Palette,
    mark: crate::api::models::CardMark,
    after: Rect,
) -> Option<Rect> {
    paint_card_marks_key(ui, palette, mark, after, None)
}

pub(crate) fn paint_card_marks_key(
    ui: &Ui,
    palette: &Palette,
    mark: crate::api::models::CardMark,
    after: Rect,
    explicit_key: Option<&str>,
) -> Option<Rect> {
    let mut after = after;
    let mut explicit = None;
    if mark.explicit {
        let badge = Rect::from_min_size(
            pos2(after.right() + 8.0, after.center().y - 8.0),
            Vec2::splat(16.0),
        );
        paint_explicit_key(ui, palette, badge, explicit_key);
        after = badge;
        explicit = Some(badge);
    }
    paint_marks(ui, palette, &mark_icons(mark), after);
    explicit
}

/// Paints [`mark_icons`] as TIDAL's 16-point badges: the first 11 points
/// after `after`, 2 points between them. An upload or purchase badge is a
/// radius-4 chip (white at 10 %) with a grey glyph; the editors' pick is
/// the boxed arrow in spotlight gold.
pub fn paint_marks(ui: &Ui, palette: &Palette, icons: &[(Icon, bool)], after: Rect) {
    let mut x = after.right() + 11.0;
    for (icon, boxed) in icons {
        let rect = Rect::from_center_size(pos2(x + 8.0, after.center().y), Vec2::splat(16.0));
        if *boxed {
            let gold = Color32::from_rgb(0xff, 0xc4, 0x4d);
            ui.painter().rect_stroke(
                rect,
                CornerRadius::same(4),
                Stroke::new(1.2, gold),
                egui::StrokeKind::Inside,
            );
            icon.image(gold, 12.0)
                .paint_at(ui, Rect::from_center_size(rect.center(), Vec2::splat(12.0)));
        } else {
            ui.painter().rect_filled(
                rect,
                CornerRadius::same(4),
                palette.text.gamma_multiply(0.1),
            );
            icon.image(palette.secondary, 14.0)
                .paint_at(ui, Rect::from_center_size(rect.center(), Vec2::splat(14.0)));
        }
        x += 18.0;
    }
}

/// Fixed height of a [`card`] row for virtualised grids. Also fixes the card
/// width for the grid that follows, from the width it has.
pub fn card_row_height(ui: &mut Ui) -> f32 {
    let width = card_width_for(ui.available_width());
    set_card_width(ui, width);
    width + CARD_TEXT_HEIGHT
}

/// The columns TIDAL fits in a row of cards: as many as stay at least
/// [`CARD_MIN_WIDTH`] wide with [`CARD_GAP`] between them (8 across 1500
/// points, 5 across 1085).
pub fn card_columns(width: f32) -> usize {
    CardSizing::FEED.columns(width)
}

/// The width of each card when [`card_columns`] of them share `width`.
pub fn card_width_for(width: f32) -> f32 {
    CardSizing::FEED.width(width)
}

/// How a shelf sizes its cards: each at least `min_width`, `gap` apart.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CardSizing {
    pub min_width: f32,
    pub gap: f32,
}

impl CardSizing {
    /// Home and the artist page: 8 cards of 173 across 1500, 16 apart.
    pub const FEED: CardSizing = CardSizing {
        min_width: CARD_MIN_WIDTH,
        gap: CARD_GAP,
    };
    /// TIDAL's genre, mood and decade pages: 8 cards of about 162 across
    /// the 1472 column, 24 apart.
    pub const MODULE: CardSizing = CardSizing {
        min_width: 158.0,
        gap: 24.0,
    };

    pub fn columns(self, width: f32) -> usize {
        (((width + self.gap) / (self.min_width + self.gap)).floor() as usize).max(1)
    }

    pub fn width(self, width: f32) -> f32 {
        let columns = self.columns(width) as f32;
        ((width - self.gap * (columns - 1.0)) / columns).max(self.min_width.min(width))
    }
}

fn card_width_id() -> egui::Id {
    egui::Id::new("tidal-card-width")
}

/// The widest an artist's portrait grows in a shelf: a wider card (one or
/// two to a row in a narrow page) keeps a 200 circle at its left with the
/// name centred under it (TIDAL's Home at 330). Grids keep theirs full width.
pub(crate) const SHELF_PORTRAIT_MAX: f32 = 200.0;

/// Set while a shelf draws its cards (see [`SHELF_PORTRAIT_MAX`]).
fn shelf_portrait_id() -> egui::Id {
    egui::Id::new("tidal-shelf-portrait")
}

/// The width a card's cover takes: a portrait in a shelf stops at
/// [`SHELF_PORTRAIT_MAX`].
fn card_cover_width(ui: &Ui, width: f32, circular: bool) -> f32 {
    let in_shelf = ui
        .ctx()
        .data(|data| data.get_temp::<bool>(shelf_portrait_id()))
        .unwrap_or(false);
    if circular && in_shelf {
        width.min(SHELF_PORTRAIT_MAX)
    } else {
        width
    }
}

pub(crate) fn set_card_width(ui: &Ui, width: f32) {
    ui.ctx()
        .data_mut(|data| data.insert_temp(card_width_id(), width));
}

/// The width the enclosing shelf or grid chose for its cards.
pub fn card_width(ui: &Ui) -> f32 {
    ui.ctx()
        .data(|data| data.get_temp::<f32>(card_width_id()))
        .unwrap_or(CARD_WIDTH)
}

/// TIDAL's 1-point inset ring (white at 15 %) around cover art.
pub fn paint_cover_ring(ui: &Ui, rect: Rect, radius: f32) {
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(radius.min(127.0) as u8),
        Stroke::new(1.0, Color32::from_white_alpha(38)),
        egui::StrokeKind::Inside,
    );
}

/// A TIDAL card: the cover at full card width (radius 2, circular for
/// artists), the title 11 points under it and the subtitle one 22-point
/// line below. Hover darkens the cover's foot and offers a white 36-point
/// play button, bottom-left (centred on a portrait).
pub fn card(
    ui: &mut Ui,
    app: &mut App,
    image: Option<&str>,
    title: &str,
    subtitle: &str,
    cover: CardCover,
) -> CardResponse {
    let CardCover {
        circular,
        playable,
        playing,
        mark,
        heart: heart_state,
        more_menu,
    } = cover;
    let cards = crate::native_theme::RegionKind::Cards;
    let palette = super::on_region::palette(&app.palette, cards);
    let cell = card_width(ui);
    let width = card_cover_width(ui, cell, circular);
    // Square Sans at weight 500 reads as heavy as Inter semibold.
    let title_font = theme::semibold(14.0);
    let subtitle_font = theme::regular(14.0);
    // A theme's height for the cover box (Lunallena's tall artist cards)
    // makes the cover that tall; a portrait is then a rounded box, not a
    // circle.
    let cover_height = super::plugin_dom::card_cover_height();
    let round = circular && cover_height.is_none();
    // A card without a subtitle (an artist) ends after its name line.
    let height = cover_height.unwrap_or(width)
        + if subtitle.is_empty() {
            CARD_TEXT_HEIGHT - 22.0
        } else {
            CARD_TEXT_HEIGHT
        };
    let (cell_rect, response) = ui.allocate_exact_size(vec2(cell, height), Sense::click_and_drag());
    // A capped portrait sits at the cell's left.
    let rect = Rect::from_min_size(cell_rect.min, vec2(width, height));
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::WidgetType::Button,
            ui.is_enabled(),
            if subtitle.is_empty() {
                title.to_string()
            } else {
                format!("{title}, {subtitle}")
            },
        )
    });
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
    let mut play = false;
    let mut heart = false;
    let mut more = None;
    let mut more_clicked = false;
    if ui.is_rect_visible(rect) {
        let menu_open = more_menu.is_some_and(|id| egui::Popup::is_id_open(ui.ctx(), id));
        let play_id_key = response.id.with("overlay-play-id");
        let play_id = ui.data(|d| d.get_temp::<egui::Id>(play_id_key));
        let heart_id = response.id.with("overlay-heart");
        let more_id = response.id.with("overlay-more");
        let child_focused = ui.ctx().memory(|m| {
            play_id.is_some_and(|id| m.has_focus(id))
                || m.has_focus(heart_id)
                || m.has_focus(more_id)
        });
        let hovered = ui.rect_contains_pointer(rect) || menu_open || child_focused;
        let lit = super::theme_boxes::Card::of(ui, response.id, hovered);
        let palette = lit.map_or(palette, |card| card.words(&palette));
        let (rect, width, card_key) = themed_card(ui, rect, width, circular, lit);
        // A plugin hid the card (`display: none`): its cell stays, empty.
        if card_key.as_deref().is_some_and(super::plugin_dom::hidden) {
            return CardResponse {
                clicked: false,
                response,
                play: false,
                heart: false,
                more: None,
            };
        }
        let image_rect = Rect::from_min_size(rect.min, vec2(width, cover_height.unwrap_or(width)));
        let radius = if round {
            width / 2.0
        } else {
            native_cover_radius(2.0)
        };
        // What is painted over the cover follows it where a theme scales it;
        // the words below stay where the layout put them.
        let (drawn, drawn_radius) = paint_card_cover(
            ui,
            &palette,
            card_key.as_deref(),
            image,
            image_rect,
            radius,
            round,
            if circular { Icon::User } else { Icon::Music },
            Some(app.backend.art()),
        );
        // TIDAL fades the gradient and the buttons in and out together
        // (`opacity .3s ease-in-out`).
        let overlay = card_overlay(ui, &response, hovered);
        if overlay > 0.0 {
            let foot = Rect::from_min_max(pos2(drawn.left(), drawn.center().y), drawn.max);
            if let Some(scrim) = card_overlay_fill(card_key.as_deref()) {
                if scrim.a() > 0 {
                    let color = scrim.gamma_multiply(overlay);
                    if round && drawn_radius >= drawn.width() / 2.0 - 0.5 {
                        ui.painter()
                            .circle_filled(drawn.center(), drawn.width() / 2.0, color);
                    } else {
                        ui.painter().rect_filled(
                            drawn,
                            CornerRadius::same(drawn_radius.clamp(0.0, 255.0).round() as u8),
                            color,
                        );
                    }
                }
            } else if round && drawn_radius >= drawn.width() / 2.0 - 0.5 {
                ui.painter().circle_filled(
                    drawn.center(),
                    drawn.width() / 2.0,
                    Color32::from_black_alpha(70).gamma_multiply(overlay),
                );
            } else if round {
                // A theme's square portrait (Tidal TUI) darkens as a square.
                ui.painter().rect_filled(
                    drawn,
                    CornerRadius::same(drawn_radius.clamp(0.0, 255.0).round() as u8),
                    Color32::from_black_alpha(70).gamma_multiply(overlay),
                );
            } else {
                let foot_radius = drawn_radius.clamp(0.0, 255.0).round() as u8;
                paint_vertical_gradient_rounded(
                    ui,
                    foot,
                    CornerRadius {
                        nw: 0,
                        ne: 0,
                        sw: foot_radius,
                        se: foot_radius,
                    },
                    Color32::TRANSPARENT,
                    Color32::from_black_alpha(178).gamma_multiply(overlay),
                );
            }
        }
        paint_cover_ring(ui, drawn, drawn_radius);
        let align = if circular {
            egui::Align2::CENTER_TOP
        } else {
            egui::Align2::LEFT_TOP
        };
        let badge_room = card_marks_width(mark);
        let card_idx = card_key
            .as_deref()
            .and_then(|k| k.strip_prefix("card:")?.parse::<usize>().ok());
        let title_ink = card_idx
            .filter(|_| super::plugin_dom::on())
            .map(|i| {
                let outer = crate::luna::dom_anchors::keys::card_title(i);
                let inner = crate::luna::dom_anchors::keys::card_title_text(i);
                let outer_look = super::plugin_dom::anchor_look(&outer);
                let after_outer =
                    super::plugin_dom::look_text(&outer, outer_look.as_deref(), palette.text);
                let inner_look = super::plugin_dom::anchor_look(&inner);
                super::plugin_dom::look_text(&inner, inner_look.as_deref(), after_outer)
            })
            .unwrap_or(palette.text);
        // The words as a plugin left them in the card's anchors (TIDAL's
        // title link and subtitle), which hold the app's own.
        let words = super::plugin_dom::card_text(card_key.as_deref(), title, subtitle);
        let title_top = image_rect.bottom() + 11.0;
        // A hidden title is laid out all the same: its box stays described.
        let title_galley = ellipsized(
            ui,
            words.title.as_deref().unwrap_or(title),
            title_font,
            title_ink,
            (width - badge_room).max(1.0),
            1,
        );
        let title_pos = if circular {
            pos2(rect.center().x - title_galley.size().x / 2.0, title_top)
        } else {
            match title_galley.job.halign {
                Align::RIGHT => pos2(rect.right(), title_top),
                _ => pos2(rect.left(), title_top),
            }
        };
        let title_rect = Rect::from_min_size(title_pos, title_galley.size());
        if words.title.is_some() {
            ui.painter().galley(title_pos, title_galley, title_ink);
        }
        let explicit_key = card_idx.map(|i| {
            format!(
                "{}:explicit",
                crate::luna::dom_anchors::keys::card_title_text(i)
            )
        });
        let explicit =
            paint_card_marks_key(ui, &palette, mark, title_rect, explicit_key.as_deref());
        super::plugin_dom::card_explicit(card_key.as_deref(), explicit);
        // TIDAL underlines the title link under the pointer, fading the
        // line in (`text-decoration-color .2s ease-in-out`).
        let underline = crate::motion::progress(
            ui.ctx(),
            response.id.with("underline"),
            hovered && !circular && words.title.is_some(),
            crate::motion::Transition::new(0.2, crate::motion::ease::EASE_IN_OUT),
        );
        if underline > 0.0 {
            ui.painter().hline(
                title_rect.x_range(),
                title_rect.bottom() - 1.0,
                Stroke::new(1.0, title_ink.gamma_multiply(underline)),
            );
        }
        let mut subtitle_rect = Rect::NOTHING;
        if !subtitle.is_empty() {
            let shown = words.subtitle.as_deref();
            let subtitle_ink = card_idx
                .filter(|_| super::plugin_dom::on())
                .map(|i| {
                    let sub_key = crate::luna::dom_anchors::keys::card_subtitle(i);
                    let sub_look = super::plugin_dom::anchor_look(&sub_key);
                    super::plugin_dom::look_text(&sub_key, sub_look.as_deref(), palette.secondary)
                })
                .unwrap_or(palette.secondary);
            let subtitle_galley = ellipsized(
                ui,
                shown.unwrap_or(subtitle),
                subtitle_font,
                subtitle_ink,
                width,
                1,
            );
            let top = image_rect.bottom() + 33.0;
            let pos = match (align, subtitle_galley.job.halign) {
                (egui::Align2::CENTER_TOP, _) => {
                    pos2(rect.center().x - subtitle_galley.size().x / 2.0, top)
                }
                (_, Align::RIGHT) => pos2(rect.right(), top),
                _ => pos2(rect.left(), top),
            };
            subtitle_rect = Rect::from_min_size(pos, subtitle_galley.size());
            if shown.is_some_and(|s| !s.is_empty()) {
                ui.painter().galley(pos, subtitle_galley, subtitle_ink);
            }
            if let Some(i) = card_idx.filter(|_| super::plugin_dom::on()) {
                let sub_key = crate::luna::dom_anchors::keys::card_subtitle(i);
                let slot_pos = pos2(subtitle_rect.right() + 4.0, subtitle_rect.center().y);
                super::plugin_slots::at(
                    ui,
                    &sub_key,
                    crate::luna::dom::Position::Append,
                    slot_pos,
                    egui::Align2::LEFT_CENTER,
                );
            }
        }
        // The card's words as the app has them, where they were laid out.
        super::plugin_dom::card_words(
            card_key.as_deref(),
            title,
            title_rect,
            subtitle,
            subtitle_rect,
        );

        let center = if round {
            image_rect.center()
        } else {
            pos2(
                image_rect.left() + 8.0 + 18.0,
                image_rect.bottom() - 8.0 - 18.0,
            )
        };
        let button_rect = Rect::from_center_size(center, Vec2::splat(36.0));
        // The play button's anchor is where it shows; a plugin can hide it.
        let play_shown = playable && super::plugin_dom::card_play(card_key.as_deref(), button_rect);
        if play_shown && overlay > 0.0 {
            play = card_play_circle_button(
                ui,
                &response,
                button_rect,
                36.0,
                card_key.as_deref(),
                playing,
                overlay,
                app.locale,
                play_id_key,
            );
        }
        if !round && overlay > 0.0 {
            let side = if image_rect.width() >= 160.0 {
                36.0
            } else {
                30.0
            };
            let gap = if image_rect.width() >= 160.0 {
                4.0
            } else {
                2.0
            };
            let play_right = if play_shown {
                button_rect.right()
            } else {
                image_rect.left()
            };
            (heart, more, more_clicked) = card_overlay_actions(
                ui,
                app.locale,
                &response,
                image_rect,
                card_key.as_deref(),
                8.0,
                side,
                gap,
                play_right,
                overlay,
                heart_state,
                more_menu,
                heart_id,
                more_id,
            );
        }
    } else {
        // Not on screen: a shelf's card is still in TIDAL's page.
        let image_rect = Rect::from_min_size(rect.min, vec2(width, cover_height.unwrap_or(width)));
        super::plugin_dom::unseen_card(rect, image_rect, circular, title, subtitle);
    }
    crate::autoscroll::row(ui, &response);
    theme::focus_ring(ui, &response);
    CardResponse {
        clicked: response.clicked() && !play && !heart && !more_clicked,
        response,
        play,
        heart,
        more,
    }
}

/// Returns a theme's explicit `card-overlay:<idx>` scrim fill (claiming it
/// from `underlay`), or `None` while Luna is off or no theme overrides it.
fn card_overlay_fill(card_key: Option<&str>) -> Option<Color32> {
    if !super::plugin_dom::on() {
        return None;
    }
    let idx = card_key?.strip_prefix("card:")?.parse::<usize>().ok()?;
    let key = crate::luna::dom_anchors::keys::card_overlay(idx);
    let look = super::plugin_dom::anchor_look(&key)?;
    let fill = look.fill?;
    super::plugin_dom::claim_fill_of(&key);
    Some(fill)
}

/// Cover corner radius when a `NativeTheme` overrides card corners: sharp
/// themes (`0px`) keep square covers, while default/rounded themes scale
/// proportionally; stock TIDAL keeps `fallback` bit-identical.
fn native_cover_radius(fallback: f32) -> f32 {
    let Some(nt) = crate::native_theme::active() else {
        return fallback;
    };
    if nt.corners.card <= 0.5 {
        0.0
    } else {
        (nt.corners.card * 0.4).clamp(fallback, 10.0)
    }
}

/// A theme's box behind a card (Meteor Night's glass, the cotton candy
/// family's gradient cards), painted under it; its padding insets the
/// cover and the words inside the same cell. Returns the card's content
/// rect and width (the cell's own without a theme, and with Luna off).
fn themed_card(
    ui: &Ui,
    rect: Rect,
    width: f32,
    artist: bool,
    lit: Option<super::theme_boxes::Card>,
) -> (Rect, f32, Option<String>) {
    let key = super::plugin_dom::grid_card(rect, artist);
    if let Some(nt) = crate::native_theme::active() {
        if super::theme_boxes::paint_card(ui, rect, &nt, lit) {
            let inset = 8.0;
            let inner = Rect::from_min_max(
                rect.min + vec2(inset, inset),
                pos2((rect.right() - inset).max(rect.left() + 1.0), rect.bottom()),
            );
            return (inner, inner.width().max(1.0), key);
        }
        return (rect, width, key);
    }
    let Some(key) = key else {
        return (rect, width, None);
    };
    let style = super::plugin_dom::grid_card_style(&key);
    let paints =
        style.is_some() || super::plugin_dom::anchor_look(&key).is_some_and(|l| l.paints_box());
    if !paints {
        return (rect, width, Some(key));
    }
    let radius = style.map_or(CornerRadius::same(4), |s| {
        CornerRadius::same(s.radius.clamp(0.0, 255.0).round() as u8)
    });
    super::plugin_dom::paint_card_layers(ui, &key, rect, radius);
    let [top, right, _, left] = style.map_or([0.0; 4], |s| s.padding);
    let inner = Rect::from_min_max(
        rect.min + vec2(left, top),
        pos2(rect.right() - right, rect.bottom()),
    );
    (inner, inner.width(), Some(key))
}

/// Paints a card's cover as a theme's rules for it ask (`img` and
/// `[class*="image"]` corners and shadow, Lunallena's dimmed cover that
/// grows under the pointer): the shadow behind, the picture at the theme's
/// opacity, scaled about its centre. Without a theme's rules the cover is
/// painted exactly as it was. Returns the rect and corner radius drawn, for
/// what is painted over the cover.
#[expect(clippy::too_many_arguments)]
fn paint_card_cover(
    ui: &mut Ui,
    palette: &Palette,
    card_key: Option<&str>,
    image: Option<&str>,
    image_rect: Rect,
    radius: f32,
    circular: bool,
    fallback: Icon,
    art: Option<&crate::images::ArtLoader>,
) -> (Rect, f32) {
    let style = card_key.and_then(|key| super::plugin_dom::grid_card_cover(key, image_rect));
    let id = egui::Id::new(("cover-motion", card_key));
    // A picture a plugin put in the cover's `img` is the one shown.
    let plugin_image = card_key.and_then(super::plugin_dom::card_picture);
    let image = plugin_image.as_deref().or(image);
    paint_themed_cover(
        ui, palette, style, id, image, image_rect, radius, circular, fallback, art,
    )
}

/// The colour filters a themed cover is moving between: its last, the one
/// it is going to, and how many times it changed (a hover that drops the
/// filter).
#[derive(Clone, Default)]
struct FilterRun {
    from: Option<crate::css_filter::ColorFilter>,
    to: Option<crate::css_filter::ColorFilter>,
    changes: u32,
}

/// [`paint_card_cover`]'s painting, for a cover whose theme style is known:
/// the shadow behind, the picture recoloured by the theme's `filter` at the
/// theme's opacity, scaled about its centre and lifted by its `translate`.
/// `None` paints the cover as it was. Returns the rect and corner radius
/// drawn.
#[expect(clippy::too_many_arguments)]
pub(super) fn paint_themed_cover(
    ui: &mut Ui,
    palette: &Palette,
    style: Option<super::plugin_dom::CoverStyle>,
    id: egui::Id,
    image: Option<&str>,
    image_rect: Rect,
    radius: f32,
    circular: bool,
    fallback: Icon,
    art: Option<&crate::images::ArtLoader>,
) -> (Rect, f32) {
    let Some(style) = style else {
        paint_cover(ui, palette, image, image_rect, radius, fallback, art);
        return (image_rect, radius);
    };
    // A style the theme gives a transition (Lunallena's zoom, the cotton
    // candy profile picture straightening) is moved to over its time,
    // eased; the desktop's wish for less motion makes it at once.
    let ctx = ui.ctx().clone();
    let (scale, opacity, offset, themed_radius) = match style.transition {
        Some(t) => (
            crate::motion::value(&ctx, id.with("scale"), style.scale, t),
            crate::motion::value(&ctx, id.with("opacity"), style.opacity, t),
            vec2(
                crate::motion::value(&ctx, id.with("x"), style.offset.x, t),
                crate::motion::value(&ctx, id.with("y"), style.offset.y, t),
            ),
            style
                .radius
                .map(|r| crate::motion::value(&ctx, id.with("radius"), r, t)),
        ),
        None => (style.scale, style.opacity, style.offset, style.radius),
    };
    // The filter cross-fades from the last to the new one over the same time.
    let mut run = ctx
        .data(|d| d.get_temp::<FilterRun>(id.with("filter")))
        .unwrap_or_else(|| FilterRun {
            to: style.filter.clone(),
            ..FilterRun::default()
        });
    if run.to != style.filter {
        run.from = run.to.take();
        run.to = style.filter.clone();
        run.changes += 1;
        ctx.data_mut(|d| d.insert_temp(id.with("filter"), run.clone()));
    }
    let mix = match style.transition {
        Some(t) if run.changes > 0 => {
            let at = crate::motion::value(&ctx, id.with("mix"), run.changes as f32, t);
            (at - (run.changes as f32 - 1.0)).clamp(0.0, 1.0)
        }
        _ => 1.0,
    };
    let drawn =
        Rect::from_center_size(image_rect.center(), image_rect.size() * scale).translate(offset);
    // An artist's portrait stays round unless a theme's rule beats TIDAL's
    // circle on the picture itself (Tidal TUI's square portraits); a
    // theme's corners for covers or the card's box leave it round.
    let radius = if circular {
        style.portrait.map_or(drawn.width() / 2.0, |r| {
            (r * scale).min(drawn.width() / 2.0)
        })
    } else {
        themed_radius.map_or(radius, |r| r * scale)
    };
    let corner = CornerRadius::same(radius.clamp(0.0, 255.0).round() as u8);
    for shadow in &style.shadows {
        ui.painter().add(shadow.as_shape(drawn, corner));
    }
    let mut child = ui.new_child(UiBuilder::new().max_rect(drawn));
    child.multiply_opacity(opacity.clamp(0.0, 1.0));
    let paint = |ui: &Ui, filter: Option<&crate::css_filter::ColorFilter>| {
        paint_cover_with_thumbnail(
            ui,
            palette,
            CoverSources {
                requested: image,
                filter,
                held: true,
                ..Default::default()
            },
            drawn,
            radius,
            fallback,
            art,
        );
    };
    if mix < 1.0 {
        // The old colours stay under the new ones as they come in.
        paint(&child, run.from.as_ref());
        let mut over = ui.new_child(UiBuilder::new().max_rect(drawn));
        over.multiply_opacity((opacity * mix).clamp(0.0, 1.0));
        paint(&over, run.to.as_ref());
    } else {
        paint(&child, run.to.as_ref());
    }
    (drawn, radius)
}

/// A library row's art (the sidebar's playlists): [`paint_cover`], with a
/// theme's rules for TIDAL's `._thumbnail_f82abfa` (rounded corners, the
/// cotton candy family's coloured outline) when it has them. A round
/// picture (an artist) stays round.
pub fn paint_thumbnail(
    ui: &Ui,
    palette: &Palette,
    url: Option<&str>,
    rect: Rect,
    radius: f32,
    fallback: Icon,
    art: Option<&crate::images::ArtLoader>,
) {
    let style = super::plugin_dom::thumbnail(rect);
    if style.as_ref().is_some_and(|s| s.hidden) {
        return;
    }
    // A picture a plugin put in the thumbnail's `img` is the one shown.
    let url = style.as_ref().and_then(|s| s.picture.as_deref()).or(url);
    let round = radius >= rect.width() / 2.0 - 0.5;
    let radius = match style.as_ref().and_then(|s| s.radius) {
        Some(r) if !round => r,
        _ => radius,
    };
    match &style {
        Some(style) => paint_cover_with_thumbnail(
            ui,
            palette,
            CoverSources {
                requested: url,
                filter: style.filter.as_ref(),
                held: true,
                ..Default::default()
            },
            rect,
            radius,
            fallback,
            art,
        ),
        None => paint_cover(ui, palette, url, rect, radius, fallback, art),
    }
    if let Some((width, color)) = style.and_then(|s| s.outline) {
        let corner = CornerRadius::same(radius.clamp(0.0, 255.0).round() as u8);
        ui.painter().rect_stroke(
            rect,
            corner,
            egui::Stroke::new(width, color),
            egui::StrokeKind::Outside,
        );
    }
}

/// How visible a card's hover overlay (gradient and buttons) is: TIDAL fades
/// it with `opacity .3s ease-in-out`.
pub(crate) fn card_overlay(ui: &Ui, response: &egui::Response, hovered: bool) -> f32 {
    let tabbing_into_children = response.lost_focus()
        && ui.input(|input| input.key_pressed(egui::Key::Tab) && !input.modifiers.shift);
    crate::motion::progress(
        ui.ctx(),
        response.id.with("overlay"),
        hovered || response.has_focus() || tabbing_into_children,
        crate::motion::tidal::CARD_OVERLAY,
    )
}

/// The narrowest card of a My Collection grid (TIDAL: six 232-point cards
/// across its 1472-point column, and still six, 229 wide, across TIDAL
/// desktop's 1451 beside its open play queue).
pub const COLLECTION_CARD_MIN: f32 = 212.0;

/// TIDAL's My Collection card with no theme: 232 points wide, its cell
/// as tall as the card's text makes it (`text_height` more), a height to
/// width TIDAL keeps for a cell a theme narrows (`aspect-ratio`).
const COLLECTION_CARD_WIDE: f32 = 232.0;

/// A wrapping My Collection grid: as many cards of at least
/// [`COLLECTION_CARD_MIN`] as fit, 16 apart, each `text_height` taller than
/// it is wide, rows 16 apart. Under a theme, TIDAL's grid box
/// ([`super::plugin_dom::GridBox`]: its width, margins, translation,
/// padding, border and gaps) and its cells' boxes
/// ([`super::plugin_dom::CellBox`]: each card in a box inside its track,
/// as tall as TIDAL's cell, a 232-point card's height to its width).
pub fn virtual_collection_cards(
    ui: &mut Ui,
    count: usize,
    text_height: f32,
    mut card: impl FnMut(&mut Ui, usize),
) {
    if count == 0 {
        return;
    }
    let room = ui.available_width();
    let grid = super::plugin_dom::collection_grid_box(room);
    let cells = super::plugin_dom::collection_cell_box();
    let [pad_top, pad_right, pad_bottom, pad_left] =
        std::array::from_fn::<f32, 4, _>(|i| grid.padding[i] + grid.border[i]);
    let column_gap = grid.column_gap.unwrap_or(CARD_GAP);
    let row_gap = grid.row_gap.unwrap_or(CARD_GAP);
    let row_width = (grid.width - pad_left - pad_right).max(1.0);
    let columns =
        (((row_width + column_gap) / (COLLECTION_CARD_MIN + column_gap)).floor() as usize).max(1);
    let track = ((row_width - column_gap * (columns as f32 - 1.0)) / columns as f32).max(1.0);
    // A cell's box: its width in the track, its height a card's own
    // height to its width (TIDAL's `aspect-ratio` on the cell), the row
    // its margin box.
    let aspect = (COLLECTION_CARD_WIDE + text_height) / COLLECTION_CARD_WIDE;
    let cell = cells.map(|c| {
        let w = c.width(track);
        let tall = w * aspect;
        let row = (tall + c.margins[0] + c.margins[2]).max(1.0);
        (c, w, tall, row)
    });
    let width = cell.map_or(track, |(c, w, ..)| {
        (w - c.padding[1] - c.padding[3]).max(1.0)
    });
    // TIDAL sizes its rows by the card's height to width: a grid a theme
    // narrows (the cotton candy family's padded grid, 227.6-point cards)
    // has rows shorter by that share, not by the cards' width alone. With
    // no theme the cards are 232 wide and the row is the card's text more.
    let plain = grid == super::plugin_dom::GridBox::plain(room);
    let row_height = cell.map_or(
        if plain {
            track + text_height
        } else {
            track * aspect
        },
        |(.., row)| row,
    );
    set_card_width(ui, width);
    let row_count = count.div_ceil(columns);
    // The whole grid, every row (TIDAL's `section` round the cells), for a
    // theme's box under the cards.
    let rows_height = row_count as f32 * (row_height + row_gap) - row_gap;
    let top_left = ui.cursor().min + grid.offset;
    super::plugin_dom::collection_grid(
        ui,
        Rect::from_min_size(
            top_left,
            vec2(grid.width, rows_height.max(0.0) + pad_top + pad_bottom),
        ),
    );
    let previous_spacing = ui.spacing().item_spacing;
    ui.spacing_mut().item_spacing.y = 0.0;
    if grid.offset.y != 0.0 {
        ui.add_space(grid.offset.y);
    }
    if pad_top > 0.0 {
        ui.add_space(pad_top);
    }
    let grid_id = ui.unique_id().with("collection-card");
    let left = grid.offset.x + pad_left;
    virtual_rows(ui, row_count, row_height + row_gap, |ui, row| {
        ui.horizontal(|ui| {
            if left != 0.0 {
                ui.add_space(left);
            }
            ui.spacing_mut().item_spacing = vec2(column_gap, 0.0);
            let start = row * columns;
            let end = (start + columns).min(count);
            for index in start..end {
                ui.scope_builder(UiBuilder::new().id(grid_id.with(index)), |ui| {
                    ui.set_width(track);
                    ui.set_height(row_height);
                    let Some((c, w, tall, row)) = cell else {
                        super::plugin_dom::collection_cell(ui, ui.max_rect());
                        card(ui, index);
                        return;
                    };
                    let at = ui.max_rect().min + vec2(c.margins[3], c.margins[0]) + c.translate;
                    let cell_rect = Rect::from_min_size(at, vec2(w, c.height(row, tall)));
                    super::plugin_dom::collection_cell(ui, cell_rect);
                    let inner = Rect::from_min_max(
                        cell_rect.min + vec2(c.padding[3], c.padding[0]),
                        cell_rect.max - vec2(c.padding[1], c.padding[2]),
                    );
                    ui.scope_builder(UiBuilder::new().max_rect(inner), |ui| {
                        ui.set_width(inner.width().max(1.0));
                        ui.set_height(inner.height().max(1.0));
                        card(ui, index);
                    });
                });
            }
        });
        ui.allocate_space(vec2(row_width, row_gap));
    });
    if pad_bottom > 0.0 {
        ui.add_space(pad_bottom);
    }
    ui.spacing_mut().item_spacing = previous_spacing;
}

/// A My Collection card (TIDAL): the cover at full width, radius 3
/// (circular for artists), the title 14 under it in 14-point semibold
/// white, then the subtitle in 14-point semibold #afafb6 (up to
/// `subtitle_lines`) and, where given, a 10-point capitals meta line
/// ("2019", "20 TRACKS"). Artists centre their name. Hover darkens the
/// cover's foot and offers a white 40-point play button 16 in from the
/// bottom-left (centred on a portrait).
#[expect(clippy::too_many_arguments)]
pub fn collection_card(
    ui: &mut Ui,
    app: &mut App,
    image: Option<&str>,
    title: &str,
    subtitle: &str,
    subtitle_lines: usize,
    meta: &str,
    cover: CardCover,
) -> CardResponse {
    let CardCover {
        circular,
        playable,
        playing,
        mark,
        heart: heart_state,
        more_menu,
    } = cover;
    // Only the E is drawn on these cards; the other badges are left as
    // they were.
    let mark = crate::api::models::CardMark {
        explicit: mark.explicit,
        ..Default::default()
    };
    let palette = super::on_region::palette(&app.palette, crate::native_theme::RegionKind::Cards);
    let width = card_width(ui);
    let (rect, response) =
        ui.allocate_exact_size(vec2(width, ui.available_height()), Sense::click_and_drag());
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::WidgetType::Button,
            ui.is_enabled(),
            if subtitle.is_empty() {
                title.to_string()
            } else {
                format!("{title}, {subtitle}")
            },
        )
    });
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
    let mut play = false;
    let mut heart = false;
    let mut more = None;
    let mut more_clicked = false;
    if ui.is_rect_visible(rect) {
        let menu_open = more_menu.is_some_and(|id| egui::Popup::is_id_open(ui.ctx(), id));
        let play_id_key = response.id.with("overlay-play-id");
        let play_id = ui.data(|d| d.get_temp::<egui::Id>(play_id_key));
        let heart_id = response.id.with("overlay-heart");
        let more_id = response.id.with("overlay-more");
        let child_focused = ui.ctx().memory(|m| {
            play_id.is_some_and(|id| m.has_focus(id))
                || m.has_focus(heart_id)
                || m.has_focus(more_id)
        });
        let hovered = ui.rect_contains_pointer(rect) || menu_open || child_focused;
        let lit = super::theme_boxes::Card::of(ui, response.id, hovered);
        let palette = lit.map_or(palette, |card| card.words(&palette));
        let secondary = palette.second_line();
        let card_key = super::plugin_dom::grid_card(rect, circular);
        // A plugin hid the card (`display: none`): its cell stays, empty.
        if card_key.as_deref().is_some_and(super::plugin_dom::hidden) {
            return CardResponse {
                clicked: false,
                response,
                play: false,
                heart: false,
                more: None,
            };
        }
        let native = crate::native_theme::active();
        let native_card_box = native.as_deref().is_some_and(|nt| {
            let reg = nt.region(crate::native_theme::RegionKind::Cards);
            reg.has_glass()
                || reg.has_fill
                || nt
                    .border_of(crate::native_theme::RegionKind::Cards)
                    .is_some()
        });
        let style = if native.is_some() {
            None
        } else {
            card_key
                .as_deref()
                .and_then(super::plugin_dom::grid_card_style)
        };
        let [pad_top, pad_right, pad_bottom, pad_left] = if native_card_box {
            [8.0; 4]
        } else {
            style.map_or([0.0; 4], |s| s.padding)
        };
        let cell = rect;
        let width = if native_card_box || style.is_some() {
            (cell.width() - pad_left - pad_right).max(1.0)
        } else {
            width
        };
        let shown = super::plugin_dom::card_text(card_key.as_deref(), title, subtitle);
        let subtitle_galley = (!subtitle.is_empty()).then(|| {
            ellipsized(
                ui,
                shown.subtitle.as_deref().unwrap_or(subtitle),
                theme::semibold(14.0),
                secondary,
                width,
                subtitle_lines.max(1),
            )
        });
        let subtitle_rows = subtitle_galley
            .as_ref()
            .map_or(0.0, |g| (g.size().y / 17.0).round().max(1.0));
        // TIDAL's card is as tall as what it holds (the cover, then the
        // title, subtitle and meta lines below it) with its padding round
        // them; the grid's row runs on below it, empty. A theme's fill
        // and pictures for the card cover that box, not the row.
        let content = width
            + 14.0
            + 21.0
            + if subtitle_galley.is_some() {
                20.0 * subtitle_rows + 3.0
            } else {
                0.0
            }
            + if meta.is_empty() { 0.0 } else { 16.0 };
        let card_box =
            Rect::from_min_size(cell.min, vec2(cell.width(), pad_top + content + pad_bottom));
        if let Some(key) = &card_key {
            super::plugin_dom::grid_card_box(key, card_box);
        }
        if let Some(nt) = native.as_deref() {
            super::theme_boxes::paint_card(ui, card_box, nt, lit);
        } else if let Some(key) = &card_key
            && (style.is_some()
                || super::plugin_dom::anchor_look(key).is_some_and(|l| l.paints_box()))
        {
            let radius = style.map_or(CornerRadius::same(4), |s| {
                CornerRadius::same(s.radius.clamp(0.0, 255.0).round() as u8)
            });
            super::plugin_dom::paint_card_layers(ui, key, card_box, radius);
        }
        let rect = Rect::from_min_max(
            card_box.min + vec2(pad_left, pad_top),
            pos2(card_box.right() - pad_right, card_box.bottom() - pad_bottom),
        );
        let image_rect = Rect::from_min_size(rect.min, Vec2::splat(width));
        let radius = if circular {
            width / 2.0
        } else {
            native_cover_radius(3.0)
        };
        let (drawn, _) = paint_card_cover(
            ui,
            &palette,
            card_key.as_deref(),
            image,
            image_rect,
            radius,
            circular,
            if circular { Icon::User } else { Icon::Music },
            Some(app.backend.art()),
        );
        let overlay = card_overlay(ui, &response, hovered);
        if overlay > 0.0 {
            if let Some(scrim) = card_overlay_fill(card_key.as_deref()) {
                if scrim.a() > 0 {
                    let color = scrim.gamma_multiply(overlay);
                    if circular {
                        ui.painter()
                            .circle_filled(drawn.center(), drawn.width() / 2.0, color);
                    } else {
                        ui.painter()
                            .rect_filled(drawn, CornerRadius::same(3), color);
                    }
                }
            } else if circular {
                ui.painter().circle_filled(
                    drawn.center(),
                    drawn.width() / 2.0,
                    Color32::from_black_alpha(70).gamma_multiply(overlay),
                );
            } else {
                paint_vertical_gradient(
                    ui,
                    drawn,
                    Color32::TRANSPARENT,
                    Color32::from_black_alpha(166).gamma_multiply(overlay),
                );
            }
        }
        // Text lines: 20 high, the title's 14 under the cover. The words
        // drawn are the app's, what a plugin wrote over them, or none where
        // a plugin hid them; the app's own are noted where they sit.
        let mut top = image_rect.bottom() + 14.0;
        // Where a line's galley goes: centred under a portrait, else at the
        // start of the card (its end for right-to-left words).
        let place = |galley: &egui::Galley, top: f32| -> Rect {
            let x = if circular {
                rect.center().x - galley.size().x / 2.0
            } else if galley.job.halign == Align::RIGHT {
                rect.right()
            } else {
                rect.left()
            };
            Rect::from_min_size(pos2(x, top), galley.size())
        };
        let title_galley = ellipsized(
            ui,
            shown.title.as_deref().unwrap_or(title),
            theme::semibold(14.0),
            palette.text,
            (width - card_marks_width(mark)).max(1.0),
            1,
        );
        let title_height = title_galley.size().y;
        let title_rect = place(&title_galley, top + (20.0 - title_height) / 2.0);
        if shown.title.is_some() {
            ui.painter()
                .galley(title_rect.min, title_galley, palette.text);
            let explicit = paint_card_marks(ui, &palette, mark, title_rect);
            super::plugin_dom::card_explicit(card_key.as_deref(), explicit);
        }
        top += 21.0;
        let mut subtitle_rect = Rect::NOTHING;
        if let Some(galley) = subtitle_galley {
            subtitle_rect = place(&galley, top + 1.0);
            if shown.subtitle.as_deref().is_some_and(|s| !s.is_empty()) {
                ui.painter().galley(subtitle_rect.min, galley, secondary);
            }
            top += 20.0 * subtitle_rows + 3.0;
        }
        super::plugin_dom::card_words(
            card_key.as_deref(),
            title,
            title_rect,
            subtitle,
            subtitle_rect,
        );
        if !meta.is_empty() {
            let words = super::plugin_dom::card_meta_text(card_key.as_deref(), meta);
            let mut job = egui::text::LayoutJob::default();
            job.append(
                &words.as_deref().unwrap_or(meta).to_uppercase(),
                0.0,
                egui::TextFormat {
                    font_id: theme::semibold(10.0),
                    color: secondary,
                    extra_letter_spacing: 1.2,
                    ..Default::default()
                },
            );
            let galley = ui.painter().layout_job(job);
            let height = galley.size().y;
            let meta_rect = place(&galley, top + (16.0 - height) / 2.0);
            super::plugin_dom::card_meta(card_key.as_deref(), meta, meta_rect);
            if words.is_some() {
                ui.painter().galley(meta_rect.min, galley, secondary);
            }
        }
        let center = if circular {
            image_rect.center()
        } else {
            pos2(
                image_rect.left() + 16.0 + 20.0,
                image_rect.bottom() - 16.0 - 20.0,
            )
        };
        let button_rect = Rect::from_center_size(center, Vec2::splat(40.0));
        // The play button's anchor is where it shows; a plugin can hide it.
        let play_shown = playable && super::plugin_dom::card_play(card_key.as_deref(), button_rect);
        if play_shown && overlay > 0.0 {
            play = card_play_circle_button(
                ui,
                &response,
                button_rect,
                40.0,
                card_key.as_deref(),
                playing,
                overlay,
                app.locale,
                play_id_key,
            );
        }
        if !circular && overlay > 0.0 {
            let wide = image_rect.width() >= 176.0;
            let inset = if wide { 16.0 } else { 8.0 };
            let side = if wide { 40.0 } else { 34.0 };
            let gap = if wide { 8.0 } else { 4.0 };
            let play_right = if play_shown {
                button_rect.right()
            } else {
                image_rect.left()
            };
            (heart, more, more_clicked) = card_overlay_actions(
                ui,
                app.locale,
                &response,
                image_rect,
                card_key.as_deref(),
                inset,
                side,
                gap,
                play_right,
                overlay,
                heart_state,
                more_menu,
                heart_id,
                more_id,
            );
        }
    }
    crate::autoscroll::row(ui, &response);
    theme::focus_ring(ui, &response);
    CardResponse {
        clicked: response.clicked() && !play && !heart && !more_clicked,
        response,
        play,
        heart,
        more,
    }
}

/// Circular card/artist Play overlay button that reads and claims the themed
/// look from `card-play:N:fx` (and `card-play:N` / `card-play:N:icon`) so
/// themed backgrounds always render cleanly as circles instead of an un-claimed
/// dark square behind a hardcoded white disc.
#[expect(clippy::too_many_arguments)]
fn card_play_circle_button(
    ui: &mut Ui,
    parent: &egui::Response,
    button_rect: Rect,
    diameter: f32,
    card_key: Option<&str>,
    playing: bool,
    overlay: f32,
    locale: Locale,
    play_id_key: egui::Id,
) -> bool {
    let base_key = card_key
        .and_then(|k| k.strip_prefix("card:")?.parse::<usize>().ok())
        .map(crate::luna::dom_anchors::keys::card_play);
    themed_play_circle_button(
        ui,
        parent,
        button_rect,
        diameter,
        base_key,
        playing,
        overlay,
        locale,
        Some(play_id_key),
    )
}

#[expect(clippy::too_many_arguments)]
pub(super) fn themed_play_circle_button(
    ui: &mut Ui,
    parent: &egui::Response,
    button_rect: Rect,
    diameter: f32,
    base_key: Option<String>,
    playing: bool,
    overlay: f32,
    locale: Locale,
    play_id_key: Option<egui::Id>,
) -> bool {
    let mut child = ui.new_child(
        UiBuilder::new()
            .id_salt("overlay-play")
            .max_rect(button_rect)
            .layout(Layout::centered_and_justified(egui::Direction::LeftToRight)),
    );
    let actual_play_id = child.next_auto_id();
    if let Some(play_id_key) = play_id_key {
        ui.data_mut(|d| d.insert_temp(play_id_key, actual_play_id));
    }
    child.multiply_opacity(overlay);
    let icon = if playing {
        Icon::PauseFilled
    } else {
        Icon::PlayFilled
    };
    let tooltip = gettext(locale, if playing { "Pause" } else { "Play" });
    let (fx_key, play_key, icon_key) = match base_key {
        Some(base) if super::plugin_dom::on() => (
            Some(format!("{base}:fx")),
            Some(base.clone()),
            Some(format!("{base}:icon")),
        ),
        _ => (None, None, None),
    };
    let fx_look = fx_key.as_deref().and_then(super::plugin_dom::anchor_look);
    let play_look = play_key.as_deref().and_then(super::plugin_dom::anchor_look);
    let icon_look = icon_key.as_deref().and_then(super::plugin_dom::anchor_look);

    let box_styled = fx_look.as_ref().is_some_and(|l| l.paints_box())
        || play_look.as_ref().is_some_and(|l| l.paints_box());
    let icon_color = icon_look
        .as_ref()
        .and_then(|l| l.icon)
        .or_else(|| fx_look.as_ref().and_then(|l| l.icon))
        .or_else(|| play_look.as_ref().and_then(|l| l.icon))
        .unwrap_or(Color32::BLACK);

    if !box_styled {
        return theme::circle_button(
            &mut child,
            parent,
            icon,
            diameter,
            Color32::WHITE,
            Color32::from_gray(0xdd),
            icon_color,
            &tooltip,
        );
    }

    // Claim the themed play-button boxes so underlay.rs never paints an
    // overlapping square behind the circular control.
    if let Some(l) = &fx_look {
        l.claim();
    }
    if let Some(l) = &play_look {
        l.claim();
    }

    let primary_look = fx_look
        .as_ref()
        .filter(|l| l.paints_box())
        .or(play_look.as_ref());
    let primary_key = if fx_look.as_ref().is_some_and(|l| l.paints_box()) {
        fx_key.as_deref()
    } else {
        play_key.as_deref()
    };

    // Rich look (gradients, borders, shadows, backdrop) paints directly into
    // the press-scaled circle; flat themed fills animate hover cleanly.
    if let (Some(key), Some(look)) = (primary_key, primary_look)
        && super::plugin_dom::paints_beyond_fill(look)
    {
        let (rect, response) =
            child.allocate_exact_size(Vec2::splat(diameter), Sense::focusable_noninteractive());
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, child.is_enabled(), &tooltip)
        });
        let over = child.rect_contains_pointer(rect);
        let pressed = over && parent.is_pointer_button_down_on();
        let clicked = parent.clicked()
            && parent
                .interact_pointer_pos()
                .is_some_and(|pos| rect.contains(pos));
        let keyed = response.has_focus()
            && child.input(|input| {
                input.key_pressed(egui::Key::Enter) || input.key_pressed(egui::Key::Space)
            });
        if child.is_rect_visible(rect) {
            let scale = crate::motion::value(
                child.ctx(),
                response.id.with("press-scale"),
                if pressed {
                    crate::motion::tidal::PRESS_SCALE
                } else {
                    1.0
                },
                crate::motion::tidal::PRESS,
            );
            let scaled = Rect::from_center_size(rect.center(), Vec2::splat(diameter * scale));
            let circle =
                CornerRadius::same((diameter * scale / 2.0).round().clamp(0.0, 255.0) as u8);
            let native_fill = look.fill.unwrap_or(Color32::WHITE);
            super::plugin_dom::paint_look_with_fill(
                &child,
                key,
                look,
                scaled,
                look.corners_or(circle),
                native_fill,
            );
            let icon_size = diameter * 0.46 * scale;
            let icon_rect = Rect::from_center_size(rect.center(), Vec2::splat(icon_size));
            icon.image(icon_color, icon_size)
                .paint_at(&child, icon_rect);
        }
        theme::focus_ring(&child, &response);
        if over && !tooltip.is_empty() {
            response.on_hover_text(&*tooltip);
        }
        return clicked || keyed;
    }

    let fill = primary_look.and_then(|l| l.fill).unwrap_or(Color32::WHITE);
    let fill_hover = if fill == Color32::WHITE {
        Color32::from_gray(0xdd)
    } else if fill.a() == 0 {
        Color32::TRANSPARENT
    } else {
        fill.lerp_to_gamma(Color32::WHITE, 0.14)
    };
    theme::circle_button(
        &mut child, parent, icon, diameter, fill, fill_hover, icon_color, &tooltip,
    )
}

#[expect(clippy::too_many_arguments)]
fn card_overlay_actions(
    ui: &mut Ui,
    locale: Locale,
    parent: &egui::Response,
    image_rect: Rect,
    card_key: Option<&str>,
    inset: f32,
    side: f32,
    gap: f32,
    play_right: f32,
    overlay: f32,
    heart_state: Option<Option<bool>>,
    more_menu: Option<egui::Id>,
    heart_id: egui::Id,
    more_id: egui::Id,
) -> (bool, Option<egui::Response>, bool) {
    let card_index = card_key.and_then(|k| k.strip_prefix("card:")?.parse::<usize>().ok());
    let fav_key = card_index.map(crate::luna::dom_anchors::keys::card_favorite);
    let menu_key = card_index.map(crate::luna::dom_anchors::keys::card_menu);
    let fav_hidden = fav_key.as_deref().is_some_and(super::plugin_dom::hidden);
    let menu_hidden = menu_key.as_deref().is_some_and(super::plugin_dom::hidden);

    let mut heart_clicked = false;
    let mut more_response = None;
    let mut more_clicked = false;

    let heart_rect = Rect::from_min_size(
        pos2(
            image_rect.right() - inset - side,
            image_rect.bottom() - inset - side,
        ),
        Vec2::splat(side),
    );
    let heart_shown = heart_state.is_some() && !fav_hidden && heart_rect.left() >= play_right + 4.0;
    if let (true, Some(saved)) = (heart_shown, heart_state) {
        let is_saved = saved == Some(true);
        let (icon, color, tooltip) = if is_saved {
            (
                Icon::HeartFilled,
                Color32::from_rgb(0x33, 0xff, 0xee),
                gettext(locale, "Remove from My Collection"),
            )
        } else {
            (
                Icon::Heart,
                Color32::WHITE,
                gettext(locale, "Add to My Collection"),
            )
        };
        let mut child = ui.new_child(
            UiBuilder::new()
                .max_rect(heart_rect)
                .layout(Layout::centered_and_justified(egui::Direction::LeftToRight)),
        );
        child.multiply_opacity(overlay);
        (heart_clicked, _) = card_overlay_button(
            &mut child,
            parent,
            heart_id,
            icon,
            side,
            color,
            tooltip.as_ref(),
            false,
            fav_key.as_deref(),
        );
    }

    let more_right = if heart_shown {
        heart_rect.left() - gap
    } else {
        image_rect.right() - inset
    };
    let more_rect = Rect::from_min_size(
        pos2(more_right - side, image_rect.bottom() - inset - side),
        Vec2::splat(side),
    );
    if let Some(menu_id) = more_menu
        && !menu_hidden
        && more_rect.left() >= play_right + 4.0
    {
        let open = egui::Popup::is_id_open(ui.ctx(), menu_id);
        let mut child = ui.new_child(
            UiBuilder::new()
                .max_rect(more_rect)
                .layout(Layout::centered_and_justified(egui::Direction::LeftToRight)),
        );
        child.multiply_opacity(overlay);
        let (clicked, resp) = card_overlay_button(
            &mut child,
            parent,
            more_id,
            Icon::Ellipsis,
            side,
            Color32::WHITE,
            gettext(locale, "More options").as_ref(),
            open,
            menu_key.as_deref(),
        );
        if clicked {
            egui::Popup::toggle_id(ui.ctx(), menu_id);
        }
        more_clicked = clicked;
        more_response = Some(resp);
    }

    (heart_clicked, more_response, more_clicked)
}

#[expect(clippy::too_many_arguments)]
fn card_overlay_button(
    ui: &mut Ui,
    parent: &egui::Response,
    button_id: egui::Id,
    icon: Icon,
    side: f32,
    icon_color: Color32,
    tooltip: &str,
    active: bool,
    anchor_key: Option<&str>,
) -> (bool, egui::Response) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(side), egui::Sense::hover());
    let response = ui.interact(rect, button_id, egui::Sense::focusable_noninteractive());
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), tooltip)
    });
    let over = ui.rect_contains_pointer(rect);
    let pressed = over && parent.is_pointer_button_down_on();
    let clicked = parent.clicked()
        && parent
            .interact_pointer_pos()
            .is_some_and(|pos| rect.contains(pos));
    let keyed = response.has_focus()
        && ui.input(|input| {
            input.key_pressed(egui::Key::Enter) || input.key_pressed(egui::Key::Space)
        });
    let look = anchor_key.and_then(super::plugin_dom::anchor_look);
    if ui.is_rect_visible(rect) {
        let native_fill = if over || active {
            Color32::from_white_alpha(36)
        } else {
            Color32::TRANSPARENT
        };
        let scale = crate::motion::value(
            ui.ctx(),
            response.id.with("press-scale"),
            if pressed {
                crate::motion::tidal::PRESS_SCALE
            } else {
                1.0
            },
            crate::motion::tidal::PRESS,
        );
        let scaled = Rect::from_center_size(rect.center(), Vec2::splat(side * scale));
        let circle = CornerRadius::same((side * scale / 2.0).round().clamp(0.0, 255.0) as u8);
        let icon_color = look.as_ref().and_then(|l| l.icon).unwrap_or(icon_color);
        if let (Some(key), Some(l)) = (anchor_key, look.as_ref())
            && l.paints_box()
        {
            l.claim();
            let themed_fill = l.fill.unwrap_or(native_fill);
            if super::plugin_dom::paints_beyond_fill(l) {
                super::plugin_dom::paint_look_with_fill(
                    ui,
                    key,
                    l,
                    scaled,
                    l.corners_or(circle),
                    themed_fill,
                );
            } else if themed_fill.a() > 0 {
                ui.painter()
                    .rect_filled(scaled, l.corners_or(circle), themed_fill);
            }
        } else if native_fill != Color32::TRANSPARENT {
            ui.painter()
                .circle_filled(rect.center(), side / 2.0 * scale, native_fill);
        }
        let icon_size = (side * 0.46 * scale).round();
        let icon_rect = Rect::from_center_size(rect.center(), Vec2::splat(icon_size));
        icon.image(icon_color, icon_size).paint_at(ui, icon_rect);
    }
    theme::focus_ring(ui, &response);
    if over && !tooltip.is_empty() {
        response.clone().on_hover_text(tooltip);
    }
    (clicked || keyed, response)
}

/// A TIDAL section header: the 19-point bold title and, at the right, the
/// 24-point previous/next circles. Returns which arrow was pressed (-1, 0, 1).
pub fn section_header(ui: &mut Ui, palette: &Palette, title: &str, arrows: (bool, bool)) -> i8 {
    section_header_more(ui, palette, title, arrows, None).0
}

/// [`section_header`] with TIDAL's "View all" (14/22 w500 white) at the
/// far right and the arrows 16 before it. Also returns whether View all was
/// clicked.
pub fn section_header_more(
    ui: &mut Ui,
    palette: &Palette,
    title: &str,
    arrows: (bool, bool),
    more: Option<&str>,
) -> (i8, bool) {
    section_header_parts(ui, palette, title, Some(arrows), more, None)
}

/// A section header with only "View all" at the right, no paging arrows
/// (Explore's pill rows, a page's song table). Returns whether View all
/// was clicked.
pub fn section_header_link(
    ui: &mut Ui,
    palette: &Palette,
    title: &str,
    more: Option<&str>,
) -> bool {
    section_header_parts(ui, palette, title, None, more, None).1
}

/// A section header; `shelf`, the index of the shelf it heads: its title,
/// arrows and View all are that shelf's header anchors (TIDAL's horizontal
/// list header), drawn with the words a plugin gave them and not at all
/// where a plugin hid them.
fn section_header_parts(
    ui: &mut Ui,
    palette: &Palette,
    title: &str,
    arrows: Option<(bool, bool)>,
    more: Option<&str>,
    shelf: Option<usize>,
) -> (i8, bool) {
    use crate::luna::dom_anchors::keys;
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
    let full = rect;
    let hidden = |key: Option<String>| key.is_some_and(|k| super::plugin_dom::hidden(&k));
    let worded = |key: Option<String>, native: &str| -> String {
        key.map_or_else(
            || native.to_string(),
            |k| super::plugin_dom::text(&k, native).into_owned(),
        )
    };
    let mut more_clicked = false;
    let mut view_all = None;
    // A View all a plugin hid keeps its anchor and its place, unpainted.
    let section = shelf
        .is_none()
        .then(super::plugin_dom::next_section_header_index)
        .flatten();
    let more_key = shelf
        .map(keys::shelf_view_all)
        .or_else(|| section.map(|i| keys::module_header_part(i, "view-all")));
    let more_label_key = shelf
        .map(keys::shelf_view_all_label)
        .or_else(|| section.map(|i| keys::module_header_part(i, "view-all-label")));
    let more_hidden = hidden(more_key.clone());
    let rect = if let Some(label) = more {
        let words = worded(more_label_key.clone(), label);
        let look = more_key.as_deref().and_then(super::plugin_dom::anchor_look);
        let boxed = look.as_deref().is_some_and(|l| l.paints_box());
        let pad = look
            .as_deref()
            .and_then(|l| l.pad())
            .unwrap_or([0.0; 4])
            .map(|p| p.clamp(0.0, 24.0));
        // Laid out without a colour, so the tint below applies.
        let galley =
            ui.painter()
                .layout_no_wrap(words.clone(), theme::semibold(14.0), Color32::PLACEHOLDER);
        let width = galley.size().x + pad[1] + pad[3];
        let height = (galley.size().y + pad[0] + pad[2]).max(22.0);
        let link = Rect::from_min_size(
            pos2(rect.right() - width, rect.center().y - height / 2.0),
            vec2(width, height),
        );
        view_all = Some((label.to_string(), link));
        if !more_hidden {
            let response = ui.interact(link, ui.id().with(("section-more", title)), Sense::click());
            response
                .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Link, true, &words));
            if boxed && let (Some(key), Some(look)) = (more_key.as_deref(), look.as_deref()) {
                super::plugin_dom::paint_look(ui, key, look, link, egui::CornerRadius::ZERO);
            }
            let themed_rest = more_label_key
                .as_deref()
                .and_then(super::plugin_dom::color)
                .or_else(|| {
                    more_key.as_deref().and_then(|key| {
                        look.as_deref()
                            .filter(|l| l.words().is_some())
                            .map(|l| super::plugin_dom::look_text(key, Some(l), palette.secondary))
                    })
                });
            let rest = themed_rest.unwrap_or(palette.secondary);
            let hover = themed_rest.unwrap_or(palette.text);
            // TIDAL's View all: grey (white at 55 %), white under the pointer,
            // `color .3s`.
            let color = crate::motion::color(
                ui.ctx(),
                response.id.with("tint"),
                response.hovered(),
                rest,
                hover,
                crate::motion::Transition::new(0.3, crate::motion::ease::EASE),
            );
            ui.painter().galley(
                pos2(
                    link.left() + pad[3],
                    link.center().y - galley.size().y / 2.0,
                ),
                galley,
                color,
            );
            more_clicked = response.clicked();
        }
        Rect::from_min_max(rect.min, pos2(link.left() - 16.0, rect.bottom()))
    } else {
        rect
    };
    let mut title_rect = Rect::from_min_size(rect.min, vec2(rect.width(), 26.0));
    if !hidden(shelf.map(keys::shelf_title)) {
        let words = worded(shelf.map(keys::shelf_title), title);
        // The title's box is its words', on the 26-point line (TIDAL's h2).
        let color = super::plugin_dom::subheadline_color(super::plugin_dom::market_text(palette));
        let galley = super::plugin_dom::subheadline_galley(
            ui,
            words,
            super::plugin_dom::subheadline_font(19.0),
            color,
        );
        let drawn = egui::Align2::LEFT_CENTER
            .anchor_size(pos2(rect.left(), rect.center().y), galley.size());
        ui.painter().galley(drawn.min, galley, color);
        title_rect = Rect::from_x_y_ranges(drawn.x_range(), title_rect.y_range());
    }
    let mut pressed = 0;
    let mut buttons = [None, None];
    if let Some(arrows) = arrows {
        for (index, (icon, enabled)) in [
            (Icon::ChevronLeft, arrows.0),
            (Icon::ChevronRight, arrows.1),
        ]
        .into_iter()
        .enumerate()
        {
            let center = pos2(
                rect.right() - 12.0 - (1 - index) as f32 * 34.0,
                rect.center().y,
            );
            let button = Rect::from_center_size(center, Vec2::splat(24.0));
            buttons[index] = Some((button, enabled));
            if hidden(shelf.map(if index == 0 {
                keys::shelf_previous
            } else {
                keys::shelf_next
            })) {
                continue;
            }
            let response = ui.interact(
                button,
                ui.id().with(("section-arrow", title, index)),
                if enabled {
                    Sense::click()
                } else {
                    Sense::hover()
                },
            );
            // TIDAL's paging arrows: `background-color .1s` on the enter curve.
            let (rest, hover) = if palette.dark {
                (Color32::from_white_alpha(26), Color32::from_white_alpha(51))
            } else {
                (Color32::from_black_alpha(14), Color32::from_black_alpha(28))
            };
            let fill = crate::motion::color(
                ui.ctx(),
                response.id.with("fill"),
                enabled && response.hovered(),
                rest,
                hover,
                crate::motion::Transition::new(0.1, crate::motion::ease::ENTER),
            );
            // A theme's box for the arrow, or its clearing of TIDAL's disc.
            let arrow = shelf.map(if index == 0 {
                keys::shelf_previous
            } else {
                keys::shelf_next
            });
            match arrow
                .as_deref()
                .filter(|key| super::plugin_dom::anchor_look(key).is_some())
            {
                Some(key) => {
                    super::plugin_dom::paint_part(
                        ui,
                        key,
                        button,
                        egui::CornerRadius::same(12),
                        fill,
                    );
                }
                None => {
                    ui.painter().circle_filled(center, 12.0, fill);
                }
            }
            let color = if enabled {
                palette.second_line()
            } else if palette.dark {
                Color32::from_white_alpha(38)
            } else {
                palette.text.gamma_multiply(0.25)
            };
            theme::paint_icon(ui, icon, button, 16.0, color);
            if enabled && response.clicked() {
                pressed = if index == 0 { -1 } else { 1 };
            }
        }
    }
    // The header's anchors (a shelf's, or another module's), while Luna is on.
    if super::plugin_dom::on() {
        let r = super::plugin_dom::rect;
        let header = crate::luna::dom_anchors::ShelfHeader {
            rect: r(full),
            title: title.to_string(),
            title_rect: r(title_rect),
            previous: buttons[0].map(|(b, e)| (r(b), e)),
            next: buttons[1].map(|(b, e)| (r(b), e)),
            view_all: view_all.map(|(label, link)| (label, r(link))),
            page_module: None,
        };
        if shelf.is_some() {
            super::plugin_dom::shelf_header(header);
        } else {
            super::plugin_dom::section_header(header);
        }
    }
    (pressed, more_clicked)
}

/// A shelf slides one page when an arrow is pressed: native smooth scrolling.
const SHELF_SLIDE: crate::motion::Transition =
    crate::motion::Transition::new(0.35, crate::motion::ease::EASE_IN_OUT);

/// A TIDAL shelf: a section header, then one row of cards sized so whole
/// cards fill the width, paged by the header's arrows. 40 points follow it.
pub fn shelf(
    ui: &mut Ui,
    palette: &Palette,
    id: &str,
    title: &str,
    add_contents: impl FnOnce(&mut Ui),
) {
    shelf_more(ui, palette, id, title, None, add_contents);
}

/// A [`shelf`] whose header carries "View all" (`more`, its label);
/// returns whether that was clicked.
pub fn shelf_more(
    ui: &mut Ui,
    palette: &Palette,
    id: &str,
    title: &str,
    more: Option<&str>,
    add_contents: impl FnOnce(&mut Ui),
) -> bool {
    shelf_sized(ui, palette, id, title, more, CardSizing::FEED, add_contents)
}

/// A [`shelf_more`] whose cards follow `sizing`.
pub fn shelf_sized(
    ui: &mut Ui,
    palette: &Palette,
    id: &str,
    title: &str,
    more: Option<&str>,
    sizing: CardSizing,
    add_contents: impl FnOnce(&mut Ui),
) -> bool {
    shelf_sized_arrows(ui, palette, id, title, more, sizing, true, add_contents)
}

/// [`shelf_sized`], with the header's paging arrows only when `arrows`
/// (TIDAL leaves them out of a row whose cards all fit).
#[expect(clippy::too_many_arguments)]
pub fn shelf_sized_arrows(
    ui: &mut Ui,
    palette: &Palette,
    id: &str,
    title: &str,
    more: Option<&str>,
    sizing: CardSizing,
    arrows: bool,
    add_contents: impl FnOnce(&mut Ui),
) -> bool {
    let mut unit = ();
    shelf_sized_with_header(
        ui,
        id,
        sizing,
        arrows,
        &mut unit,
        |_, ui, arrow_state| {
            section_header_parts(
                ui,
                palette,
                title,
                arrow_state,
                more,
                super::plugin_dom::next_shelf_index(),
            )
        },
        |_, ui| add_contents(ui),
    )
}

/// [`shelf_sized_arrows`] with a caller-supplied header callback (e.g. feed
/// shelves with info tooltips and subtitles).
pub fn shelf_sized_with_header<T>(
    ui: &mut Ui,
    id: &str,
    sizing: CardSizing,
    arrows: bool,
    state: &mut T,
    render_header: impl FnOnce(&mut T, &mut Ui, Option<(bool, bool)>) -> (i8, bool),
    add_contents: impl FnOnce(&mut T, &mut Ui),
) -> bool {
    // A theme's spacing for the row (`column-gap`, `padding-top`,
    // `margin-bottom` of the cotton candy family's `._cardContainer_`).
    let themed = super::plugin_dom::shelf_spacing();
    let sizing = themed
        .and_then(|s| s.column_gap)
        .map_or(sizing, |gap| CardSizing { gap, ..sizing });
    let (above, below) = themed.map_or((0.0, 0.0), |s| (s.above, s.below));
    let width = ui.available_width();
    let card = sizing.width(width);
    let offset_id = egui::Id::new(("shelf-offset", id));
    let extent_id = egui::Id::new(("shelf-extent", id));
    let offset = ui
        .ctx()
        .data(|data| data.get_temp::<f32>(offset_id))
        .unwrap_or(0.0);
    let extent = ui
        .ctx()
        .data(|data| data.get_temp::<f32>(extent_id))
        .unwrap_or(0.0);
    let page = (card + sizing.gap) * sizing.columns(width) as f32;
    let max_offset = (extent - width).max(0.0);
    // The arrows slide the shelf (`scroll-behavior: smooth`): where the
    // slide started, where it ends and when, kept while it runs.
    let slide_id = egui::Id::new(("shelf-slide", id));
    let now = ui.input(|input| input.time);
    let slide = ui
        .ctx()
        .data(|data| data.get_temp::<(f32, f32, f64)>(slide_id));
    let duration = f64::from(crate::motion::seconds(ui.ctx(), SHELF_SLIDE.seconds));
    let sliding = slide.map(|(from, to, start)| {
        let t = if duration > 0.0 {
            ((now - start) / duration).clamp(0.0, 1.0) as f32
        } else {
            1.0
        };
        (from + (to - from) * SHELF_SLIDE.ease.at(t), to, t < 1.0)
    });
    let resting = sliding.map_or(offset, |(_, to, _)| to);
    let (pressed, more_clicked) = render_header(
        state,
        ui,
        arrows.then_some((resting > 0.5, resting < max_offset - 0.5)),
    );
    ui.add_space(16.0 + above);
    set_card_width(ui, card);
    let mut area = egui::ScrollArea::horizontal()
        .id_salt(id)
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden);
    let mut moving = sliding.filter(|slide| slide.2);
    if pressed != 0 {
        let from = sliding.map_or(offset, |(value, ..)| value);
        let to = (resting + f32::from(pressed) * page).clamp(0.0, max_offset);
        ui.ctx()
            .data_mut(|data| data.insert_temp(slide_id, (from, to, now)));
        if duration > 0.0 {
            moving = Some((from, to, true));
        }
        area = area.horizontal_scroll_offset(if duration > 0.0 { from } else { to });
    } else if let Some((value, _, running)) = sliding {
        area = area.horizontal_scroll_offset(value);
        if !running {
            ui.ctx()
                .data_mut(|data| data.remove::<(f32, f32, f64)>(slide_id));
        }
    }
    if moving.is_some() {
        ui.ctx().request_repaint();
    }
    let cards_start = paint_list_end(ui);
    let output = crate::autoscroll::show(ui, area, egui::Vec2b::new(true, false), |ui| {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = sizing.gap;
            ui.ctx()
                .data_mut(|data| data.insert_temp(shelf_portrait_id(), true));
            add_contents(state, ui);
            ui.ctx()
                .data_mut(|data| data.remove::<bool>(shelf_portrait_id()));
        });
    });
    ui.ctx().data_mut(|data| {
        data.insert_temp(offset_id, output.state.offset.x);
        data.insert_temp(extent_id, output.content_size.x);
    });
    // A theme's box round the row (Meteor Night's glass), under the cards:
    // its size is known only once they are laid out.
    // The row is the view of the cards, as tall as they are: on a page the
    // scroll area's own box runs down without end (the column scrolls).
    let row = egui::Rect::from_min_size(
        output.inner_rect.min,
        vec2(output.inner_rect.width(), output.content_size.y),
    );
    let box_start = paint_list_end(ui);
    if super::plugin_dom::paint_shelf_box(ui, row) {
        paint_first(ui, cards_start, box_start, paint_list_end(ui));
    }
    super::plugin_dom::shelf_row(row);
    ui.add_space((40.0 + below).max(0.0));
    more_clicked
}

/// Where the next shape painted into `ui`'s layer will go.
fn paint_list_end(ui: &Ui) -> egui::layers::ShapeIdx {
    let layer = ui.layer_id();
    ui.ctx()
        .graphics_mut(|graphics| graphics.entry(layer).next_idx())
}

/// Moves the shapes painted on `ui`'s layer from `mid` to `end` before
/// those from `start` to `mid`: what was painted last is drawn under them.
fn paint_first(
    ui: &Ui,
    start: egui::layers::ShapeIdx,
    mid: egui::layers::ShapeIdx,
    end: egui::layers::ShapeIdx,
) {
    if mid.0 <= start.0 || end.0 <= mid.0 {
        return;
    }
    let layer = ui.layer_id();
    ui.ctx().graphics_mut(|graphics| {
        let list = graphics.entry(layer);
        let mut shapes: Vec<egui::epaint::ClippedShape> = list
            .all_entries()
            .skip(start.0)
            .take(end.0 - start.0)
            .cloned()
            .collect();
        shapes.rotate_left(mid.0 - start.0);
        for (i, shape) in shapes.into_iter().enumerate() {
            list.mutate_shape(egui::layers::ShapeIdx(start.0 + i), |c| *c = shape);
        }
    });
}

/// The widest TIDAL lets a feed column grow (Home, Explore, Search).
pub const FEED_MAX_WIDTH: f32 = 1500.0;

/// TIDAL's feed column (Home, an artist's page): at most [`FEED_MAX_WIDTH`]
/// wide with [`feed_gutter`] either side, centred in the page area the page
/// frame pads by [`PAGE_PADDING`].
pub fn feed_column(ui: &mut Ui, add_contents: impl FnOnce(&mut Ui)) {
    feed_column_capped(ui, FEED_MAX_WIDTH, add_contents);
}

/// The room TIDAL's desktop app leaves either side of the feed column in a
/// window `window` wide: 4 % of the window (`padding-inline: 4vw`), 85 of a
/// 2137 point window and 40 of a 1000 point one, with the play queue open
/// or not.
pub fn feed_gutter(window: f32) -> f32 {
    0.04 * window
}

/// The width of Home's feed in a window `window` wide beside a sidebar
/// `sidebar` wide: TIDAL's `max-width: calc(92vw - sidebar)`, never past
/// [`FEED_MAX_WIDTH`] (1084.8 of a 1440 window with the 240 sidebar).
pub fn home_feed_cap(window: f32, sidebar: f32) -> f32 {
    (0.92 * window - sidebar).clamp(0.0, FEED_MAX_WIDTH)
}

/// [`feed_column`] at most `cap` wide.
pub fn feed_column_capped(ui: &mut Ui, cap: f32, add_contents: impl FnOnce(&mut Ui)) {
    let full = ui.available_width() + 2.0 * PAGE_PADDING;
    let gutter = feed_gutter(ui.ctx().content_rect().width());
    let width = (full - 2.0 * gutter).clamp(0.0, cap);
    let left = (full - width) / 2.0 - PAGE_PADDING;
    let top_left = pos2(ui.cursor().left() + left, ui.cursor().top());
    ui.scope_builder(
        UiBuilder::new().max_rect(Rect::from_min_size(top_left, vec2(width, f32::INFINITY))),
        |ui| {
            ui.set_width(width);
            ui.spacing_mut().item_spacing.y = 0.0;
            add_contents(ui);
        },
    );
}

/// The widest TIDAL lets an album, playlist or mix page grow.
pub const PAGE_MAX_WIDTH: f32 = 1472.0;

/// TIDAL's album and playlist column: at most [`PAGE_MAX_WIDTH`] wide with
/// 48 points either side (1104 of a 1200-point main area), centred. On a
/// My Collection page, as wide, as high and as far moved as a theme makes
/// TIDAL's page box ([`super::plugin_dom::collection_page`]).
pub fn page_column(ui: &mut Ui, add_contents: impl FnOnce(&mut Ui)) {
    let full = ui.available_width() + 2.0 * PAGE_PADDING;
    let mut width = (full - 96.0).clamp(0.0, PAGE_MAX_WIDTH);
    let mut shift = Vec2::ZERO;
    if let Some(page) = super::plugin_dom::collection_page(width, full) {
        width = page.width;
        shift = page.translate + vec2(0.0, page.top);
    }
    let left = (full - width) / 2.0 - PAGE_PADDING;
    let top_left = pos2(ui.cursor().left() + left, ui.cursor().top()) + shift;
    ui.scope_builder(
        UiBuilder::new().max_rect(Rect::from_min_size(top_left, vec2(width, f32::INFINITY))),
        |ui| {
            ui.set_width(width);
            ui.spacing_mut().item_spacing.y = 0.0;
            add_contents(ui);
        },
    );
}

/// A wrapping grid of cards.
pub fn grid(ui: &mut Ui, add_contents: impl FnOnce(&mut Ui)) {
    // Whole points, so the last card of a row still fits beside the others
    // instead of wrapping to the next.
    set_card_width(ui, card_width_for(ui.available_width()).floor());
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(CARD_GAP, 24.0);
        add_contents(ui);
    });
}

pub fn sanitize_error_message<'a>(message: &'a str, locale: Locale) -> std::borrow::Cow<'a, str> {
    if message.contains(crate::http::OFFLINE_MODE_ERROR) {
        gettext(
            locale,
            "That needs a connection. Turn off offline mode to use TIDAL.",
        )
    } else if message.contains("http://")
        || message.contains("https://")
        || message.contains("error sending request for url")
        || message.contains("dns error")
        || message.contains("connection closed")
    {
        gettext(locale, "Network connection error. Check your connection.")
    } else {
        std::borrow::Cow::Borrowed(message)
    }
}

pub fn error_row(ui: &mut Ui, app: &mut App, message: &str, retry: Option<Page>) {
    let palette = app.palette;
    let sanitized = sanitize_error_message(message, app.locale);
    ui.horizontal(|ui| {
        ui.add_space(8.0);
        theme::icon(ui, Icon::CircleAlert, 16.0, palette.danger);
        theme::text(
            ui,
            sanitized.as_ref(),
            theme::regular(13.0),
            palette.secondary,
        );
        if message.contains(crate::http::OFFLINE_MODE_ERROR) {
            if theme::soft_button(ui, &palette, None, &gettext(app.locale, "Go online"), false)
                .clicked()
            {
                app.actions.push(Action::SetOfflineMode(false));
            }
        } else if let Some(page) = retry
            && theme::soft_button(
                ui,
                &palette,
                Some(Icon::Refresh),
                &gettext(app.locale, "Retry"),
                false,
            )
            .clicked()
        {
            app.actions.push(Action::Reload(page));
        }
    });
}

pub fn empty_state(ui: &mut Ui, palette: &Palette, icon: Icon, title: &str, body: &str) {
    ui.add_space(48.0);
    ui.vertical_centered(|ui| {
        theme::icon(ui, icon, 40.0, palette.dim);
        ui.add_space(8.0);
        theme::text(ui, title, theme::semibold(16.0), palette.text);
        ui.add_space(2.0);
        // The explanation wraps: a narrow window used to cut it to one line.
        let font = theme::regular(13.5);
        if crate::bidi::is_rtl(body) {
            let galley = crate::bidi::layout(
                ui.painter(),
                body,
                font,
                palette.secondary,
                ui.available_width(),
                4,
                Some(crate::bidi::ELLIPSIS),
            );
            ui.add(egui::Label::new(galley).selectable(false));
        } else {
            ui.add(
                egui::Label::new(
                    egui::RichText::new(body)
                        .font(font)
                        .color(palette.secondary),
                )
                .wrap()
                .selectable(false),
            );
        }
    });
}

pub enum SliderEvent {
    None,
    Dragging(f32),
    Committed(f32),
}

/// Whole notches the wheel turned over `response` since last asked, up
/// being positive. A mouse's detent is one event, however many lines the
/// system multiplies it into (Windows says three by default, #103); a
/// free-spinning wheel's fractional lines and a trackpad's points add up
/// to the same steps, fifty points to a notch.
pub fn wheel_notches(ui: &Ui, response: &egui::Response) -> i32 {
    const NOTCH: f32 = 50.0;
    if !response.hovered() {
        return 0;
    }
    let (lines, points) = ui.input(|input| {
        let mut lines = 0.0f32;
        let mut points = 0.0f32;
        for event in &input.events {
            if let egui::Event::MouseWheel { unit, delta, .. } = event {
                match unit {
                    egui::MouseWheelUnit::Line | egui::MouseWheelUnit::Page => {
                        lines += if delta.y.abs() >= 1.0 {
                            delta.y.signum()
                        } else {
                            delta.y
                        };
                    }
                    egui::MouseWheelUnit::Point => points += delta.y,
                }
            }
        }
        (lines, points)
    });
    let id = response.id.with("wheel");
    let total = ui.data(|data| data.get_temp::<f32>(id)).unwrap_or(0.0) + points + lines * NOTCH;
    let notches = (total / NOTCH).trunc();
    ui.data_mut(|data| data.insert_temp(id, total - notches * NOTCH));
    notches as i32
}

/// A thin horizontal slider whose handle appears on hover, for seeking and
/// volume. `value` is 0..=1.
pub fn thin_slider(
    ui: &mut Ui,
    palette: &Palette,
    id: egui::Id,
    label: &str,
    value: f32,
    width: f32,
    wheel_step: Option<f32>,
) -> SliderEvent {
    railed_slider(ui, palette, id, label, value, width, wheel_step, None)
}

/// [`thin_slider`] with a theme's colour for its rail.
#[allow(clippy::too_many_arguments)]
pub fn railed_slider(
    ui: &mut Ui,
    palette: &Palette,
    id: egui::Id,
    label: &str,
    value: f32,
    width: f32,
    wheel_step: Option<f32>,
    rail: Option<Color32>,
) -> SliderEvent {
    styled_railed_slider(
        ui, palette, id, label, value, width, wheel_step, rail, 4.0, None, None,
    )
}

/// [`railed_slider`] with explicit bar thickness and optional corner radius
/// (`None` rounds each end to half the bar thickness). `parts` are the anchors
/// of the rail and of its filled part, whose pictures are painted on them.
#[allow(clippy::too_many_arguments)]
pub fn styled_railed_slider(
    ui: &mut Ui,
    palette: &Palette,
    id: egui::Id,
    label: &str,
    value: f32,
    width: f32,
    wheel_step: Option<f32>,
    rail: Option<Color32>,
    thickness: f32,
    corner_radius: Option<f32>,
    parts: Option<[&str; 2]>,
) -> SliderEvent {
    let thickness = thickness.clamp(1.0, 24.0);
    let corner = corner_radius
        .unwrap_or(thickness / 2.0)
        .clamp(0.0, thickness / 2.0);
    let (_, rect) = ui.allocate_space(vec2(width, thickness.max(16.0)));
    let response = ui.interact(rect, id, Sense::click_and_drag());
    let dragging_value = ui.data(|data| data.get_temp::<f32>(id));
    let pointer_value = response
        .interact_pointer_pos()
        .map(|pos| ((pos.x - rect.left()) / rect.width()).clamp(0.0, 1.0));
    let mut event = SliderEvent::None;
    // Preview on press, before egui's click-or-drag movement threshold.
    if (response.is_pointer_button_down_on() || response.drag_started() || response.dragged())
        && let Some(v) = pointer_value
    {
        ui.data_mut(|data| data.insert_temp(id, v));
        event = SliderEvent::Dragging(v);
    }
    if response.drag_stopped() {
        let v = dragging_value.or(pointer_value).unwrap_or(value);
        ui.data_mut(|data| data.remove::<f32>(id));
        event = SliderEvent::Committed(v);
    } else if response.clicked()
        && let Some(v) = pointer_value
    {
        ui.data_mut(|data| data.remove::<f32>(id));
        event = SliderEvent::Committed(v);
    }
    if let Some(step) = wheel_step
        && response.enabled()
    {
        let notches = wheel_notches(ui, &response);
        if notches != 0 {
            event = SliderEvent::Committed((value + step * notches as f32).clamp(0.0, 1.0));
        }
    }
    let step = wheel_step.unwrap_or(0.01);
    let focused = response.has_focus();
    if focused {
        ui.memory_mut(|memory| {
            memory.set_focus_lock_filter(
                response.id,
                egui::EventFilter {
                    horizontal_arrows: true,
                    ..Default::default()
                },
            )
        });
    }
    if response.enabled() {
        ui.input(|input| {
            use egui::accesskit::{Action, ActionData};
            let mut change = input.num_accesskit_action_requests(response.id, Action::Increment)
                as i32
                - input.num_accesskit_action_requests(response.id, Action::Decrement) as i32;
            if focused {
                change += input.num_presses(egui::Key::ArrowRight) as i32
                    - input.num_presses(egui::Key::ArrowLeft) as i32;
            }
            if change != 0 {
                event = SliderEvent::Committed((value + change as f32 * step).clamp(0.0, 1.0));
            }
            for request in input.accesskit_action_requests(response.id, Action::SetValue) {
                if let Some(ActionData::NumericValue(value)) = request.data
                    && value.is_finite()
                {
                    event = SliderEvent::Committed((value / 100.0).clamp(0.0, 1.0) as f32);
                }
            }
        });
    }
    let shown = match &event {
        SliderEvent::Dragging(v) => *v,
        SliderEvent::Committed(v) => *v,
        SliderEvent::None => dragging_value.unwrap_or(value),
    };
    response
        .widget_info(|| egui::WidgetInfo::slider(ui.is_enabled(), f64::from(shown) * 100.0, label));
    ui.ctx().accesskit_node_builder(response.id, |node| {
        use egui::accesskit::Action;
        node.set_min_numeric_value(0.0);
        node.set_max_numeric_value(100.0);
        node.set_numeric_value_step(f64::from(step) * 100.0);
        node.add_action(Action::SetValue);
        if shown > 0.0 {
            node.add_action(Action::Decrement);
        }
        if shown < 1.0 {
            node.add_action(Action::Increment);
        }
    });
    if ui.is_rect_visible(rect) {
        let active = response.hovered()
            || response.has_focus()
            || response.dragged()
            || dragging_value.is_some();
        let bar = Rect::from_center_size(rect.center(), vec2(rect.width(), thickness));
        // TIDAL desktop: a #404040 rail on its #1e1e1e bar.
        let track_color = if palette.tidal_dark() {
            Color32::from_gray(0x40)
        } else if palette.dark {
            Color32::from_white_alpha(38)
        } else {
            Color32::from_black_alpha(40)
        };
        let paint = |part: usize, at: Rect, color: Color32| {
            let key = parts.map(|keys| keys[part]);
            let ground = key.and_then(super::plugin_dom::picture_ground);
            ui.painter()
                .rect_filled(at, corner, ground.unwrap_or(color));
            if let Some(key) = key.filter(|_| at.is_positive()) {
                super::plugin_dom::paint_host_layers_rounded(ui, key, at, Some(corner.into()));
            }
        };
        paint(0, bar, rail.unwrap_or(track_color));
        let filled = Rect::from_min_max(
            bar.min,
            pos2(bar.left() + bar.width() * shown.clamp(0.0, 1.0), bar.max.y),
        );
        // TIDAL's knob fades in on hover (`opacity .15s`); the bar keeps its
        // thickness.
        let knob = crate::motion::progress(
            ui.ctx(),
            id.with("knob"),
            active,
            crate::motion::tidal::KNOB,
        );
        // TIDAL 2.49.0 desktop fills the played bar in pure white (#ffffff)
        // on dark mode; light and themed palettes use their accent (or Luna's
        // tinted override, which sets both `palette.text` and `palette.accent`).
        let fill_color = if palette.tidal_dark() {
            palette.text
        } else {
            palette.accent
        };
        paint(1, filled, fill_color);
        if knob > 0.0 {
            ui.painter().circle_filled(
                pos2(filled.right(), bar.center().y),
                6.0,
                palette.text.gamma_multiply(knob),
            );
        }
    }
    event
}

/// A tab-like chip row: returns the newly selected index, if any.
pub fn chips<T: PartialEq + Copy>(
    ui: &mut Ui,
    palette: &Palette,
    options: &[(T, &str)],
    current: T,
) -> Option<T> {
    let mut selected = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        for (value, label) in options {
            if theme::soft_button(ui, palette, None, label, *value == current).clicked() {
                selected = Some(*value);
            }
        }
    });
    selected
}

/// TIDAL's page tabs (Home's feeds, Purchases' Albums and Tracks): a 36-high
/// row of 14/22 medium labels 16 apart, the active one white over a 2-point
/// underline, the others grey, a hairline under the row. `salt` keeps the
/// tabs of two rows apart; the result is the tab clicked, if any.
pub fn underline_tabs(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    id_key: &str,
    labels: &[String],
    active: usize,
) -> Option<usize> {
    underline_tabs_named(ui, palette, locale, id_key, labels, active, &[])
}

/// Paints a horizontal gradient quad from `left` to `right` across `rect`.
pub(super) fn paint_horizontal_gradient(ui: &Ui, rect: Rect, left: Color32, right: Color32) {
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.left_top(), left);
    mesh.colored_vertex(rect.right_top(), right);
    mesh.colored_vertex(rect.right_bottom(), right);
    mesh.colored_vertex(rect.left_bottom(), left);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    ui.painter().add(mesh);
}

/// The page's colour where it is one all over, for a row to fade into.
/// `None` where a picture, a gradient or a plugin's layer shows.
fn page_colour(palette: &Palette) -> Option<Color32> {
    use crate::luna::dom_anchors::keys::MAIN;
    if super::plugin_dom::page_see_through() {
        return None;
    }
    let Some(theme) = crate::native_theme::active() else {
        return Some(palette.window);
    };
    let main = super::plugin_dom::surface(MAIN, theme.main_surface_fill());
    (main.a() == 255 && !super::plugin_dom::clears_fill(MAIN)).then_some(main)
}

/// Paints subtle edge fades and clickable `<` / `>` paging buttons over an
/// overflowing horizontal `ScrollArea`, whose content was painted from shape
/// `from` on. Returns the new target X offset when either arrow is clicked.
#[allow(clippy::too_many_arguments)]
pub(super) fn horizontal_scroll_arrows(
    ui: &mut Ui,
    from: egui::layers::ShapeIdx,
    palette: &Palette,
    prev_label: &str,
    next_label: &str,
    id_key: impl std::hash::Hash + std::fmt::Debug,
    row: Rect,
    offset: f32,
    max_offset: f32,
    fade_width: f32,
) -> Option<f32> {
    if max_offset <= 0.5 || row.width() <= 64.0 {
        return None;
    }
    let mut next_target = None;
    let fade = fade_width.min(row.width() * 0.35);
    let page = (row.width() * 0.75).max(200.0);
    let base_id = ui.id().with(id_key);
    let (before, after) = (offset > 0.5, offset < max_offset - 0.5);
    let page_colour = page_colour(palette);
    if page_colour.is_none() && (before || after) {
        let part = fade / row.width() * 100.0;
        let start = if before { part } else { 0.0 };
        let end = if after { 100.0 - part } else { 100.0 };
        let mask = format!(
            "linear-gradient(90deg, {} 0%, #000 {start:.2}%, #000 {end:.2}%, {} 100%)",
            if before { "transparent" } else { "#000" },
            if after { "transparent" } else { "#000" },
        );
        // With the shadows and lines round what is in the row.
        let around = row.expand2(vec2(0.0, 48.0));
        super::plugin_slots::apply_mask(ui.ctx(), ui.layer_id(), from.0, around, &mask);
    }
    for (left, visible) in [(true, before), (false, after)] {
        if !visible {
            continue;
        }
        let band = if left {
            Rect::from_min_size(row.min, vec2(fade, row.height()))
        } else {
            Rect::from_min_size(
                pos2(row.right() - fade, row.top()),
                vec2(fade + 2.0, row.height()),
            )
        };
        if let Some(page) = page_colour {
            let (from, to) = if left {
                (page, Color32::TRANSPARENT)
            } else {
                (Color32::TRANSPARENT, page)
            };
            paint_horizontal_gradient(ui, band, from, to);
        }
        let button = if left {
            Rect::from_min_size(row.min, vec2(32.0, row.height()))
        } else {
            Rect::from_min_size(
                pos2(row.right() - 32.0, row.top()),
                vec2(32.0, row.height()),
            )
        };
        // Sense drag as well as click so pressing on the arrow shields the
        // ScrollArea's background drag beneath it from stealing pointer motion.
        let response = ui
            .interact(
                button,
                base_id.with(("hscroll-arrow", left)),
                Sense::click_and_drag(),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let label = if left { prev_label } else { next_label };
        response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
        let pill = Rect::from_center_size(
            button.center(),
            vec2(28.0, (row.height() - 6.0).clamp(24.0, 32.0)),
        );
        let pill_radius = native_button_radius(8);
        if response.hovered() {
            ui.painter()
                .rect_filled(pill, pill_radius, palette.surface_hover);
        }
        theme::paint_icon(
            ui,
            if left {
                Icon::ChevronLeft
            } else {
                Icon::ChevronRight
            },
            button,
            20.0,
            palette.text,
        );
        theme::focus_ring(ui, &response);
        if response.clicked() {
            next_target = Some((offset + if left { -page } else { page }).clamp(0.0, max_offset));
        }
    }
    next_target
}

/// [`underline_tabs`] whose tabs are Home's vibe tabs, `names[i]` (TIDAL's
/// `static`, `editorial`, `uploads`) for `labels[i]`: each draws the words a
/// plugin wrote over it, keeps its room but paints nothing and takes no
/// click where a plugin made it invisible, takes no room where a plugin
/// took it away, and is reported where it is drawn.
pub fn underline_tabs_named(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    id_key: &str,
    labels: &[String],
    active: usize,
    names: &[&str],
) -> Option<usize> {
    use super::plugin_dom::Shown;
    use crate::luna::dom_anchors::keys;
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::hover());
    ui.painter().hline(
        rect.x_range(),
        rect.bottom() - 0.5,
        egui::Stroke::new(1.0, palette.hairline()),
    );
    let mut clicked = None;
    // A narrow window can leave the tabs wider than the row: wheel, drag,
    // middle-click autoscroll, and edge arrows all move them sideways (and the
    // selected tab is brought into view when it changes).
    let strip_id = ui.id().with((id_key, "strip"));
    let seen_id = strip_id.with("seen");
    let target_id = strip_id.with("target");
    let seen = ui.data(|data| data.get_temp::<usize>(seen_id));
    ui.data_mut(|data| data.insert_temp(seen_id, active));
    let mut selected_tab_x: Option<(f32, f32)> = None;
    let mut tabs_origin_x: f32 = 0.0;
    let painted = super::paint_list_end(ui);
    let output = ui
        .scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
            ui.style_mut().always_scroll_the_only_direction = true;
            let mut area = egui::ScrollArea::horizontal()
                .id_salt(strip_id)
                .auto_shrink([false, false])
                .scroll_source(egui::scroll_area::ScrollSource::ALL)
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden);
            if let Some(target) = ui.ctx().data_mut(|data| data.remove_temp::<f32>(target_id)) {
                area = area.horizontal_scroll_offset(target);
            }
            crate::autoscroll::show(ui, area, egui::Vec2b::new(true, false), |ui| {
                tabs_origin_x = ui.min_rect().left();
                ui.spacing_mut().item_spacing.x = 16.0;
                ui.horizontal(|ui| {
                    for (index, label) in labels.iter().enumerate() {
                        let selected = index == active;
                        let name = names.get(index).copied();
                        // The tab, then its button: either taken away takes
                        // the tab's room, either made invisible keeps it.
                        let shown = name.map_or(Shown::Drawn, |n| {
                            match (
                                super::plugin_dom::shown(&keys::vibe_tab(n)),
                                super::plugin_dom::shown(&keys::vibe_tab_button(n)),
                            ) {
                                (Shown::Gone, _) | (_, Shown::Gone) => Shown::Gone,
                                (Shown::Invisible, _) | (_, Shown::Invisible) => Shown::Invisible,
                                _ => Shown::Drawn,
                            }
                        });
                        if shown == Shown::Gone {
                            if let Some(n) = name {
                                super::plugin_dom::vibe_tab(n, label, None, selected);
                            }
                            continue;
                        }
                        let words = name.map_or(std::borrow::Cow::Borrowed(label.as_str()), |n| {
                            super::plugin_dom::text(&keys::vibe_tab_button(n), label)
                        });
                        // Laid out without a colour, so the one given when it
                        // is painted (grey unless chosen or hovered) applies.
                        let galley = ui.painter().layout_no_wrap(
                            words.into_owned(),
                            theme::medium(14.0),
                            Color32::PLACEHOLDER,
                        );
                        let width = galley.size().x;
                        let (hit, _) = ui.allocate_exact_size(vec2(width, 36.0), Sense::hover());
                        if let Some(n) = name {
                            super::plugin_dom::vibe_tab(n, label, Some(hit), selected);
                        }
                        if shown == Shown::Invisible {
                            continue;
                        }
                        let response =
                            ui.interact(hit, ui.id().with((id_key, index)), Sense::click());
                        response.widget_info(|| {
                            egui::WidgetInfo::selected(
                                egui::WidgetType::Button,
                                true,
                                selected,
                                label,
                            )
                        });
                        let color = if selected || response.hovered() {
                            palette.text
                        } else {
                            palette.secondary
                        };
                        let text_top = hit.top() + 4.0 + (22.0 - galley.size().y) / 2.0;
                        ui.painter()
                            .galley(pos2(hit.left(), text_top), galley, color);
                        if selected {
                            ui.painter().rect_filled(
                                Rect::from_min_max(
                                    pos2(hit.left(), hit.bottom() - 2.0),
                                    hit.right_bottom(),
                                ),
                                0.0,
                                palette.text,
                            );
                            selected_tab_x = Some((hit.left(), hit.right()));
                        }
                        if response.clicked() {
                            clicked = Some(index);
                        }
                    }
                });
            })
        })
        .inner;
    let viewport_w = output.inner_rect.width().max(1.0);
    let max_offset = (output.content_size.x - viewport_w).max(0.0);
    // Bring a newly selected tab into view horizontally without touching
    // any outer vertical page scroll area.
    if seen != Some(active)
        && let Some((tab_left, tab_right)) = selected_tab_x
    {
        let rel_left = (tab_left - tabs_origin_x).max(0.0);
        let rel_right = (tab_right - tabs_origin_x).max(rel_left);
        let cur = output.state.offset.x;
        let next = if rel_left < cur {
            Some(rel_left.clamp(0.0, max_offset))
        } else if rel_right > cur + viewport_w {
            Some((rel_right - viewport_w).clamp(0.0, max_offset))
        } else {
            None
        };
        if let Some(target) = next {
            ui.ctx()
                .data_mut(|data| data.insert_temp(target_id, target));
            ui.ctx().request_repaint();
        }
    }
    if let Some(target) = horizontal_scroll_arrows(
        ui,
        painted,
        palette,
        &gettext(locale, "Previous"),
        &gettext(locale, "Next"),
        strip_id,
        Rect::from_min_max(rect.min, pos2(rect.right(), rect.bottom() - 2.0)),
        output.state.offset.x,
        max_offset,
        52.0,
    ) {
        ui.ctx()
            .data_mut(|data| data.insert_temp(target_id, target));
        ui.ctx().request_repaint();
    }
    clicked
}

/// TIDAL's filter pill: 40 high, fully rounded, 16 either side of a
/// 14-point semibold label; white with #101010 text when chosen, white at
/// 8 % (15 % under the pointer) otherwise.
pub fn tidal_pill(ui: &mut Ui, label: &str, selected: bool) -> egui::Response {
    tidal_pill_lit(ui, label, selected, selected)
}

/// [`tidal_pill`] that is `selected` without being drawn as chosen unless
/// `lit`: TIDAL's search results leave their Top results pill grey while
/// it is the one shown, and light only a narrower filter.
pub fn tidal_pill_lit(ui: &mut Ui, label: &str, selected: bool, lit: bool) -> egui::Response {
    tidal_pill_as(ui, None, label, selected, lit)
}

/// [`tidal_pill_lit`] for a pill that is one of TIDAL's elements (`key`): a
/// theme's box for it replaces the pill's own fill, a fill the theme clears
/// stays clear, and its words take the theme's colour.
pub fn tidal_pill_as(
    ui: &mut Ui,
    key: Option<&str>,
    label: &str,
    selected: bool,
    lit: bool,
) -> egui::Response {
    let galley = ui.painter().layout_no_wrap(
        label.to_string(),
        theme::semibold(14.0),
        Color32::PLACEHOLDER,
    );
    let size = vec2(galley.size().x + 32.0, 40.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Button, ui.is_enabled(), selected, label)
    });
    // TIDAL's market pill: `background-color .1s`.
    let ctx = ui.ctx();
    let hover = crate::motion::progress(
        ctx,
        response.id.with("hover"),
        response.hovered(),
        crate::motion::tidal::PILL,
    );
    let chosen = crate::motion::progress(
        ctx,
        response.id.with("selected"),
        lit,
        crate::motion::tidal::PILL,
    );
    let (fill, text) = pill_colors(ui.visuals().dark_mode, hover, chosen);
    let pill_radius = native_button_radius(20);
    let look = match key.filter(|key| super::plugin_dom::anchor_look(key).is_some()) {
        Some(key) => super::plugin_dom::paint_part(ui, key, rect, pill_radius, fill),
        None => {
            ui.painter().rect_filled(rect, pill_radius, fill);
            None
        }
    };
    let text = look.as_ref().and_then(|l| l.words()).unwrap_or(text);
    ui.painter().galley(
        pos2(rect.left() + 16.0, rect.center().y - galley.size().y / 2.0),
        galley,
        text,
    );
    theme::focus_ring(ui, &response);
    response
}

/// Button/pill corner radius respecting an active `NativeTheme`
/// (`CornerStyle::Sharp` -> `CornerRadius::ZERO`).
fn native_button_radius(fallback: u8) -> CornerRadius {
    crate::native_theme::active().map_or(CornerRadius::same(fallback), |nt| {
        if nt.corners.button <= 0.5 {
            CornerRadius::ZERO
        } else {
            CornerRadius::same(nt.corners.button.clamp(0.0, f32::from(fallback)).round() as u8)
        }
    })
}

/// A pill's fill and label colour. Dark: a white tint with white text, white
/// with near-black text when chosen. Light mirrors it (a dark tint with
/// near-black text, near-black with white text when chosen); the dark colours
/// on a light page left the labels white on near-white.
pub(crate) fn pill_colors(dark: bool, hover: f32, chosen: f32) -> (Color32, Color32) {
    let ink = Color32::from_rgb(0x10, 0x10, 0x10);
    let (rest, strong, on_rest, on_strong) = if dark {
        (
            crate::motion::blend(
                Color32::from_white_alpha(20),
                Color32::from_white_alpha(38),
                hover,
            ),
            Color32::WHITE,
            Color32::WHITE,
            ink,
        )
    } else {
        (
            crate::motion::blend(
                Color32::from_black_alpha(14),
                Color32::from_black_alpha(28),
                hover,
            ),
            ink,
            ink,
            Color32::WHITE,
        )
    };
    (
        crate::motion::blend(rest, strong, chosen),
        crate::motion::blend(on_rest, on_strong, chosen),
    )
}

/// A text input with the native clipboard actions and a selection-aware menu.
pub fn text_edit(ui: &mut Ui, locale: Locale, edit: egui::TextEdit<'_>) -> egui::Response {
    let mut output = edit.show(ui);
    let response = &output.response;
    let selection_id = response.id.with("edit-menu-selection");
    // egui moves the caret on any mouse-button press and clears a selection
    // when a popup takes focus. Keep the field's previous selection while its
    // edit menu is opening or open.
    let keep_selection = response.context_menu_opened()
        || response.secondary_clicked()
        || (response.contains_pointer()
            && ui.input(|input| input.pointer.button_pressed(egui::PointerButton::Secondary)));
    if keep_selection {
        if let Some(range) = ui.data(|data| data.get_temp::<egui::text::CCursorRange>(selection_id))
        {
            output.state.cursor.set_char_range(Some(range));
            output.state.clone().store(ui.ctx(), response.id);
        }
    } else if let Some(range) = output.state.cursor.char_range() {
        ui.data_mut(|data| data.insert_temp(selection_id, range));
    }
    let selected = output
        .state
        .cursor
        .char_range()
        .is_some_and(|range| !range.is_empty());
    response.context_menu(|ui| {
        for (label, enabled, command) in [
            (
                gettext(locale, "Cut"),
                selected,
                egui::ViewportCommand::RequestCut,
            ),
            (
                gettext(locale, "Copy"),
                selected,
                egui::ViewportCommand::RequestCopy,
            ),
            (
                gettext(locale, "Paste"),
                true,
                egui::ViewportCommand::RequestPaste,
            ),
        ] {
            if ui
                .add_enabled(enabled, egui::Button::new(label.as_ref()))
                .clicked()
            {
                // Menu clicks take focus. Restore this field before the native
                // integration delivers the clipboard event on the next frame.
                response.request_focus();
                ui.ctx().send_viewport_cmd(command);
                ui.close();
            }
        }
        ui.separator();
        if ui.button(gettext(locale, "Select all").as_ref()).clicked() {
            let end = output.galley.job.text.chars().count();
            output
                .state
                .cursor
                .set_char_range(Some(egui::text::CCursorRange::two(
                    egui::text::CCursor::new(0),
                    egui::text::CCursor::new(end),
                )));
            output.state.clone().store(ui.ctx(), response.id);
            response.request_focus();
            ui.close();
        }
    });
    output.response.response
}

/// Whose look a search field takes under a theme.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchLook {
    /// TIDAL's header pill, whole ([`header_search_field`]).
    Header,
    /// The header pill's fill, corners and words: a field TIDAL has no
    /// equivalent of (Settings' search).
    Pill,
    /// A TIDAL field of its own, its box and its input anchors: the look a
    /// theme gives them, else the native one (a theme that leaves the field
    /// alone leaves it native, as in TIDAL).
    Own(&'static str, &'static str),
}

/// The playlist picker's filter: TIDAL's playlist chooser's search field.
pub const CHOOSER_SEARCH: SearchLook = SearchLook::Own(
    crate::luna::dom_anchors::keys::CHOOSER_SEARCH_FIELD,
    crate::luna::dom_anchors::keys::CHOOSER_SEARCH_INPUT,
);

/// The Plugins page's search: TidaLuna's store search field.
pub const STORE_SEARCH: SearchLook = SearchLook::Own(
    crate::luna::dom_anchors::keys::STORE_SEARCH_FIELD,
    crate::luna::dom_anchors::keys::STORE_SEARCH_INPUT,
);

/// A text field with a leading search icon.
pub fn search_field(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    id: egui::Id,
    text: &mut String,
    hint: &str,
    width: f32,
) -> egui::Response {
    search_field_in(ui, palette, locale, id, text, hint, width, SearchLook::Pill)
}

/// [`search_field`] with the look of the TIDAL field it stands for.
#[allow(clippy::too_many_arguments)]
pub fn search_field_as(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    id: egui::Id,
    text: &mut String,
    hint: &str,
    width: f32,
    look: SearchLook,
) -> egui::Response {
    search_field_in(ui, palette, locale, id, text, hint, width, look)
}

/// The fill, corners and words' colour a field of `look` takes under a
/// theme (`None` each where the theme gives none), and whether the theme
/// paints a box of its own for it.
pub fn search_field_style(
    palette: &Palette,
    look: SearchLook,
) -> Option<super::plugin_dom::NavStyle> {
    if !super::plugin_dom::on() {
        return None;
    }
    match look {
        SearchLook::Header | SearchLook::Pill => super::plugin_dom::search_style(palette),
        SearchLook::Own(field, input) => {
            let boxed = super::plugin_dom::anchor_look(field);
            let typed = super::plugin_dom::anchor_look(input);
            let style = super::plugin_dom::NavStyle {
                fill: boxed.as_ref().and_then(|l| l.fill),
                radius: boxed
                    .as_ref()
                    .and_then(|l| l.corners)
                    .map(|c| f32::from(c.nw)),
                color: typed
                    .as_ref()
                    .and_then(|l| l.words())
                    .or_else(|| boxed.as_ref().and_then(|l| l.words()))
                    .map(|ink| {
                        let under = boxed
                            .as_ref()
                            .and_then(|l| l.fill)
                            .filter(|f| f.a() > 0)
                            .unwrap_or_else(|| palette.chip());
                        super::plugin_dom::readable_over(ink, under, palette.window)
                    }),
                ..Default::default()
            };
            (style != super::plugin_dom::NavStyle::default()
                || boxed.is_some_and(|l| l.paints_box()))
            .then_some(style)
        }
    }
}

/// The top bar's search: [`search_field`] painted with the whole look a
/// theme gives TIDAL's header search pill (`div._searchField_b2eb7f7` in
/// its popover wrapper): its shadow, gradients, borders and glow round
/// the fill, which the other search fields do not take.
pub fn header_search_field(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    id: egui::Id,
    text: &mut String,
    hint: &str,
    width: f32,
) -> egui::Response {
    search_field_in(
        ui,
        palette,
        locale,
        id,
        text,
        hint,
        width,
        SearchLook::Header,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn search_field_in(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    id: egui::Id,
    text: &mut String,
    hint: &str,
    width: f32,
    look: SearchLook,
) -> egui::Response {
    // TIDAL's search: a 36-point frosted pill, the glyph centred 18 in,
    // text from 44, a .55 white placeholder.
    let height = 36.0;
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    // The pill, not the text box inside it: what a dropdown aligns to.
    ui.data_mut(|data| data.insert_temp(search_pill_id(id), rect));
    let has_focus = ui.memory(|memory| memory.has_focus(id));
    // A theme's rules for the pill (fill, corners, the typed text's colour).
    let native = crate::native_theme::active();
    let themed = if native.is_some() {
        None
    } else {
        search_field_style(palette, look)
    };
    // The theme's own box for the header search field (resolved against the topbar).
    let own = (look == SearchLook::Header)
        .then(|| super::theme_boxes::of(crate::luna::dom_anchors::keys::SEARCH_FIELD))
        .flatten();
    let corner = if let Some(corners) = own.as_ref().and_then(|b| b.corners) {
        f32::from(corners.nw).min(height / 2.0)
    } else if let Some(nt) = native.as_deref() {
        if nt.corners.button <= 0.5 {
            0.0
        } else if nt.corners.button < 10.0 {
            nt.corners.button.clamp(0.0, height / 2.0)
        } else {
            height / 2.0
        }
    } else {
        themed
            .and_then(|s| s.radius)
            .map_or(height / 2.0, |r| r.clamp(0.0, height / 2.0))
    };
    // A fill the theme clears stays clear, as TIDAL's field does.
    let fill = themed
        .and_then(|s| s.fill)
        .unwrap_or_else(|| palette.chip());
    if let Some(own) = &own {
        let corners = CornerRadius::same(corner.round() as u8);
        let fill = own.fill.unwrap_or(fill);
        let key = crate::luna::dom_anchors::keys::SEARCH_FIELD;
        super::plugin_dom::paint_look_with_fill(ui, key, own, rect, corners, fill);
    } else if let Some(nt) = native.as_deref() {
        let corners = CornerRadius::same(corner.round() as u8);
        ui.painter().rect_filled(rect, corners, fill);
        if let Some(stroke) = crate::native_theme::paint::region_stroke(nt) {
            ui.painter()
                .rect_stroke(rect, corners, stroke, egui::StrokeKind::Inside);
        }
    } else {
        match look {
            SearchLook::Header => super::plugin_dom::paint_search_pill(ui, rect, corner, fill),
            SearchLook::Pill => {
                ui.painter().rect_filled(rect, corner, fill);
            }
            SearchLook::Own(field, input) => {
                let corners = egui::CornerRadius::same(corner.round() as u8);
                match super::plugin_dom::anchor_look(field) {
                    // The theme's whole box, over the native fill where it
                    // gives none.
                    Some(own) => super::plugin_dom::paint_look_with_fill(
                        ui,
                        field,
                        &own,
                        rect,
                        corners,
                        own.fill.unwrap_or(fill),
                    ),
                    None => {
                        ui.painter().rect_filled(rect, corners, fill);
                    }
                }
                if super::plugin_dom::anchor_look(input).is_some_and(|l| l.paints_box()) {
                    super::plugin_dom::paint_anchor_box(ui, input, rect, corners);
                }
            }
        }
    }
    let input = match look {
        SearchLook::Header => Some(crate::luna::dom_anchors::keys::SEARCH_INPUT),
        SearchLook::Own(_, input) => Some(input),
        SearchLook::Pill => None,
    };
    if let Some(input_key) = input {
        super::plugin_dom::note_focus_widget(id, input_key, true);
    }
    let palette = if look == SearchLook::Header {
        super::theme_boxes::field_words(palette)
    } else {
        *palette
    };
    let palette = &Palette {
        text: themed.and_then(|s| s.color).unwrap_or(palette.text),
        secondary: themed.and_then(|s| s.color).unwrap_or(palette.secondary),
        ..palette
    };
    // TIDAL desktop rings the field in solid white while it has focus, unless
    // a theme draws its own border or box-shadow around the field.
    let look_has_frame = |l: &super::plugin_dom::AnchorLook| {
        l.sides.is_some()
            || l.sides_styled
                .as_ref()
                .is_some_and(|s| s.has_visible_side())
            || l.border_image.is_some()
            || l.has_outer_shadow()
            || l.has_inset_shadow()
    };
    let themed_focus_frame = own.as_deref().is_some_and(look_has_frame)
        || (super::plugin_dom::on() && {
            let has_frame = |k: &str| {
                super::plugin_dom::anchor_look(k)
                    .as_deref()
                    .is_some_and(look_has_frame)
            };
            match look {
                SearchLook::Header => {
                    has_frame(crate::luna::dom_anchors::keys::SEARCH)
                        || has_frame(crate::luna::dom_anchors::keys::SEARCH_FIELD)
                        || has_frame(crate::luna::dom_anchors::keys::SEARCH_INPUT)
                }
                SearchLook::Own(field, inp) => has_frame(field) || has_frame(inp),
                SearchLook::Pill => false,
            }
        });
    if has_focus && !themed_focus_frame {
        ui.painter().rect_stroke(
            rect,
            corner,
            Stroke::new(1.0, palette.text),
            egui::StrokeKind::Inside,
        );
    }
    let icon_rect =
        Rect::from_center_size(pos2(rect.left() + 18.0, rect.center().y), Vec2::splat(14.0));
    let icon_key = match look {
        SearchLook::Header => Some(crate::luna::dom_anchors::keys::SEARCH_ICON),
        SearchLook::Own(field, _) => Some(field),
        SearchLook::Pill => None,
    };
    if let Some(k) = icon_key {
        super::plugin_dom::paint_themed_icon(
            ui,
            k,
            Icon::Search,
            icon_rect,
            14.0,
            palette.secondary,
        );
    } else {
        Icon::Search
            .image(palette.secondary, 14.0)
            .paint_at(ui, icon_rect);
    }
    let field_rect = Rect::from_min_max(
        pos2(rect.left() + 44.0, rect.top() + 1.0),
        pos2(rect.right() - 36.0, rect.bottom() - 1.0),
    );
    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(field_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    child.visuals_mut().override_text_color = Some(palette.text);
    child.visuals_mut().weak_text_color = Some(palette.secondary);
    // The text box is TIDAL's `input`: one a plugin hid shows no words and
    // takes no typing, the pill round it stays.
    if input.is_some_and(|key| super::plugin_dom::shown(key) != super::plugin_dom::Shown::Drawn) {
        child.set_invisible();
    }
    // Its placeholder too: the words a plugin wrote there (a translation
    // plugin's) show instead of the app's own, as in TIDAL.
    let written = input.and_then(|key| super::plugin_dom::attr(key, "placeholder"));
    let hint = written.as_deref().unwrap_or(hint);
    // A right-to-left query is shown in reading order. The glyphs stay in
    // the buffer's order, flagged by direction, so the caret follows them.
    let text_color = palette.text;
    let mut layouter = |ui: &egui::Ui, buffer: &dyn egui::TextBuffer, _wrap_width: f32| {
        let mut galley = ui
            .painter()
            .layout_job(egui::text::LayoutJob::simple_singleline(
                buffer.as_str().to_owned(),
                theme::regular(14.0),
                text_color,
            ));
        crate::bidi::reorder(&mut galley);
        galley
    };
    let response = text_edit(
        &mut child,
        locale,
        egui::TextEdit::singleline(text)
            .id(id)
            .hint_text(egui::RichText::new(hint).color(palette.secondary))
            .font(theme::regular(14.0))
            .text_color(palette.text)
            .frame(egui::Frame::NONE)
            .desired_width(field_rect.width())
            .vertical_align(Align::Center)
            .layouter(&mut layouter),
    );
    ui.ctx()
        .accesskit_node_builder(response.id, |node| node.set_label(hint));
    if !text.is_empty() {
        // The box must fit what `theme::icon_button` allocates around the
        // glyph; a smaller child makes egui clamp its centered layout to
        // the child's top edge, dropping the glyph below the midline.
        let clear_size = 15.0;
        let clear_rect = Rect::from_center_size(
            pos2(rect.right() - 17.0, rect.center().y),
            Vec2::splat(clear_size + theme::ICON_BUTTON_PAD),
        );
        let mut clear = ui.new_child(
            UiBuilder::new()
                .max_rect(clear_rect)
                .layout(Layout::centered_and_justified(egui::Direction::LeftToRight)),
        );
        if theme::icon_button(
            &mut clear,
            Icon::X,
            clear_size,
            palette.secondary,
            palette.text,
            &gettext(locale, "Clear"),
        )
        .clicked()
        {
            text.clear();
            ui.memory_mut(|memory| memory.request_focus(id));
        }
    }
    response
}

fn search_pill_id(id: egui::Id) -> egui::Id {
    id.with("search-pill")
}

/// The rectangle of the pill `search_field` last drew for `id`.
pub fn search_pill(ctx: &egui::Context, id: egui::Id) -> Option<Rect> {
    ctx.data(|data| data.get_temp(search_pill_id(id)))
}

/// A toggle drawn as TIDAL desktop's switch: 42 x 26 with an 18-point knob
/// in the page's colour (black in Dark), on a light track when on and a
/// #313038 one when off.
pub fn switch(ui: &mut Ui, palette: &Palette, label: &str, on: &mut bool) -> egui::Response {
    let size = vec2(42.0, 26.0);
    let (rect, mut response) = ui.allocate_exact_size(size, Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    let switch_key = super::plugin_dom::current_settings_switch_key();
    if let Some(key) = &switch_key {
        super::plugin_dom::note_focus_widget(response.id, key, false);
    }
    if ui.is_rect_visible(rect) {
        let t = ui.ctx().animate_bool(response.id, *on);
        let on_fill = if palette.dark {
            Color32::from_rgb(228, 228, 231)
        } else {
            palette.text
        };
        let off_fill = if palette.tidal_dark() {
            Color32::from_rgb(49, 48, 56)
        } else {
            palette.surface_active
        };
        let fill = egui::lerp(egui::Rgba::from(off_fill)..=egui::Rgba::from(on_fill), t);
        let base_fill = if ui.is_enabled() {
            Color32::from(fill)
        } else {
            Color32::from(fill).gamma_multiply(0.4)
        };
        let pill_corners = CornerRadius::same((rect.height() / 2.0).round() as u8);
        let mut knob_color = palette.window;
        if let Some(key) = &switch_key
            && let Some(look) = super::plugin_dom::anchor_look(key)
            && look.paints_box()
        {
            let fill = look.fill.filter(|c| c.a() > 0).unwrap_or(base_fill);
            super::plugin_dom::paint_look_with_fill(ui, key, &look, rect, pill_corners, fill);
            if let Some(c) = look.icon.or(look.text).filter(|c| c.a() > 0) {
                knob_color = c;
            }
        } else {
            ui.painter()
                .rect_filled(rect, rect.height() / 2.0, base_fill);
        }
        let knob_x = egui::lerp(rect.left() + 12.0..=rect.right() - 13.0, t);
        ui.painter()
            .circle_filled(pos2(knob_x, rect.center().y), 9.0, knob_color);
    }
    let noted = super::plugin_dom::rect(rect);
    let state = *on;
    note_settings(|s| {
        s.control(
            crate::luna::dom_anchors::SettingsControlKind::Switch(state),
            noted,
        );
    });
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, ui.is_enabled(), *on, label)
    });
    theme::focus_ring(ui, &response);
    response
}

/// The width a settings row keeps for its control: switches, fields and
/// buttons fit in it.
const SETTING_CONTROL_WIDTH: f32 = 260.0;

/// The narrowest a settings row's text may get beside its control before
/// the control moves below it.
const SETTING_TEXT_MIN_WIDTH: f32 = 140.0;

/// A labelled row in a settings section.
pub fn setting_row(
    ui: &mut Ui,
    palette: &Palette,
    label: &str,
    description: &str,
    control: impl FnOnce(&mut Ui),
) {
    setting_row_sized(ui, palette, label, description, 0.0, control);
}

/// A settings row whose control needs `control_width` points, such as a
/// row of choices. Its text wraps before a control wider than usual, and
/// in a window too narrow for both, any control goes on its own line below
/// the text. The width comes from the caller, not from the last frame, so
/// the layout never has to settle.
pub fn setting_row_sized(
    ui: &mut Ui,
    palette: &Palette,
    label: &str,
    description: &str,
    control_width: f32,
    control: impl FnOnce(&mut Ui),
) {
    let reserved = (control_width + 16.0).max(SETTING_CONTROL_WIDTH);
    setting_row_separator(ui, palette);
    // On the settings page the row is noted: the caller may have started
    // it with TIDAL's name for the setting.
    note_settings(|s| {
        if !s.open_row {
            s.row(None);
        }
    });
    let row_key = super::plugin_dom::current_settings_row_key();
    let top = ui.cursor().top();
    let base_description_color = palette.second_line();
    let (title_color, description_color) = if let Some(rk) = &row_key {
        let row_look = super::plugin_dom::anchor_look(rk);
        let row_ink = super::plugin_dom::look_text(rk, row_look.as_deref(), palette.text);
        let title_key = format!("{rk}:title");
        let title_look = super::plugin_dom::anchor_look(&title_key);
        let title_ink = super::plugin_dom::look_text(&title_key, title_look.as_deref(), row_ink);
        let desc_key = format!("{rk}:description");
        let desc_look = super::plugin_dom::anchor_look(&desc_key);
        let desc_ink =
            super::plugin_dom::look_text(&desc_key, desc_look.as_deref(), base_description_color);
        (title_ink, desc_ink)
    } else {
        (palette.text, base_description_color)
    };
    let text = |ui: &mut Ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        let title = theme::text(ui, label, theme::semibold(14.0), title_color).rect;
        let title = (label.to_string(), super::plugin_dom::rect(title));
        note_settings(|s| {
            if let Some(row) = s.open() {
                row.title = Some(title);
            }
        });
        if !description.is_empty() {
            let rect = ui
                .add(
                    egui::Label::new(
                        egui::RichText::new(description)
                            .font(theme::medium(12.0))
                            .color(description_color),
                    )
                    .wrap(),
                )
                .rect;
            let words = (description.to_string(), super::plugin_dom::rect(rect));
            note_settings(|s| {
                if let Some(row) = s.open() {
                    row.description = Some(words);
                }
            });
        }
    };
    if ui.available_width() - reserved < SETTING_TEXT_MIN_WIDTH {
        ui.vertical(|ui| {
            text(ui);
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), control);
            });
        });
    } else {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                // A frame can arrive before the window has its size (a
                // fullscreen request on Wayland answers a frame late), so
                // never go negative.
                ui.set_width((ui.available_width() - reserved).max(0.0));
                text(ui);
            });
            ui.with_layout(Layout::right_to_left(Align::Center), control);
        });
    }
    end_setting_row_note(ui, top);
}

/// Notes the settings row drawn from `top` down to here: its box is the
/// card's inside width with the padding round the row, between the lines.
pub(crate) fn end_setting_row_note(ui: &Ui, top: f32) {
    if !super::plugin_dom::on() {
        return;
    }
    let inner = ui.max_rect();
    let bottom = ui.min_rect().bottom();
    let rect = Rect::from_min_max(
        pos2(
            inner.left() - SETTING_CARD_MARGIN_X,
            top - SETTING_ROW_PADDING,
        ),
        pos2(
            inner.right() + SETTING_CARD_MARGIN_X,
            bottom + SETTING_ROW_PADDING,
        ),
    );
    let noted = super::plugin_dom::rect(rect);
    note_settings(|s| {
        if let Some(row) = s.open() {
            row.rect = noted;
        }
        s.open_row = false;
    });
}

/// A button with `label` drawn in `rect`, its words in `words`: noted as a
/// control of the settings row being drawn, if any.
pub(crate) fn note_settings_button(rect: Rect, words: Rect, label: &str, primary: bool) {
    if !super::plugin_dom::on() {
        return;
    }
    let (rect, words) = (
        super::plugin_dom::rect(rect),
        super::plugin_dom::rect(words),
    );
    note_settings(|s| {
        if let Some(row) = s.open() {
            row.controls
                .push(crate::luna::dom_anchors::SettingsControl {
                    kind: crate::luna::dom_anchors::SettingsControlKind::Button(primary),
                    rect,
                    glyph: None,
                    words: Some((label.to_string(), words)),
                });
        }
    });
}

/// Notes something about the settings page drawn this frame (nothing on
/// another page, or while Luna is off).
pub(crate) fn note_settings(f: impl FnOnce(&mut crate::luna::dom_anchors::SettingsPage)) {
    super::plugin_dom::note(|frame| {
        if let Some(s) = frame.settings() {
            f(s);
        }
    });
}

/// TIDAL: settings rows sit in a bordered card, 16 above and below each,
/// with a hairline between them; title 14/20 w600, description 12/18 w500
/// #afafb6. Draws that hairline before every row of a card but its first.
pub fn setting_row_separator(ui: &mut Ui, palette: &Palette) {
    // The rows drawn into this card so far in this pass.
    let count_id = ui.id().with("setting-row-count");
    let pass = ui.ctx().cumulative_pass_nr();
    let index = ui
        .data(|data| data.get_temp::<(u64, u32)>(count_id))
        .filter(|(seen, _)| *seen == pass)
        .map_or(0, |(_, count)| count);
    ui.data_mut(|data| data.insert_temp(count_id, (pass, index + 1)));
    if index > 0 {
        ui.add_space(SETTING_ROW_PADDING);
        let y = ui.cursor().top();
        // TIDAL's line stops where the rows' text does, inside the card.
        let rect = ui.max_rect();
        ui.painter().hline(
            rect.x_range(),
            y,
            Stroke::new(1.0, setting_card_line(palette)),
        );
        ui.add_space(1.0 + SETTING_ROW_PADDING);
    }
}

/// Starts a settings card: its next row is its first, with no hairline.
pub fn start_setting_card(ui: &mut Ui) {
    let pass = ui.ctx().cumulative_pass_nr();
    let count_id = ui.id().with("setting-row-count");
    ui.data_mut(|data| data.insert_temp(count_id, (pass, 0u32)));
}

/// TIDAL desktop's settings dropdown: a 32-point #18181a box with
/// 8-point corners and no border. Applies to the combo boxes drawn after it
/// in `ui`; pair it with [`combo_chevron`].
pub fn tidal_combo_style(ui: &mut Ui, palette: &Palette) {
    let themed_bg = super::plugin_dom::next_settings_select_painted();
    let native_fill = if palette.tidal_dark() {
        Color32::from_rgb(24, 24, 26)
    } else {
        palette.surface
    };
    let fill = if themed_bg.is_some() {
        Color32::TRANSPARENT
    } else {
        native_fill
    };
    let surface = themed_bg.unwrap_or(native_fill);
    let hover = if themed_bg.is_some() {
        let on_dark = menu_surface_is_dark(super::plugin_dom::opaque_over(surface, palette.panel));
        if on_dark {
            Color32::from_white_alpha(20)
        } else {
            Color32::from_black_alpha(16)
        }
    } else if palette.tidal_dark() {
        Color32::from_rgb(36, 36, 39)
    } else {
        palette.surface_active
    };
    let fg = super::plugin_dom::readable_over(palette.text, surface, palette.panel);
    let native = crate::native_theme::active();
    let corner_radius = native.as_deref().map_or(CornerRadius::same(8), |nt| {
        CornerRadius::same(nt.corners.button.clamp(0.0, 255.0).round() as u8)
    });
    let border_stroke = native
        .as_deref()
        .and_then(crate::native_theme::paint::region_stroke)
        .unwrap_or(Stroke::NONE);
    let style = ui.style_mut();
    style.spacing.interact_size.y = 32.0;
    style.spacing.button_padding = vec2(12.0, 7.0);
    style.visuals.override_text_color = Some(fg);
    let widgets = &mut style.visuals.widgets;
    for (look, fill) in [
        (&mut widgets.inactive, fill),
        (&mut widgets.hovered, hover),
        (&mut widgets.active, hover),
        (&mut widgets.open, hover),
    ] {
        look.weak_bg_fill = fill;
        look.bg_stroke = border_stroke;
        look.fg_stroke = Stroke::new(1.0, fg);
        look.corner_radius = corner_radius;
        look.expansion = 0.0;
    }
}

/// TIDAL's chevron at the right of a dropdown, pointing up while it is
/// open (egui's `ComboBox::icon`).
pub fn combo_chevron(ui: &Ui, rect: Rect, visuals: &egui::style::WidgetVisuals, open: bool) {
    let icon = if open {
        Icon::ChevronUp
    } else {
        Icon::ChevronDown
    };
    let glyph = Rect::from_center_size(rect.center(), Vec2::splat(14.0));
    let noted = super::plugin_dom::rect(glyph);
    note_settings(|s| s.chevron(noted));
    theme::paint_icon(ui, icon, glyph, 14.0, visuals.fg_stroke.color);
}

/// A settings card's fill: TIDAL desktop's #0e0e10 under its rows in Dark,
/// white panel in Light, transparent under custom Luna themes so their
/// backdrop shows through.
pub fn setting_card_fill(palette: &Palette) -> Color32 {
    if let Some(nt) = crate::native_theme::active() {
        let reg = &nt.regions.page_cards;
        return if reg.has_fill || reg.has_glass() {
            reg.fill
        } else {
            nt.palette.panel
        };
    }
    if palette.tidal_dark() {
        Color32::from_rgb(14, 14, 16)
    } else if super::plugin_dom::light_look(palette) {
        palette.panel
    } else {
        Color32::TRANSPARENT
    }
}

/// A settings card's padding beside its rows (TIDAL desktop's 16).
pub const SETTING_CARD_MARGIN_X: f32 = 16.0;
/// The space above and below each settings row inside its card.
pub const SETTING_ROW_PADDING: f32 = 16.0;

/// The border of a settings card and the lines between its rows: TIDAL's
/// #18181b on black.
pub fn setting_card_line(palette: &Palette) -> Color32 {
    if let Some(nt) = crate::native_theme::active() {
        return crate::native_theme::paint::region_stroke(&nt)
            .map_or(nt.palette.outline, |s| s.color);
    }
    if palette.dark {
        Color32::from_rgb(24, 24, 27)
    } else {
        palette.outline
    }
}

/// A labelled text field: the caption sits above the box.
pub fn labeled_field(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    label: &str,
    value: &mut String,
    hint: &str,
    masked: bool,
) -> egui::Response {
    let response = ui
        .vertical(|ui| {
            theme::text(ui, label, theme::medium(13.0), palette.text);
            ui.add_space(6.0);
            Frame::new()
                .fill(palette.surface)
                .corner_radius(native_button_radius(8))
                .inner_margin(Margin::symmetric(12, 10))
                .show(ui, |ui| {
                    text_edit(
                        ui,
                        locale,
                        egui::TextEdit::singleline(value)
                            .hint_text(egui::RichText::new(hint).color(palette.dim))
                            .font(theme::regular(14.0))
                            .password(masked)
                            .frame(egui::Frame::NONE)
                            .desired_width(ui.available_width()),
                    )
                })
                .inner
        })
        .inner;
    ui.ctx()
        .accesskit_node_builder(response.id, |node| node.set_label(label));
    response
}

/// Host, port, username, and password in two columns.
pub fn proxy_manual_form(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    host: &mut String,
    port: &mut String,
    username: &mut String,
    password: &mut String,
) -> bool {
    let mut changed = false;
    let mut address_changed = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        let half = ((ui.available_width() - 12.0) / 2.0).max(80.0);
        ui.vertical(|ui| {
            ui.set_width(half);
            if labeled_field(
                ui,
                palette,
                locale,
                &gettext(locale, "Host"),
                host,
                "127.0.0.1",
                false,
            )
            .changed()
            {
                changed = true;
                address_changed = true;
            }
        });
        ui.vertical(|ui| {
            ui.set_width(half);
            if labeled_field(
                ui,
                palette,
                locale,
                &gettext(locale, "Port"),
                port,
                "1080",
                false,
            )
            .changed()
            {
                changed = true;
                address_changed = true;
            }
        });
    });
    ui.add_space(10.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        let half = ((ui.available_width() - 12.0) / 2.0).max(80.0);
        ui.vertical(|ui| {
            ui.set_width(half);
            let label = gettext(locale, "Username");
            if labeled_field(ui, palette, locale, &label, username, &label, false).changed() {
                changed = true;
                address_changed = true;
            }
        });
        ui.vertical(|ui| {
            ui.set_width(half);
            if address_changed {
                password.clear();
            }
            let label = gettext(locale, "Password");
            if labeled_field(ui, palette, locale, &label, password, &label, true).changed() {
                changed = true;
            }
        });
    });
    changed
}

pub fn proxy_scope_note(
    ui: &mut Ui,
    palette: &Palette,
    locale: Locale,
    mode: crate::settings::ProxyMode,
) {
    let note = match mode {
        crate::settings::ProxyMode::Http => gettext(
            locale,
            "Proxy login applies to Web requests. Local playback uses this proxy only without a login.",
        ),
        crate::settings::ProxyMode::Socks => gettext(
            locale,
            "TIDAL hostnames are resolved by the proxy. Local playback connects directly.",
        ),
        crate::settings::ProxyMode::Off | crate::settings::ProxyMode::System => return,
    };
    ui.add(
        egui::Label::new(
            egui::RichText::new(note)
                .font(theme::regular(13.0))
                .color(palette.secondary),
        )
        .wrap(),
    );
}

#[cfg(test)]
mod playing_cover_tests {
    use super::*;

    /// The last song's cover stands in for the next one's only right after
    /// the change: not for a song without art, not after a gap, and not for
    /// good when the new cover cannot be had.
    #[test]
    fn the_last_songs_cover_stands_in_only_for_a_moment() {
        let shown = ShownCover {
            url: std::sync::Arc::from("https://i.scdn.co/image/a"),
            seen: 10.0,
        };
        let next = Some("https://i.scdn.co/image/c");
        assert_eq!(
            stand_in(Some(&shown), next, 10.5).as_deref(),
            Some("https://i.scdn.co/image/a")
        );
        assert_eq!(
            stand_in(Some(&shown), None, 10.5),
            None,
            "a song without art"
        );
        assert_eq!(
            stand_in(Some(&shown), Some("https://i.scdn.co/image/a"), 10.5),
            None
        );
        assert_eq!(
            stand_in(Some(&shown), next, 10.0 + PLAYING_COVER_HOLD),
            None,
            "too late"
        );
        assert_eq!(stand_in(None, next, 10.5), None);
    }

    /// The explanation under an empty page's title wraps in a narrow window
    /// instead of being cut to one line.
    #[test]
    fn an_empty_states_explanation_wraps_when_narrow() {
        let palette = theme::Palette::dark();
        let height_at = |width: f32| {
            let ctx = egui::Context::default();
            theme::install(&ctx);
            let mut height = 0.0;
            for _ in 0..2 {
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(width, 800.0),
                        )),
                        ..Default::default()
                    },
                    |ui| {
                        height = ui
                            .scope(|ui| {
                                empty_state(
                                    ui,
                                    &palette,
                                    Icon::Download,
                                    "No downloads yet",
                                    "Turn on Download on an album, playlist or mix to play it without a connection.",
                                );
                            })
                            .response
                            .rect
                            .height();
                    },
                );
                output.textures_delta.clear();
            }
            height
        };
        assert!(
            height_at(300.0) > height_at(1600.0) + 10.0,
            "a narrow window needs more rows for the same text"
        );
    }
}

/// Asks for a frame when the relative "added" label for `added` next
/// changes, and none for a plain date: a playlist of tracks added days ago
/// would otherwise redraw every second.
fn repaint_when_relative_date_changes(ui: &egui::Ui, added: &str) {
    if let Some(wait) = util::relative_date_changes_in(added, jiff::Timestamp::now()) {
        ui.ctx().request_repaint_after(wait);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pill that is one of TIDAL's elements takes a theme's box and its
    /// words' colour; a pill with no element, and one no theme styles, keep
    /// the pill's own.
    #[test]
    fn a_pill_that_is_tidals_element_takes_the_themes_box() {
        use crate::luna::dom::{DomOverlay, HostOverride, Style};
        let key = "pill-test:tab";
        let mut o = DomOverlay {
            version: 21,
            ..DomOverlay::default()
        };
        o.hosts.insert(
            key.into(),
            HostOverride {
                style: Style {
                    background_color: Some("rgb(200, 0, 0)".into()),
                    color: Some("rgb(0, 200, 0)".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        super::super::plugin_dom::test_overlay(Some(o));
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let fills = |key: Option<&'static str>| {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                tidal_pill_as(ui, key, "Tracks", false, false);
            });
            output.textures_delta.clear();
            let red = output.shapes.iter().any(|c| {
                matches!(&c.shape, egui::Shape::Rect(r) if r.fill == Color32::from_rgb(200, 0, 0))
            });
            let green = output.shapes.iter().any(|c| {
                matches!(&c.shape, egui::Shape::Text(t)
                    if t.fallback_color == Color32::from_rgb(0, 200, 0))
            });
            (red, green)
        };
        assert_eq!(fills(Some(key)), (true, true));
        assert_eq!(fills(None), (false, false));
        assert_eq!(fills(Some("pill-test:other")), (false, false));
        super::super::plugin_dom::test_overlay(None);
    }
    use crate::app::{App, AppOptions};

    /// A row's `+` is TIDAL's own glyph in its 24-point box, a cross 12 long
    /// and 1.5 thick: Lucide's at 16 is 9.3 long and 1.3 thick.
    #[test]
    fn a_rows_add_button_is_tidals_cross() {
        let ctx = egui::Context::default();
        let image = ROW_ADD.image(Color32::WHITE, 24.0);
        let uri = image.source(&ctx);
        assert!(format!("{uri:?}").contains("row-add"), "{uri:?}");
        assert_eq!(row_glyph(ROW_ADD), 24.0);
        assert_eq!(row_glyph(Icon::Check), 16.0);
        let svg = include_str!("../../assets/icons/row-add.svg");
        assert!(svg.contains("M18 11.25h-5.25V6h-1.5v5.25H6v1.5h5.25V18h1.5v-5.25H18z"));
    }

    /// An artist's picture stays round however wide its card: one 330
    /// wide (alone in a narrow page beside the open queue) has corners of
    /// 165, not 127.
    #[test]
    fn a_wide_round_picture_stays_round() {
        assert_eq!(round_corner(330.0), CornerRadius::same(165));
        assert_eq!(round_corner(173.0), CornerRadius::same(87));
        assert_eq!(round_corner(900.0), CornerRadius::same(255));
    }

    /// A list row lies at a fractional offset under a theme (the cotton
    /// candy family's: 0.81 into a pixel), and its `border-image` line
    /// with it. Chromium covers the pixels the line partly reaches in part
    /// (a 2-point line from 519.81 shades pixel 519 a fifth, 520 fully and
    /// 521 four fifths); the line was filled on pixels 520 and 521 only,
    /// a line out of place by most of a pixel.
    #[test]
    fn a_border_image_line_at_a_fractional_place_covers_its_pixels_in_part() {
        let g = super::super::theme_gradient::Angled {
            stops: vec![(0.0, Color32::WHITE), (1.0, Color32::WHITE)],
            angle: 90.0,
            spin: None,
            size: [1.0, 1.0],
            position: [0.0, 0.0],
            lengths: None,
            oklab: false,
        };
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let rect = Rect::from_min_size(pos2(10.0, 519.8125), vec2(400.0, 48.0));
            paint_border_image(ui.painter(), rect, [2.0, 0.0, 0.0, 0.0], &g);
        });
        out.textures_delta.clear();
        // Each pixel row the line reaches, with the white it lays there.
        let mut rows: Vec<(i32, i32, u8)> = out
            .shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Mesh(m) => {
                    let r = m.calc_bounds();
                    let a = m.vertices.iter().map(|v| v.color.a()).max()?;
                    Some((r.min.y.round() as i32, r.max.y.round() as i32, a))
                }
                _ => None,
            })
            .collect();
        rows.sort();
        assert_eq!(rows.len(), 3, "{rows:?}");
        assert_eq!((rows[0].0, rows[0].1), (519, 520), "{rows:?}");
        assert!((40..56).contains(&rows[0].2), "{rows:?}");
        assert_eq!(
            (rows[1].0, rows[1].1, rows[1].2),
            (520, 521, 255),
            "{rows:?}"
        );
        assert_eq!((rows[2].0, rows[2].1), (521, 522), "{rows:?}");
        assert!((200..215).contains(&rows[2].2), "{rows:?}");
    }

    /// TIDAL writes "-" in the BPM column for a song without one.
    #[test]
    fn a_song_without_a_bpm_shows_a_dash() {
        assert_eq!(bpm_label(None), "-");
        assert_eq!(bpm_label(Some(144)), "144");
    }

    /// Home's feed is 92 % of the window less the sidebar wide, at most
    /// 1500 (tidal.com: 1084.8 at 1440 with the sidebar, 1252.8 with the
    /// rail, 1500 at 2000).
    #[test]
    fn home_feed_cap_is_ninety_two_percent_less_the_sidebar() {
        assert!((home_feed_cap(1440.0, 240.0) - 1084.8).abs() < 0.01);
        assert!((home_feed_cap(1440.0, 72.0) - 1252.8).abs() < 0.01);
        assert_eq!(home_feed_cap(2000.0, 240.0), FEED_MAX_WIDTH);
        assert_eq!(home_feed_cap(100.0, 240.0), 0.0);
    }

    /// Badges are 16-point chips: 11 after the title, 18 apart.
    #[test]
    fn badges_take_tidals_room_after_a_title() {
        assert_eq!(marks_width(0), 0.0);
        assert_eq!(marks_width(1), 29.0);
        assert_eq!(marks_width(2), 47.0);
    }

    /// An explicit album's card keeps room for TIDAL's E (8 after the
    /// title, 16 wide) before an upload's arrow; the album's own flags
    /// make the badges.
    #[test]
    fn an_explicit_albums_card_keeps_room_for_the_e() {
        use crate::api::models::{Album, CardMark};
        let explicit = Album {
            explicit: true,
            ..Album::default()
        };
        assert!(CardMark::of_album(&explicit).explicit);
        assert!(!CardMark::of_album(&Album::default()).explicit);
        assert_eq!(card_marks_width(CardMark::default()), 0.0);
        assert_eq!(card_marks_width(CardMark::of_album(&explicit)), 24.0);
        let upload = CardMark {
            upload: true,
            ..CardMark::default()
        };
        assert_eq!(card_marks_width(upload.with_album(&explicit)), 24.0 + 29.0);
    }

    /// An artist's portrait in a shelf stops at 200 (TIDAL's Home at 330:
    /// a 200 circle at the cell's left); grids and other cards keep the
    /// cell's width.
    #[test]
    fn a_shelf_portrait_stops_at_200() {
        let ctx = egui::Context::default();
        let mut widths = Vec::new();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            widths.push(card_cover_width(ui, 330.0, true));
            ctx.data_mut(|data| data.insert_temp(shelf_portrait_id(), true));
            widths.push(card_cover_width(ui, 330.0, true));
            widths.push(card_cover_width(ui, 330.0, false));
            widths.push(card_cover_width(ui, 173.0, true));
        });
        output.textures_delta.clear();
        assert_eq!(widths, [330.0, SHELF_PORTRAIT_MAX, 330.0, 173.0]);
    }

    /// Tidal Tags' BITRATE, SAMPLE RATE and DEPTH headings are clones of
    /// the time heading with `min-width` 100, 110 and 40 px: TIDAL lays the
    /// columns out 100, 110 and the time column's own 77 wide. Tidalfast
    /// gave each 84, so DEPTH ran into TIME.
    #[test]
    fn plugin_columns_take_their_min_width_or_the_time_columns() {
        use crate::luna::dom::{DomOverlay, Injected, Position, Style, VNode};
        let head = |min: &str| VNode {
            tag: "span".into(),
            style: Style {
                min_width: Some(min.into()),
                ..Style::default()
            },
            ..VNode::default()
        };
        crate::ui::plugin_dom::test_overlay(Some(DomOverlay {
            injected: vec![Injected {
                anchor: "list:playlist:pl1:artist-col".into(),
                position: Position::After,
                nodes: vec![head("100px"), head("110px"), head("40px")],
            }],
            ..DomOverlay::default()
        }));
        let cols = tidal_columns(1600.0, true, true, true, true, false);
        let widths = crate::ui::plugin_dom::extra_column_widths(cols.time);
        crate::ui::plugin_dom::test_overlay(None);
        assert_eq!(cols.time, 77.0);
        assert_eq!(widths, vec![100.0, 110.0, 77.0]);
        assert_eq!(cols.extra, 287.0);
    }

    /// A track table that is too narrow for every column drops the least
    /// important one (Added by, Date added, then Album) instead of cutting
    /// the title, artist or album to a stub; wide tables keep TIDAL's
    /// widths. Below [`TABLE_NO_TIME`] TIDAL's own narrow rules take over
    /// (the tests after this one).
    #[test]
    fn a_narrow_track_table_drops_columns_instead_of_cutting_them_short() {
        // The playlist at 1104 (see `tidal_columns`): unchanged.
        let wide = tidal_columns(1104.0, true, true, true, true, false);
        assert_eq!(
            (wide.title.round(), wide.artist.round(), wide.album.round()),
            (289.0, 231.0, 173.0)
        );
        assert!(wide.added > 0.0);
        for width in (800..1300).step_by(10) {
            let width = width as f32;
            let cols = tidal_columns(width, true, true, true, true, true);
            assert!(cols.buttons, "{width}: {cols:?}");
            let fixed = cols.number + cols.cover + cols.time + 100.0;
            let sum = fixed + cols.title + cols.artist + cols.album + cols.added + cols.added_by;
            assert!(sum <= width + 1.0, "{width}: {sum} wide");
            if cols.album > 0.0 {
                assert!(cols.album >= 110.0, "{width}: album {cols:?}");
            }
            // Whatever is left shows the title and artist at a readable width.
            assert!(
                cols.artist >= 120.0 && cols.title >= 150.0,
                "{width}: {cols:?}"
            );
            // The covers stay, and always on a table without a # column,
            // where one is the play control.
            assert!(cols.cover > 0.0, "{width}: {cols:?}");
            let mix = tidal_columns(width, false, true, true, true, true);
            assert!(mix.cover > 0.0, "{width}: {mix:?}");
            // Dropped in order: Added by, Date added, Album.
            if cols.album == 0.0 {
                assert!(
                    cols.added_by == 0.0 || cols.added > 0.0,
                    "{width}: {cols:?}"
                );
            }
            if cols.added == 0.0 {
                assert!(cols.added_by == 0.0, "{width}: {cols:?}");
            }
        }
    }

    /// The columns a narrow table drops that cost room: everything but the
    /// #, cover, title, artist and album.
    fn spare_columns(cols: &TidalColumns) -> f32 {
        cols.added_by + cols.added + cols.time + cols.bpm + cols.key + cols.extra
    }

    /// Narrower than [`TABLE_TITLE_ONLY`] TIDAL's track tables keep the #,
    /// the cover and the title to the row's end (the album beside the open
    /// queue, 314 wide): no artist, album, time or row buttons, only the "…"
    /// under the pointer. Tidalfast squeezed every column into the room.
    #[test]
    fn a_table_narrower_than_600_keeps_only_the_title() {
        for width in [250.0, 314.0, 450.0, 599.0] {
            for (cover, album) in [(true, true), (false, false)] {
                let cols = tidal_columns(width, true, cover, album, true, true);
                assert!(!cols.buttons, "{width}: {cols:?}");
                assert_eq!((cols.artist, cols.album), (0.0, 0.0), "{width}: {cols:?}");
                assert_eq!(spare_columns(&cols), 0.0, "{width}: {cols:?}");
                assert_eq!(cols.number, 42.0);
                assert_eq!(cols.cover, if cover { 54.0 } else { 0.0 });
                assert_eq!(cols.number + cols.cover + cols.title, width);
            }
            // A mix has no # column; its cover (the play control) stays.
            let mix = tidal_columns(width, false, true, true, true, true);
            assert_eq!((mix.number, mix.cover), (0.0, 54.0));
            assert_eq!(mix.title, width - 54.0);
        }
    }

    /// From [`TABLE_TITLE_ONLY`] to [`TABLE_NO_TIME`] the artist sits beside
    /// the title (TIDAL's album at 662: title 315, artist 305), still with
    /// no album, time or row buttons.
    #[test]
    fn a_table_from_600_to_800_shows_the_title_and_artist() {
        let at_662 = tidal_columns(662.0, true, false, true, true, false);
        assert_eq!((at_662.title, at_662.artist), (315.0, 305.0));
        for width in [600.0, 662.0, 700.0, 799.0] {
            let cols = tidal_columns(width, true, true, true, true, true);
            assert!(!cols.buttons, "{width}: {cols:?}");
            assert_eq!(cols.album, 0.0, "{width}: {cols:?}");
            assert_eq!(spare_columns(&cols), 0.0, "{width}: {cols:?}");
            assert_eq!(cols.title - cols.artist, 10.0, "{width}: {cols:?}");
            assert_eq!(cols.number + cols.cover + cols.title + cols.artist, width);
        }
        // From 800 the wide layout is back, the time and buttons with it.
        let cols = tidal_columns(800.0, true, true, true, true, true);
        assert!(cols.buttons && cols.time > 0.0, "{cols:?}");
    }

    /// An artist's Top Tracks keep the title, artist and album side by side
    /// in a narrow page (TIDAL's artist page beside the queue), in thirds;
    /// only the time and the row buttons go.
    #[test]
    fn narrow_top_tracks_split_title_artist_and_album_in_thirds() {
        let cols =
            with_top_tracks_columns(|| tidal_columns(370.0, false, true, true, false, false));
        assert!(!cols.buttons);
        assert_eq!(spare_columns(&cols), 0.0);
        let third = (370.0 - 54.0) / 3.0;
        assert_eq!((cols.title, cols.artist, cols.album), (third, third, third));
        // A table without its album column halves the room.
        let cols =
            with_top_tracks_columns(|| tidal_columns(370.0, false, true, false, false, false));
        assert_eq!((cols.title, cols.artist, cols.album), (158.0, 158.0, 0.0));
        // The flag ends with the call: the next table is an ordinary one.
        let plain = tidal_columns(370.0, false, true, true, false, false);
        assert_eq!((plain.artist, plain.album), (0.0, 0.0));
    }

    /// The words a search field shows before anything is typed are its TIDAL
    /// input's placeholder as a plugin wrote it (korean-translation's 검색 on
    /// the header's search and the playlist chooser's), else the app's own;
    /// a field TIDAL has no input for keeps its own.
    #[test]
    fn a_search_fields_placeholder_is_the_one_a_plugin_wrote() {
        use crate::luna::dom::{DomOverlay, HostOverride};
        use crate::luna::dom_anchors::keys;
        let labels = || {
            let ctx = egui::Context::default();
            ctx.enable_accesskit();
            theme::install(&ctx);
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(800.0, 400.0))),
                    ..Default::default()
                },
                |ui| {
                    let palette = Palette::dark();
                    let mut q = String::new();
                    header_search_field(
                        ui,
                        &palette,
                        Locale::English,
                        egui::Id::new("h"),
                        &mut q,
                        "Search",
                        300.0,
                    );
                    search_field_as(
                        ui,
                        &palette,
                        Locale::English,
                        egui::Id::new("c"),
                        &mut q,
                        "Filter playlists",
                        300.0,
                        CHOOSER_SEARCH,
                    );
                    search_field(
                        ui,
                        &palette,
                        Locale::English,
                        egui::Id::new("p"),
                        &mut q,
                        "Search settings",
                        300.0,
                    );
                },
            );
            output.textures_delta.clear();
            let tree = output
                .platform_output
                .accesskit_update
                .expect("screen-reader tree");
            let mut out: Vec<String> = tree
                .nodes
                .iter()
                .filter(|(_, n)| n.role() == egui::accesskit::Role::TextInput)
                .filter_map(|(_, n)| n.label().map(str::to_string))
                .collect();
            out.sort();
            out
        };
        crate::ui::plugin_dom::test_overlay(Some(DomOverlay::default()));
        let native = labels();
        let mut overlay = DomOverlay::default();
        for key in [keys::SEARCH_INPUT, keys::CHOOSER_SEARCH_INPUT] {
            overlay.hosts.insert(
                key.into(),
                HostOverride {
                    attrs: vec![("placeholder".into(), format!("검색 {key}"))],
                    ..HostOverride::default()
                },
            );
        }
        crate::ui::plugin_dom::test_overlay(Some(overlay));
        let written = labels();
        crate::ui::plugin_dom::test_overlay(None);
        assert_eq!(native, ["Filter playlists", "Search", "Search settings"]);
        let mut want = vec![
            format!("검색 {}", keys::SEARCH_INPUT),
            format!("검색 {}", keys::CHOOSER_SEARCH_INPUT),
            "Search settings".to_string(),
        ];
        want.sort();
        assert_eq!(written, want);
    }

    /// The sort headings a track table header offers at `width`.
    fn header_headings(width: f32) -> Vec<String> {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        theme::install(&ctx);
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(width, 200.0))),
                ..Default::default()
            },
            |ui| {
                let _ = table_header(
                    ui,
                    &Palette::dark(),
                    Locale::English,
                    true,
                    false,
                    false,
                    true,
                    true,
                    None,
                    None,
                );
            },
        );
        output.textures_delta.clear();
        let tree = output
            .platform_output
            .accesskit_update
            .expect("screen-reader tree");
        tree.nodes
            .iter()
            .filter_map(|(_, node)| node.label())
            .filter(|label| label.starts_with("Sort by"))
            .map(str::to_string)
            .collect()
    }

    /// A narrow table's header names only the columns it shows: no ARTIST
    /// below 600 and no TIME below 800 (it named both over cells that are
    /// no longer drawn).
    #[test]
    fn a_narrow_tables_header_drops_the_headings_of_dropped_columns() {
        let has = |headings: &[String], column: &str| headings.iter().any(|h| h.ends_with(column));
        let narrow = header_headings(314.0);
        assert!(has(&narrow, "TITLE"), "{narrow:?}");
        assert!(
            !has(&narrow, "ARTIST") && !has(&narrow, "duration"),
            "{narrow:?}"
        );
        let middle = header_headings(662.0);
        assert!(has(&middle, "ARTIST"), "{middle:?}");
        assert!(
            !has(&middle, "ALBUM") && !has(&middle, "duration"),
            "{middle:?}"
        );
        let wide = header_headings(1104.0);
        assert!(
            has(&wide, "ARTIST") && has(&wide, "ALBUM") && has(&wide, "duration"),
            "{wide:?}"
        );
    }

    /// WCAG contrast of `text` on `fill` laid over the page `ground`.
    fn contrast(text: Color32, fill: Color32, ground: Color32) -> f32 {
        let over = |c: u8| {
            let a = f32::from(fill.a()) / 255.0;
            // Premultiplied: the fill's channels already carry its alpha.
            f32::from(c) / 255.0 * (1.0 - a)
        };
        let lum = |r: f32, g: f32, b: f32| {
            let lin = |v: f32| {
                if v <= 0.039_28 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b)
        };
        let bg = lum(
            f32::from(fill.r()) / 255.0 + over(ground.r()),
            f32::from(fill.g()) / 255.0 + over(ground.g()),
            f32::from(fill.b()) / 255.0 + over(ground.b()),
        );
        let fg = lum(
            f32::from(text.r()) / 255.0,
            f32::from(text.g()) / 255.0,
            f32::from(text.b()) / 255.0,
        );
        (bg.max(fg) + 0.05) / (bg.min(fg) + 0.05)
    }

    /// Search filter pills are readable in Light and Dark, chosen or not
    /// (Light drew Dark's white labels on a near-white page), and Dark keeps
    /// the colours it always had.
    #[test]
    fn pill_labels_are_readable_in_light_and_dark() {
        for palette in [
            crate::theme::Palette::dark(),
            crate::theme::Palette::light(),
        ] {
            for (hover, chosen) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0)] {
                let (fill, text) = pill_colors(palette.dark, hover, chosen);
                let ratio = contrast(text, fill, palette.window);
                assert!(
                    ratio >= 4.5,
                    "dark {} hover {hover} chosen {chosen}: {ratio:.2}",
                    palette.dark
                );
            }
        }
        assert_eq!(
            pill_colors(true, 0.0, 0.0),
            (Color32::from_white_alpha(20), Color32::WHITE)
        );
        assert_eq!(
            pill_colors(true, 0.0, 1.0),
            (Color32::WHITE, Color32::from_rgb(0x10, 0x10, 0x10))
        );
    }
    use crate::model::{Action, Page};
    use crate::paths::AppDirs;
    use crate::settings::Settings;

    #[test]
    fn editing_a_proxy_endpoint_clears_its_password_but_password_entry_is_preserved() {
        for label in ["Host", "Port", "Username", "Password"] {
            let ctx = egui::Context::default();
            ctx.enable_accesskit();
            theme::install(&ctx);
            let mut fields = [
                "127.0.0.1".to_string(),
                "8080".into(),
                "dummy-user".into(),
                "dummy-password".into(),
            ];
            let mut frame = |events| {
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(
                            egui::Pos2::ZERO,
                            vec2(600.0, 400.0),
                        )),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        let [host, port, username, password] = &mut fields;
                        proxy_manual_form(
                            ui,
                            &Palette::dark(),
                            Locale::English,
                            host,
                            port,
                            username,
                            password,
                        );
                    },
                );
                output.textures_delta.clear();
                output
            };
            let tree = frame(vec![]).platform_output.accesskit_update.unwrap();
            let target = tree
                .nodes
                .iter()
                .find(|(_, node)| {
                    node.label() == Some(label)
                        && matches!(
                            node.role(),
                            egui::accesskit::Role::TextInput | egui::accesskit::Role::PasswordInput
                        )
                })
                .expect("labeled proxy field")
                .0;
            frame(vec![egui::Event::AccessKitActionRequest(
                egui::accesskit::ActionRequest {
                    target_tree: egui::accesskit::TreeId::ROOT,
                    target_node: target,
                    action: egui::accesskit::Action::Focus,
                    data: None,
                },
            )]);
            frame(vec![egui::Event::Text("x".into())]);
            if label == "Password" {
                assert!(fields[3].contains("dummy-password"));
                assert!(fields[3].contains('x'));
            } else {
                assert!(
                    fields[3].is_empty(),
                    "{label} must clear the previous endpoint's password"
                );
            }
        }
    }

    struct TextMenu {
        ctx: egui::Context,
        text: String,
        multiline: bool,
        response: Option<egui::Response>,
    }

    impl TextMenu {
        fn new(multiline: bool) -> Self {
            let ctx = egui::Context::default();
            ctx.enable_accesskit();
            theme::install(&ctx);
            let mut menu = Self {
                ctx,
                text: "Björk 音楽".into(),
                multiline,
                response: None,
            };
            menu.frame(vec![]);
            menu
        }

        fn frame(&mut self, events: Vec<egui::Event>) -> egui::FullOutput {
            let mut output = self.ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(600.0, 400.0))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    self.response = Some(if self.multiline {
                        text_edit(
                            ui,
                            Locale::English,
                            egui::TextEdit::multiline(&mut self.text).id_source("edit"),
                        )
                    } else {
                        search_field(
                            ui,
                            &Palette::dark(),
                            Locale::English,
                            egui::Id::new("edit"),
                            &mut self.text,
                            "Search",
                            300.0,
                        )
                    });
                },
            );
            output.textures_delta.clear();
            output
        }

        fn select(&mut self, start: usize, end: usize) {
            self.response.as_ref().unwrap().request_focus();
            self.frame(vec![]);
            let response = self.response.as_ref().unwrap();
            let mut state = egui::TextEdit::load_state(&self.ctx, response.id).unwrap();
            state
                .cursor
                .set_char_range(Some(egui::text::CCursorRange::two(
                    egui::text::CCursor::new(start),
                    egui::text::CCursor::new(end),
                )));
            state.store(&self.ctx, response.id);
            response.request_focus();
            self.frame(vec![]);
        }

        fn open(&mut self) -> egui::accesskit::TreeUpdate {
            let pos = self.response.as_ref().unwrap().rect.center();
            self.frame(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Secondary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
            self.frame(vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Secondary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }]);
            self.frame(vec![]).platform_output.accesskit_update.unwrap()
        }

        fn choose(&mut self, label: &str) -> egui::FullOutput {
            let tree = self.open();
            let (target, node) = tree
                .nodes
                .iter()
                .find(|(_, node)| node.label() == Some(label))
                .expect(label);
            assert!(!node.is_disabled(), "{label} is disabled");
            self.frame(vec![egui::Event::AccessKitActionRequest(
                egui::accesskit::ActionRequest {
                    target_tree: egui::accesskit::TreeId::ROOT,
                    target_node: *target,
                    action: egui::accesskit::Action::Click,
                    data: None,
                },
            )])
        }
    }

    #[test]
    fn text_menu_preserves_selection_and_uses_native_clipboard_events() {
        for multiline in [false, true] {
            let mut menu = TextMenu::new(multiline);
            menu.select(6, 8);
            let output = menu.choose("Copy");
            assert!(
                output.viewport_output[&egui::ViewportId::ROOT]
                    .commands
                    .contains(&egui::ViewportCommand::RequestCopy)
            );
            // The native integration delivers these events after reading the
            // clipboard. Keep tests independent of the user's real clipboard.
            let output = menu.frame(vec![egui::Event::Copy]);
            assert!(
                output
                    .platform_output
                    .commands
                    .contains(&egui::OutputCommand::CopyText("音楽".into()))
            );
            assert_eq!(menu.text, "Björk 音楽");

            let output = menu.choose("Cut");
            assert!(
                output.viewport_output[&egui::ViewportId::ROOT]
                    .commands
                    .contains(&egui::ViewportCommand::RequestCut)
            );
            menu.frame(vec![egui::Event::Cut]);
            assert_eq!(menu.text, "Björk ");
            assert!(menu.response.as_ref().unwrap().changed());

            menu.frame(vec![egui::Event::Key {
                key: egui::Key::Z,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::COMMAND,
            }]);
            assert_eq!(menu.text, "Björk 音楽", "menu edits keep keyboard undo");

            menu.select(0, 5);
            let output = menu.choose("Paste");
            assert!(
                output.viewport_output[&egui::ViewportId::ROOT]
                    .commands
                    .contains(&egui::ViewportCommand::RequestPaste)
            );
            menu.frame(vec![egui::Event::Paste("新しい".into())]);
            assert_eq!(menu.text, "新しい 音楽");
            assert!(menu.response.as_ref().unwrap().changed());

            menu.choose("Select all");
            menu.frame(vec![egui::Event::Text("replacement".into())]);
            assert_eq!(menu.text, "replacement");
            assert!(menu.response.as_ref().unwrap().has_focus());
        }
    }

    #[test]
    fn text_menu_disables_cut_and_copy_without_a_selection() {
        let mut menu = TextMenu::new(false);
        menu.select(2, 2);
        let tree = menu.open();
        for label in ["Cut", "Copy"] {
            let (_, node) = tree
                .nodes
                .iter()
                .find(|(_, node)| node.label() == Some(label))
                .unwrap();
            assert!(node.is_disabled(), "{label} needs a selection");
        }
    }

    /// The clear button sits on the search pill's midline. The button
    /// allocates its glyph plus [`theme::ICON_BUTTON_PAD`] on every side,
    /// so the box handed to it must be that wide: in a tighter one egui
    /// clamps the centered layout to the box's top edge and the glyph
    /// lands below the midline.
    #[test]
    fn the_clear_button_sits_on_the_search_pill_midline() {
        use egui::accesskit::Role;
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        theme::install(&ctx);
        let mut text = "michael".to_string();
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(600.0, 400.0))),
                ..Default::default()
            },
            |ui| {
                search_field(
                    ui,
                    &Palette::dark(),
                    Locale::English,
                    egui::Id::new("clear-midline"),
                    &mut text,
                    "Search",
                    300.0,
                );
            },
        );
        output.textures_delta.clear();
        let tree = output
            .platform_output
            .accesskit_update
            .expect("screen-reader tree");
        let midline = |label: &str, role: Role| {
            let bounds = tree
                .nodes
                .iter()
                .find(|(_, node)| node.label() == Some(label) && node.role() == role)
                .unwrap_or_else(|| panic!("missing {label:?} {role:?}"))
                .1
                .bounds()
                .expect("bounds");
            (bounds.y0 + bounds.y1) / 2.0
        };
        let field = midline("Search", Role::TextInput);
        let clear = midline("Clear", Role::Button);
        assert!(
            (field - clear).abs() < 0.6,
            "the clear button must sit on the search pill's midline: got {clear}, expected {field}"
        );
    }

    fn test_app() -> App {
        let root = std::env::temp_dir().join(format!(
            "tidalfast-virtual-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        App::new(
            &crate::backend::Waker::default(),
            AppDirs {
                config: root.join("config"),
                state: root.join("state"),
                cache: root.join("cache"),
            },
            Settings::default(),
            AppOptions {
                media_controls: false,
                restore_sign_in: false,
                tray: false,
            },
        )
    }

    fn run_on(
        ctx: &egui::Context,
        size: Vec2,
        clip: Rect,
        events: Vec<egui::Event>,
        mut f: impl FnMut(&mut Ui),
    ) {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), size)),
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            ui.set_clip_rect(clip);
            f(ui);
        });
        output.textures_delta.clear();
    }

    #[test]
    fn thin_slider_responds_on_press_and_commits_without_movement() {
        for enabled in [true, false] {
            let ctx = egui::Context::default();
            let id = egui::Id::new("press-slider");
            let size = vec2(300.0, 100.0);
            let clip = Rect::from_min_size(pos2(0.0, 0.0), size);
            let frame = |events| {
                let mut event = SliderEvent::None;
                run_on(&ctx, size, clip, events, |ui| {
                    ui.add_enabled_ui(enabled, |ui| {
                        event =
                            thin_slider(ui, &Palette::dark(), id, "Volume", 0.2, 100.0, Some(0.05));
                    });
                });
                event
            };
            frame(Vec::new());
            let rect = ctx.read_response(id).unwrap().rect;
            let pos = pos2(rect.left() + rect.width() * 0.75, rect.center().y);
            let button = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            let pressed = frame(vec![egui::Event::PointerMoved(pos), button(true)]);
            if enabled {
                assert!(
                    matches!(pressed, SliderEvent::Dragging(v) if (v - 0.75).abs() < 0.001),
                    "the initial press must preview volume without any mouse movement"
                );
            } else {
                assert!(matches!(pressed, SliderEvent::None));
            }
            let released = frame(vec![button(false)]);
            if enabled {
                assert!(matches!(released, SliderEvent::Committed(v) if (v - 0.75).abs() < 0.001));
                assert!(ctx.data(|data| data.get_temp::<f32>(id)).is_none());
                // A quick click can arrive entirely within one frame.
                let clicked = frame(vec![button(true), button(false)]);
                assert!(matches!(clicked, SliderEvent::Committed(v) if (v - 0.75).abs() < 0.001));
            } else {
                assert!(matches!(released, SliderEvent::None));
            }
        }
    }
    fn run(size: Vec2, clip: Rect, events: Vec<egui::Event>, f: impl FnMut(&mut Ui)) {
        run_on(&egui::Context::default(), size, clip, events, f);
    }

    #[test]
    fn virtual_rows_only_build_visible_indices() {
        let mut painted = Vec::new();
        let size = vec2(400.0, 240.0);
        let clip = Rect::from_min_size(pos2(0.0, 0.0), size);
        run(size, clip, Vec::new(), |ui| {
            virtual_rows(ui, 10_000, 40.0, |_, index| painted.push(index));
        });
        assert!(
            painted.len() < 20,
            "a long list must not build every row: {} painted",
            painted.len()
        );
        assert!(!painted.is_empty());
        assert_eq!(painted[0], 0);
        assert!(
            painted.windows(2).all(|pair| pair[1] == pair[0] + 1),
            "visible indices must be consecutive"
        );
    }

    #[test]
    fn virtual_rows_keep_full_height_when_scrolled() {
        let mut painted = Vec::new();
        let mut span = 0.0;
        let size = vec2(400.0, 800.0);
        let clip = Rect::from_min_max(pos2(0.0, 400.0), pos2(400.0, 600.0));
        run(size, clip, Vec::new(), |ui| {
            let start = ui.cursor().top();
            virtual_rows(ui, 10_000, 40.0, |ui, index| {
                painted.push(index);
                ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
            });
            span = ui.cursor().top() - start;
        });
        assert!(
            (span - 10_000.0 * 40.0).abs() < 1.0,
            "scroll height must match the full list, got {span}"
        );
        assert!(
            painted.first().copied().unwrap_or(0) >= 8,
            "rows above the clip must be skipped: {painted:?}"
        );
        assert!(
            painted.last().copied().unwrap_or(0) < 20,
            "rows below the clip must be skipped: {painted:?}"
        );
        assert!(painted.len() < 20);
    }

    #[test]
    fn a_click_on_a_visible_virtual_row_still_fires() {
        let ctx = egui::Context::default();
        let size = vec2(400.0, 240.0);
        let clip = Rect::from_min_size(pos2(0.0, 0.0), size);
        let mut row0 = Rect::NOTHING;
        run_on(&ctx, size, clip, Vec::new(), |ui| {
            virtual_rows(ui, 500, 40.0, |ui, index| {
                let (rect, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::click());
                if index == 0 {
                    row0 = rect;
                }
            });
        });
        let pos = row0.center();
        let mut clicked = None;
        let events = vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ];
        run_on(&ctx, size, clip, events, |ui| {
            virtual_rows(ui, 500, 40.0, |ui, index| {
                let (_, response) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::click());
                if response.clicked() {
                    clicked = Some(index);
                }
            });
        });
        assert_eq!(clicked, Some(0));
    }

    #[test]
    fn load_more_asks_when_the_list_end_is_near() {
        let mut app = test_app();
        let size = vec2(400.0, 800.0);
        let clip = Rect::from_min_size(pos2(0.0, 0.0), size);
        run(size, clip, Vec::new(), |ui| {
            virtual_rows(ui, 5, 40.0, |ui, _| {
                ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
            });
            load_more_when_near_end(ui, &mut app, Page::Albums, true);
        });
        assert!(
            app.actions
                .iter()
                .any(|action| matches!(action, Action::LoadMore(Page::Albums))),
            "a short list must request the next page: {:?}",
            app.actions
        );
    }

    #[test]
    fn load_more_waits_until_a_long_list_is_near_the_end() {
        let mut app = test_app();
        let size = vec2(400.0, 200.0);
        let clip = Rect::from_min_size(pos2(0.0, 0.0), size);
        run(size, clip, Vec::new(), |ui| {
            virtual_rows(ui, 10_000, 40.0, |_, _| {});
            load_more_when_near_end(ui, &mut app, Page::Albums, true);
        });
        assert!(
            app.actions.is_empty(),
            "the top of a long list must not page: {:?}",
            app.actions
        );

        run(
            size,
            Rect::from_min_max(pos2(0.0, 399_200.0), pos2(400.0, 400_000.0)),
            Vec::new(),
            |ui| {
                virtual_rows(ui, 10_000, 40.0, |_, _| {});
                load_more_when_near_end(ui, &mut app, Page::Albums, true);
            },
        );
        assert!(
            app.actions
                .iter()
                .any(|action| matches!(action, Action::LoadMore(Page::Albums))),
            "scrolling near the end must page: {:?}",
            app.actions
        );
    }

    #[test]
    fn virtual_rows_keep_the_gap_a_for_loop_would() {
        let size = vec2(400.0, 800.0);
        let clip = Rect::from_min_size(pos2(0.0, 0.0), size);
        let mut loop_span = 0.0;
        let mut virt_span = 0.0;
        run(size, clip, Vec::new(), |ui| {
            let start = ui.cursor().top();
            for _ in 0..8 {
                ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
            }
            loop_span = ui.cursor().top() - start;
        });
        run(size, clip, Vec::new(), |ui| {
            let start = ui.cursor().top();
            let gap = ui.spacing().item_spacing.y;
            virtual_rows(ui, 8, 40.0 + gap, |ui, _| {
                let width = ui.available_width();
                ui.allocate_exact_size(vec2(width, 40.0), Sense::hover());
                ui.allocate_space(vec2(width, gap));
            });
            virt_span = ui.cursor().top() - start;
        });
        assert!(
            loop_span > 8.0 * 40.0,
            "a for-loop keeps item spacing: {loop_span}"
        );
        assert!(
            (loop_span - virt_span).abs() < 1.0,
            "playing-next style virtual rows must keep that spacing: loop={loop_span} virtual={virt_span}"
        );
    }

    #[test]
    fn virtual_wrapped_cards_keep_widget_ids_when_the_first_row_changes() {
        use std::collections::HashMap;
        let ctx = egui::Context::default();
        let size = vec2(400.0, 800.0);
        let mut top_ids = HashMap::new();
        run_on(
            &ctx,
            size,
            Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 220.0)),
            Vec::new(),
            |ui| {
                virtual_wrapped_cards(ui, 40, 180.0, |ui, index| {
                    let response = ui.button(format!("Card {index}"));
                    top_ids.insert(index, response.id);
                });
            },
        );
        let mut scrolled_ids = HashMap::new();
        run_on(
            &ctx,
            size,
            Rect::from_min_max(pos2(0.0, 400.0), pos2(400.0, 620.0)),
            Vec::new(),
            |ui| {
                virtual_wrapped_cards(ui, 40, 180.0, |ui, index| {
                    let response = ui.button(format!("Card {index}"));
                    scrolled_ids.insert(index, response.id);
                });
            },
        );
        let shared = top_ids
            .keys()
            .find(|index| scrolled_ids.contains_key(index))
            .copied()
            .expect("a card must remain built after the first visible row changes");
        assert_eq!(
            top_ids[&shared], scrolled_ids[&shared],
            "card {shared} must keep its widget id when earlier rows leave the clip"
        );
    }

    #[test]
    fn virtual_wrapped_cards_only_build_visible_rows() {
        let mut painted = Vec::new();
        let size = vec2(400.0, 220.0);
        let clip = Rect::from_min_size(pos2(0.0, 0.0), size);
        run(size, clip, Vec::new(), |ui| {
            virtual_wrapped_cards(ui, 200, 180.0, |_, index| painted.push(index));
        });
        assert!(
            painted.len() < 40,
            "a long grid must not build every card: {} painted",
            painted.len()
        );
        assert!(!painted.is_empty());
        assert_eq!(painted[0], 0);
    }

    fn song(uri: &str) -> PlayableItem {
        PlayableItem::Track(
            Track {
                uri: uri.to_string(),
                ..Default::default()
            }
            .into(),
        )
    }

    /// element-hider's "Hide This Element" sets `display: none` on the cell
    /// it was used on. The overlay held it, but the row went on drawing the
    /// title, artist, album and duration; each hidden cell is now left out
    /// and the others stay.
    #[test]
    fn a_row_cell_a_plugin_hid_is_not_drawn() {
        use crate::api::models::{Album, ArtistRef};
        use crate::luna::dom::{DomOverlay, HostOverride, Style};
        use crate::luna::dom_anchors::keys::row_cell;
        let item = PlayableItem::Track(
            Track {
                uri: "tidal:track:1".into(),
                name: "Quiet Title".into(),
                duration_ms: 185_000,
                artists: vec![ArtistRef {
                    id: Some("a".into()),
                    name: "Quiet Artist".into(),
                    ..Default::default()
                }],
                album: Some(Album {
                    id: "al".into(),
                    name: "Quiet Album".into(),
                    ..Default::default()
                }),
                ..Default::default()
            }
            .into(),
        );
        let context = RowContext::Queue;
        let drawn = |hide: &[&str]| {
            let hosts = hide
                .iter()
                .map(|cell| {
                    (
                        row_cell("queue", 0, cell),
                        HostOverride {
                            style: Style {
                                display: Some("none".into()),
                                ..Style::default()
                            },
                            ..HostOverride::default()
                        },
                    )
                })
                .collect();
            crate::ui::plugin_dom::test_overlay(Some(DomOverlay {
                version: 1,
                hosts,
                ..DomOverlay::default()
            }));
            let mut app = test_app();
            app.backend.shutdown();
            let ctx = egui::Context::default();
            theme::install(&ctx);
            theme::apply(&ctx, &app.palette);
            let mut words = Vec::new();
            for _ in 0..2 {
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(
                            egui::Pos2::ZERO,
                            vec2(1500.0, 520.0),
                        )),
                        ..Default::default()
                    },
                    |ui| {
                        track_row(
                            ui,
                            &mut app,
                            TrackRow {
                                index: 0,
                                number: Some(1),
                                item: &item,
                                context: &context,
                                show_cover: false,
                                numbered: true,
                                show_album: true,
                                added_at: None,
                                show_added: false,
                                added_by: None,
                                show_added_by: false,
                                compact: false,
                                shift: 0.0,
                                picked: false,
                                picked_songs: &[],
                            },
                        );
                    },
                );
                output.textures_delta.clear();
                words = output
                    .shapes
                    .iter()
                    .filter_map(|shape| match &shape.shape {
                        egui::Shape::Text(t) => Some(t.galley.text().to_string()),
                        _ => None,
                    })
                    .collect::<Vec<_>>();
            }
            crate::ui::plugin_dom::test_overlay(None);
            words
        };
        let all = drawn(&[]);
        for word in ["Quiet Title", "Quiet Artist", "Quiet Album", "3:05"] {
            assert!(all.iter().any(|w| w == word), "{word} in {all:?}");
        }
        for (cell, word) in [
            ("title-text", "Quiet Title"),
            ("artist:0", "Quiet Artist"),
            ("album-link", "Quiet Album"),
            ("duration", "3:05"),
        ] {
            let shown = drawn(&[cell]);
            assert!(!shown.iter().any(|w| w == word), "{cell}: {shown:?}");
            for other in ["Quiet Title", "Quiet Artist", "Quiet Album", "3:05"] {
                assert!(
                    other == word || shown.iter().any(|w| w == other),
                    "{cell} hid {other}: {shown:?}"
                );
            }
        }
    }

    /// What a plugin appends to the box holding a row's title and badges
    /// (TIDAL's `_textAndBadges_`) is drawn after the title, before what
    /// it appends to the title cell (tidal-genres' tag, Tidal Tags' tag).
    #[test]
    fn what_a_plugin_appends_to_a_rows_title_box_is_drawn() {
        use crate::luna::dom::{DomOverlay, Injected, Position, VNode};
        use crate::luna::dom_anchors::keys::row_cell;
        let item = song("tidal:track:1");
        let context = RowContext::Queue;
        let tag = |id: u64, text: &str| VNode {
            id,
            tag: "span".into(),
            children: vec![VNode {
                id: id + 100,
                tag: "#text".into(),
                text: Some(text.into()),
                ..VNode::default()
            }],
            ..VNode::default()
        };
        crate::ui::plugin_dom::test_overlay(Some(DomOverlay {
            version: 1,
            injected: vec![
                Injected {
                    anchor: row_cell("queue", 0, "title-wrap"),
                    position: Position::Append,
                    nodes: vec![tag(1, "GenreTag")],
                },
                Injected {
                    anchor: row_cell("queue", 0, "title"),
                    position: Position::Append,
                    nodes: vec![tag(2, "QualityTag")],
                },
            ],
            ..DomOverlay::default()
        }));
        let mut app = test_app();
        app.backend.shutdown();
        let ctx = egui::Context::default();
        theme::install(&ctx);
        theme::apply(&ctx, &app.palette);
        let mut words = Vec::new();
        for _ in 0..2 {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1500.0, 520.0))),
                    ..Default::default()
                },
                |ui| {
                    track_row(
                        ui,
                        &mut app,
                        TrackRow {
                            index: 0,
                            number: Some(1),
                            item: &item,
                            context: &context,
                            show_cover: false,
                            numbered: true,
                            show_album: false,
                            added_at: None,
                            show_added: false,
                            added_by: None,
                            show_added_by: false,
                            compact: false,
                            shift: 0.0,
                            picked: false,
                            picked_songs: &[],
                        },
                    );
                },
            );
            output.textures_delta.clear();
            words = output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Text(t) => Some((t.galley.text().to_string(), t.pos.x)),
                    _ => None,
                })
                .collect::<Vec<_>>();
        }
        crate::ui::plugin_dom::test_overlay(None);
        let x = |word: &str| {
            words
                .iter()
                .find(|(w, _)| w == word)
                .map(|(_, x)| *x)
                .unwrap_or_else(|| panic!("{word} drawn: {words:?}"))
        };
        assert!(x("GenreTag") < x("QualityTag"), "{words:?}");
    }

    #[test]
    fn track_row_selection_preserves_transparency_and_focus_without_an_outline() {
        for mut palette in [Palette::dark(), Palette::light()] {
            // A vivid custom accent must not tint a selected row either.
            palette.accent = Color32::from_rgb(255, 0, 90);
            for (picked, focused) in [(true, false), (true, true), (false, true)] {
                let mut app = test_app();
                app.backend.shutdown();
                app.palette = palette;
                let ctx = egui::Context::default();
                theme::install(&ctx);
                theme::apply(&ctx, &palette);
                let item = song("tidal:track:selected");
                let context = RowContext::Queue;
                let mut rect = Rect::NOTHING;
                let mut id = egui::Id::NULL;
                let mut draw = || {
                    let mut output = ctx.run_ui(
                        egui::RawInput {
                            screen_rect: Some(Rect::from_min_size(
                                egui::Pos2::ZERO,
                                vec2(760.0, 520.0),
                            )),
                            events: vec![egui::Event::PointerGone],
                            ..Default::default()
                        },
                        |ui| {
                            let (response, _) = track_row_response(
                                ui,
                                &mut app,
                                TrackRow {
                                    index: 0,
                                    number: Some(1),
                                    item: &item,
                                    context: &context,
                                    show_cover: false,
                                    numbered: true,
                                    show_album: false,
                                    added_at: None,
                                    show_added: false,
                                    added_by: None,
                                    show_added_by: false,
                                    compact: false,
                                    shift: 0.0,
                                    picked,
                                    picked_songs: &[],
                                },
                            );
                            rect = response.rect;
                            id = response.id;
                            if focused {
                                response.request_focus();
                            }
                        },
                    );
                    output.textures_delta.clear();
                    output
                };
                draw();
                let output = draw();
                let fills: Vec<_> = output
                    .shapes
                    .iter()
                    .filter_map(|shape| match &shape.shape {
                        egui::epaint::Shape::Rect(shape) if shape.rect == rect => Some(shape.fill),
                        _ => None,
                    })
                    .collect();
                // TIDAL's picked row is white at 10 % on dark themes and a
                // dark wash on light themes; a row focused by a click (no key
                // press) shows no hover fill of its own.
                let expected: Vec<Color32> = if picked {
                    vec![if palette.dark {
                        Color32::from_white_alpha(26)
                    } else {
                        Color32::from_black_alpha(14)
                    }]
                } else {
                    vec![]
                };
                assert_eq!(fills, expected);
                if focused {
                    assert!(ctx.memory(|memory| memory.has_focus(id)));
                }
                assert!(
                    output.shapes.iter().all(|shape| match &shape.shape {
                        egui::epaint::Shape::Rect(shape)
                            if shape.rect == rect || shape.rect == rect.expand(2.0) =>
                        {
                            shape.stroke == Stroke::NONE
                                && (shape.rect != rect
                                    || shape.corner_radius == CornerRadius::same(5))
                        }
                        _ => true,
                    }),
                    "row selection and focus must not add a border or change the row shape"
                );
                assert_eq!(rect.height(), theme::COMPACT_ROW_HEIGHT);
                assert!(app.actions.is_empty());
            }
        }
    }

    #[test]
    fn dragging_a_picked_row_carries_the_whole_selection() {
        let first = song("tidal:track:first");
        let second = song("tidal:track:second");
        let dragged = dragged_items(&second, true, &[first.clone(), second.clone()]);
        assert_eq!(
            dragged.iter().map(PlayableItem::uri).collect::<Vec<_>>(),
            [first.uri(), second.uri()],
            "the sidebar receives every selected row in table order"
        );
    }

    #[test]
    fn dragging_multiple_songs_labels_how_many() {
        let track = DragTrack {
            title: "Fitraten (VDJ Fly LoFi)".into(),
            image: None,
            items: vec![
                PlayableItem::Track(
                    Track {
                        name: "Kora Panna".into(),
                        ..Default::default()
                    }
                    .into(),
                ),
                PlayableItem::Track(
                    Track {
                        name: "Fitraten (VDJ Fly LoFi)".into(),
                        ..Default::default()
                    }
                    .into(),
                ),
            ],
            from: None,
            source_playlist: None,
        };
        assert_eq!(drag_label(Locale::English, &track), "2 items");
    }

    /// Runs `frames` frames of a screen 1200 wide with a menu opened by
    /// `menu` below a button and returns the widest content width it drew.
    fn menu_content_width(
        events: impl Fn(usize) -> Vec<egui::Event>,
        frames: usize,
        menu: impl Fn(&mut Ui, &Palette),
    ) -> f32 {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let palette = Palette::dark();
        let mut width = 0.0_f32;
        for frame in 0..frames {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1200.0, 800.0))),
                events: events(frame),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                let res = ui.allocate_response(vec2(100.0, 40.0), Sense::click());
                crate::ui::widgets::menu_popup(&res)
                    .open(true)
                    .frame(menu_frame(&palette))
                    .show(|ui| {
                        menu(ui, &palette);
                        width = ui.min_rect().width();
                    });
            });
            output.textures_delta.clear();
        }
        width
    }

    #[test]
    fn menus_size_to_their_widest_row_within_the_bounds() {
        let none = |_: usize| Vec::new();
        let short = menu_content_width(none, 4, |ui, palette| {
            menu_item(ui, palette, None, "Check for updates");
            menu_item(ui, palette, None, "Get Support");
        });
        assert_eq!(short, MENU_MIN_CONTENT, "a short menu is the minimum wide");
        let long = menu_content_width(none, 4, |ui, palette| {
            menu_item(ui, palette, None, "Get Support");
            menu_item(
                ui,
                palette,
                None,
                "A playlist named like a whole paragraph of text that goes on and on",
            );
        });
        assert_eq!(
            long, MENU_MAX_CONTENT,
            "a long title ellipsizes at the maximum"
        );
        let mid = menu_content_width(none, 4, |ui, palette| {
            menu_item(
                ui,
                palette,
                None,
                "Marketplace Terms and Conditions Apply Here",
            );
            menu_separator(ui, palette);
        });
        assert!(
            (MENU_MIN_CONTENT..=MENU_MAX_CONTENT).contains(&mid),
            "got {mid}"
        );
    }

    #[test]
    fn a_submenu_opened_on_a_wide_screen_is_not_stretched() {
        // Help's submenu: three short rows, opened by a click on its row.
        let click = |frame: usize| match frame {
            4 | 5 => vec![egui::Event::PointerButton {
                pos: pos2(40.0, 60.0),
                button: egui::PointerButton::Primary,
                pressed: frame == 4,
                modifiers: egui::Modifiers::NONE,
            }],
            _ => Vec::new(),
        };
        let widest = std::cell::Cell::new(0.0_f32);
        menu_content_width(click, 12, |ui, palette| {
            menu_submenu(ui, palette, None, "Help", |ui| {
                menu_item(ui, palette, None, "Check for updates");
                menu_item(ui, palette, None, "Keyboard shortcuts");
                menu_item(ui, palette, None, "Get Support");
                widest.set(ui.min_rect().width());
            });
        });
        let width = widest.get();
        assert!(width > 0.0, "the submenu must have opened");
        assert!(width < MENU_MAX_CONTENT, "the submenu is {width} wide");
    }

    #[test]
    fn menu_submenu_registers_focus_and_opens_from_keyboard() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let palette = Palette::dark();
        let mut child_rendered = false;
        let mut target_id = None;

        // Frame 1: secondary click to open context menu
        let input1 = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 400.0))),
            events: vec![egui::Event::PointerButton {
                pos: pos2(50.0, 50.0),
                button: egui::PointerButton::Secondary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        };
        let mut output1 = ctx.run_ui(input1, |ui| {
            let res = ui.allocate_response(vec2(100.0, 100.0), Sense::click());
            crate::ui::widgets::menu_popup(&res).open(true).show(|ui| {
                let prev_id = ui.next_auto_id();
                target_id = Some(prev_id);
                menu_submenu(ui, &palette, None, "Submenu", |ui| {
                    child_rendered = true;
                    ui.label("Child content");
                });
            });
        });
        output1.textures_delta.clear();

        let target_id = target_id.expect("context menu must be opened and render submenu button");
        assert!(!child_rendered, "submenu child must be closed initially");

        // Request keyboard focus onto the submenu button
        ctx.memory_mut(|mem| mem.request_focus(target_id));

        // Frame 2: trigger activation via Space key
        let input2 = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 400.0))),
            events: vec![egui::Event::Key {
                key: egui::Key::Space,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        };
        let mut output2 = ctx.run_ui(input2, |ui| {
            let res = ui.allocate_response(vec2(100.0, 100.0), Sense::click());
            crate::ui::widgets::menu_popup(&res).open(true).show(|ui| {
                menu_submenu(ui, &palette, None, "Submenu", |ui| {
                    child_rendered = true;
                    ui.label("Child content");
                });
            });
        });
        output2.textures_delta.clear();

        assert!(
            child_rendered,
            "menu_submenu must open child contents when Space is pressed while focused"
        );

        // Frame 3: toggle closed with Space, then reopen with Enter
        let input3 = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 400.0))),
            events: vec![egui::Event::Key {
                key: egui::Key::Space,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        };
        child_rendered = false;
        let mut output3 = ctx.run_ui(input3, |ui| {
            let res = ui.allocate_response(vec2(100.0, 100.0), Sense::click());
            crate::ui::widgets::menu_popup(&res).open(true).show(|ui| {
                menu_submenu(ui, &palette, None, "Submenu", |ui| {
                    child_rendered = true;
                    ui.label("Child content");
                });
            });
        });
        output3.textures_delta.clear();
        assert!(
            !child_rendered,
            "menu_submenu must close child contents when Space is pressed again"
        );

        // Frame 4: reopen with Enter
        let input4 = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 400.0))),
            events: vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        };
        child_rendered = false;
        let mut output4 = ctx.run_ui(input4, |ui| {
            let res = ui.allocate_response(vec2(100.0, 100.0), Sense::click());
            crate::ui::widgets::menu_popup(&res).open(true).show(|ui| {
                menu_submenu(ui, &palette, None, "Submenu", |ui| {
                    child_rendered = true;
                    ui.label("Child content");
                });
            });
        });
        output4.textures_delta.clear();
        assert!(
            child_rendered,
            "menu_submenu must open child contents when Enter is pressed while focused"
        );
    }

    /// Draws a settings row in a window `width` points wide with a control
    /// `control_width` points wide; returns the description's and the
    /// control's bounds.
    fn setting_row_bounds(
        width: f32,
        control_width: f32,
    ) -> (egui::accesskit::Rect, egui::accesskit::Rect) {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        crate::theme::install(&ctx);
        let palette = crate::theme::Palette::dark();
        // Long enough to wrap, as a translation of a short English line can be.
        let description = "Höhere Bitraten verbrauchen mehr Daten und Cache-Speicher, \
            besonders unterwegs, und brauchen länger, bis die Wiedergabe beginnt, wenn die \
            Verbindung langsam ist.";
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 600.0),
                )),
                ..Default::default()
            },
            |ui| {
                super::setting_row_sized(
                    ui,
                    &palette,
                    "Audioqualität",
                    description,
                    control_width,
                    |ui| {
                        let _ = ui.add_sized(
                            [control_width.max(40.0), 28.0],
                            egui::Button::new("The control"),
                        );
                    },
                );
            },
        );
        output.textures_delta.clear();
        let tree = output.platform_output.accesskit_update.unwrap();
        let bounds = |label: &str| {
            tree.nodes
                .iter()
                .find(|(_, node)| {
                    [node.label(), node.value()]
                        .into_iter()
                        .flatten()
                        .any(|text| text.starts_with(label))
                })
                .and_then(|(_, node)| node.bounds())
                .unwrap_or_else(|| panic!("{label} is drawn"))
        };
        (bounds("Höhere Bitraten"), bounds("The control"))
    }

    /// A settings row whose control is wider than the usual 260 points,
    /// like the audio quality choices, wraps its description before the
    /// control instead of running underneath it.
    #[test]
    fn a_setting_row_wraps_its_description_before_a_wide_control() {
        let (text, control) = setting_row_bounds(1000.0, 600.0);
        assert!(
            text.x1 <= control.x0,
            "the description ends at {} but the control starts at {}",
            text.x1,
            control.x0
        );
    }

    /// #574: in a narrow window a wide control leaves no room beside it,
    /// so it goes below the text rather than squeezing the text into a
    /// column one letter wide.
    #[test]
    fn a_setting_row_puts_a_control_that_leaves_no_room_below_its_text() {
        let (text, control) = setting_row_bounds(560.0, 600.0);
        assert!(
            text.width() >= super::SETTING_TEXT_MIN_WIDTH as f64,
            "the description is only {} points wide",
            text.width()
        );
        assert!(
            control.y0 >= text.y1,
            "the control starts at {} but the description ends at {}",
            control.y0,
            text.y1
        );
    }

    /// Ordinary controls stay beside the text while it has room, as they
    /// always did; only a window too narrow for both moves them below.
    #[test]
    fn an_ordinary_setting_row_keeps_its_control_beside_the_text() {
        let (below, beside) = setting_row_bounds(380.0, 0.0);
        assert!(
            beside.y0 >= below.y1,
            "a window too narrow for both puts the control below: {below:?} {beside:?}"
        );
        let (text, control) = setting_row_bounds(460.0, 0.0);
        // Stacked, the description would run under the control's column.
        assert!(
            text.x1 <= control.x0,
            "the control moved: description {text:?}, control {control:?}"
        );
    }

    /// Covers scaled to their pixels on the CPU are 1:1 on the GPU and are
    /// uploaded without mipmaps, which would add a third to every one.
    #[test]
    fn scaled_covers_are_uploaded_without_mipmaps() {
        assert_eq!(crate::images::COVER_TEXTURE.mipmap_mode, None);
        assert_eq!(
            crate::images::COVER_TEXTURE.minification,
            egui::TextureFilter::Linear
        );
        assert_eq!(
            crate::images::COVER_TEXTURE.magnification,
            egui::TextureFilter::Linear
        );
    }

    /// Artwork drawn as it is, possibly far larger than its place, is sampled
    /// through mipmaps: without them a 640 pixel cover on a 148 point card
    /// shows stair-stepped edges and grain.
    #[test]
    fn unscaled_covers_are_uploaded_with_mipmaps() {
        let ctx = egui::Context::default();
        egui_extras::install_image_loaders(&ctx);
        let mut encoded = std::io::Cursor::new(Vec::new());
        image::RgbImage::from_pixel(64, 64, image::Rgb([20, 30, 40]))
            .write_to(&mut encoded, image::ImageFormat::Png)
            .unwrap();
        let uri = "bytes://mipmapped-cover.png";
        ctx.include_bytes(uri, encoded.into_inner());
        let palette = theme::Palette::dark();
        let started = std::time::Instant::now();
        while !ctx
            .tex_manager()
            .read()
            .allocated()
            .any(|(_, meta)| meta.name == uri)
        {
            assert!(
                started.elapsed() < std::time::Duration::from_secs(10),
                "the cover never loaded"
            );
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(148.0, 148.0));
                paint_cover(ui, &palette, Some(uri), rect, 6.0, Icon::Disc, None);
            });
            output.textures_delta.clear();
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let manager = ctx.tex_manager();
        let manager = manager.read();
        let (_, meta) = manager
            .allocated()
            .find(|(_, meta)| meta.name == uri)
            .unwrap();
        assert_eq!(meta.options, crate::images::COVER_UNSCALED);
        assert_eq!(meta.options.mipmap_mode, Some(egui::TextureFilter::Linear));
    }

    fn card_payload(uri: &str) -> DragContext {
        DragContext {
            uri: uri.into(),
            title: "Some Album".into(),
            image: None,
        }
    }

    #[test]
    fn only_albums_and_playlists_can_be_copied_into_a_playlist() {
        assert!(card_payload("tidal:album:1").addable_to_playlist());
        assert!(card_payload("tidal:playlist:abc").addable_to_playlist());
        assert!(!card_payload("tidal:mix:abc").addable_to_playlist());
        assert!(!card_payload("tidal:artist:9").addable_to_playlist());
    }

    #[test]
    fn a_dragged_card_rides_the_pointer_as_a_chip() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let palette = Palette::dark();
        let frame = |ctx: &egui::Context, down: bool| {
            let mut input = egui::RawInput::default();
            input
                .events
                .push(egui::Event::PointerMoved(pos2(40.0, 40.0)));
            input.events.push(egui::Event::PointerButton {
                pos: pos2(40.0, 40.0),
                button: egui::PointerButton::Primary,
                pressed: down,
                modifiers: Default::default(),
            });
            let mut output = ctx.run_ui(input, |ui| {
                drag_ghost(ui.ctx(), &palette, Locale::English);
            });
            output.textures_delta.clear();
        };
        egui::DragAndDrop::set_payload(&ctx, card_payload("tidal:album:1"));
        frame(&ctx, true);
        assert!(
            ctx.memory(|memory| memory.area_rect(egui::Id::new("drag-ghost")))
                .is_some(),
            "the chip is drawn while the button is held"
        );
    }

    #[test]
    fn escape_abandons_a_drag() {
        let ctx = egui::Context::default();
        egui::DragAndDrop::set_payload(&ctx, card_payload("tidal:album:1"));
        let mut input = egui::RawInput::default();
        input.events.push(egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        });
        let mut output = ctx.run_ui(input, |ui| cancel_drag_on_escape(ui.ctx()));
        output.textures_delta.clear();
        assert!(!egui::DragAndDrop::has_any_payload(&ctx));
    }

    #[test]
    fn explicit_badge_stays_readable_on_light_luna_themes() {
        use crate::luna::dom::{DomOverlay, HostOverride, Style};
        let key = "test-explicit-badge";
        let crimson = Color32::from_rgb(138, 18, 72);
        let mut o = DomOverlay {
            version: 77,
            ..DomOverlay::default()
        };
        o.hosts.insert(
            key.into(),
            HostOverride {
                style: Style {
                    color: Some("rgb(138, 18, 72)".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        o.hosts.insert(
            format!("{key}-icon"),
            HostOverride {
                style: Style {
                    color: Some("rgb(138, 18, 72)".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        crate::ui::plugin_dom::test_overlay(Some(o));
        let mut light = Palette::light();
        light.secondary = crimson;
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let badge_rect = Rect::from_min_size(pos2(8.0, 8.0), vec2(16.0, 16.0));
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            paint_explicit_key(ui, &light, badge_rect, Some(key));
        });
        out.textures_delta.clear();
        let fill = out
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Rect(r) if r.rect == badge_rect => Some(r.fill),
                _ => None,
            })
            .expect("explicit badge rect");
        assert_ne!(
            fill, crimson,
            "badge fill must not match the themed crimson ink"
        );
        assert!(
            crate::ui::plugin_dom::contrast(fill, crimson) >= 2.0,
            "explicit badge fill {fill:?} and ink {crimson:?} must stay readable"
        );
        // Also verify `underlay::flush` does not re-tint the `<svg>` explicit
        // badge solid crimson when a theme applies `svg { color: crimson }`.
        let mut out2 = ctx.run_ui(egui::RawInput::default(), |ui| {
            paint_explicit_key(ui, &light, badge_rect, Some(key));
            crate::ui::plugin_dom::test_underlay_flush_single_svg(ui.ctx(), key, badge_rect);
        });
        out2.textures_delta.clear();
        let flushed_fill = out2
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Rect(r) if r.rect == badge_rect => Some(r.fill),
                _ => None,
            })
            .expect("explicit badge rect after underlay flush");
        assert_eq!(
            flushed_fill, fill,
            "underlay svg tinting must not overwrite the claimed explicit badge"
        );
        crate::ui::plugin_dom::test_overlay(None);
    }

    #[test]
    fn light_mode_camelot_submenu_section_arrows_and_combo_hover_keep_contrast() {
        use crate::luna::dom::{DomOverlay, HostOverride, Style};
        // 1. Unknown Camelot code uses dark-alpha pill & ink on Light mode.
        let (fill_light, ink_light) = camelot_colors("?", false);
        assert_eq!(fill_light, Color32::from_black_alpha(16));
        assert_eq!(ink_light, Color32::from_black_alpha(160));
        let (fill_dark, ink_dark) = camelot_colors("?", true);
        assert_eq!(fill_dark, Color32::from_white_alpha(20));
        assert_eq!(ink_dark, Color32::from_white_alpha(140));

        // 2. Submenu checks effective_menu_bg (light THEME_MENU over dark palette).
        let mut o = DomOverlay {
            version: 1,
            ..DomOverlay::default()
        };
        o.hosts.insert(
            crate::luna::dom_anchors::keys::THEME_MENU.into(),
            HostOverride {
                style: Style {
                    background_color: Some("rgb(245, 245, 247)".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        crate::ui::plugin_dom::test_overlay(Some(o));
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let mut sub_out = ctx.run_ui(egui::RawInput::default(), |ui| {
            menu_frame(&Palette::dark()).show(ui, |ui| {
                ui.set_width(MENU_MIN_CONTENT);
                menu_submenu(ui, &Palette::dark(), None, "Share", |_| {});
            });
        });
        sub_out.textures_delta.clear();
        crate::ui::plugin_dom::test_overlay(None);
        let share_ink = sub_out
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == "Share" => {
                    Some(t.galley.job.sections[0].format.color)
                }
                _ => None,
            })
            .expect("Share submenu label");
        assert!(
            crate::ui::plugin_dom::contrast(share_ink, Color32::from_rgb(245, 245, 247)) >= 4.5,
            "submenu label {share_ink:?} must contrast against effective_menu_bg"
        );

        // 3. Section header paging arrows in Light mode use dark-alpha circles.
        let light = Palette::light();
        let mut arrow_out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(500.0, 120.0))),
                ..Default::default()
            },
            |ui| {
                let _ = section_header_parts(ui, &light, "Albums", Some((true, false)), None, None);
            },
        );
        arrow_out.textures_delta.clear();
        let circles: Vec<Color32> = arrow_out
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Circle(c) if (c.radius - 12.0).abs() < 0.5 => Some(c.fill),
                _ => None,
            })
            .collect();
        assert_eq!(circles.len(), 2, "both section paging arrows drawn");
        for circle in circles {
            assert_eq!(
                (circle.r(), circle.g(), circle.b()),
                (0, 0, 0),
                "Light-mode shelf paging circle must use dark alpha, got {circle:?}"
            );
        }
    }

    #[test]
    fn underline_tabs_named_scrolls_horizontally_without_shifting_outer_vertical_scroll() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let palette = Palette::dark();
        let labels: Vec<String> = (1..=12).map(|i| format!("Category Tab {i}")).collect();
        let mut active = 0usize;
        let mut outer_y = 0.0f32;
        let mut initial_y = 0.0f32;

        // Frame 1: seed outer vertical scroll to 120 px with tab 0 active.
        let mut init_out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(260.0, 180.0))),
                ..Default::default()
            },
            |ui| {
                let out = egui::ScrollArea::vertical()
                    .id_salt("outer-vertical-scroll")
                    .vertical_scroll_offset(120.0)
                    .show(ui, |ui| {
                        ui.add_space(160.0);
                        let _ = underline_tabs_named(
                            ui,
                            &palette,
                            Locale::English,
                            "tabs-test",
                            &labels,
                            active,
                            &[],
                        );
                        ui.add_space(320.0);
                    });
                initial_y = out.state.offset.y;
            },
        );
        init_out.textures_delta.clear();

        // Frames 2-5: jump active tab to the far right (index 11) and back to 0,
        // confirming horizontal reveal works while outer vertical scroll stays fixed.
        let mut last_underline_left = None;
        for (step, next_active) in [11usize, 11, 0, 0].into_iter().enumerate() {
            active = next_active;
            let mut full = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(260.0, 180.0))),
                    ..Default::default()
                },
                |ui| {
                    let out = egui::ScrollArea::vertical()
                        .id_salt("outer-vertical-scroll")
                        .show(ui, |ui| {
                            ui.add_space(160.0);
                            let _ = underline_tabs_named(
                                ui,
                                &palette,
                                Locale::English,
                                "tabs-test",
                                &labels,
                                active,
                                &[],
                            );
                            ui.add_space(320.0);
                        });
                    outer_y = out.state.offset.y;
                },
            );
            full.textures_delta.clear();
            assert!(
                (outer_y - initial_y).abs() < 0.5,
                "changing horizontal tab to {active} shifted outer vertical scroll from {initial_y} to {outer_y}"
            );
            let underline_x = full.shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::Rect(r)
                    if r.fill == palette.text && (r.rect.height() - 2.0).abs() < 0.25 =>
                {
                    Some((r.rect.left(), r.rect.right()))
                }
                _ => None,
            });
            if step == 1 {
                let (l, r) = underline_x.expect("tab 11 underline painted");
                assert!(
                    l >= -1.0 && r <= 261.0,
                    "tab 11 underline ({l}..{r}) should be scrolled into horizontal viewport"
                );
                last_underline_left = Some(l);
            } else if step == 3 {
                let (l, r) = underline_x.expect("tab 0 underline painted");
                assert!(
                    (-1.0..=16.0).contains(&l) && r <= 261.0,
                    "tab 0 underline ({l}..{r}) should scroll back to left edge"
                );
                assert!(
                    last_underline_left.is_some_and(|prev| prev > l + 20.0),
                    "horizontal scroll should move between tab 11 and tab 0"
                );
            }
        }
    }

    #[test]
    fn musical_key_label_formats_standard_keys_and_setting_card_fill_supports_light() {
        assert_eq!(musical_key_label("A", "MAJOR"), "A");
        assert_eq!(musical_key_label("A", "MINOR"), "Am");
        assert_eq!(musical_key_label("CSharp", "MINOR"), "C#m");
        assert_eq!(musical_key_label("FSharp", "MAJOR"), "F#");
        assert_eq!(musical_key_label("Eb", "minor"), "Ebm");
        assert_eq!(musical_key_label("UNKNOWN", "MAJOR"), "-");
        assert_eq!(musical_key_label("C", "DORIAN"), "-");

        let dark = Palette::dark();
        let light = Palette::light();
        let themed_light = Palette {
            themed: true,
            ..light
        };
        assert_eq!(setting_card_fill(&dark), Color32::from_rgb(14, 14, 16));
        assert_eq!(setting_card_fill(&light), light.panel);
        assert_eq!(setting_card_fill(&themed_light), Color32::TRANSPARENT);
    }

    #[test]
    fn native_button_radius_respects_sharp_corners_and_restores_default() {
        struct ResetGuard;
        impl Drop for ResetGuard {
            fn drop(&mut self) {
                crate::native_theme::clear();
            }
        }
        let _guard = ResetGuard;
        assert_eq!(native_button_radius(20), CornerRadius::same(20));
        assert_eq!(native_button_radius(8), CornerRadius::same(8));

        let mono = crate::native_theme::presets::by_id("builtin:monospace-terminal").unwrap();
        let resolved = crate::native_theme::resolve(mono, true, 1).unwrap();
        crate::native_theme::set(Some(std::sync::Arc::new(resolved)));
        assert_eq!(native_button_radius(20), CornerRadius::ZERO);
        assert_eq!(native_button_radius(8), CornerRadius::ZERO);
        assert_eq!(native_button_radius(6), CornerRadius::ZERO);

        crate::native_theme::clear();
        assert_eq!(native_button_radius(20), CornerRadius::same(20));
    }

    #[test]
    fn paint_native_region_into_uses_fallback_fill_for_clear_glass_without_gpu() {
        let _no_gpu = super::super::backdrop::force(false);
        let light_bg = Color32::from_rgb(244, 244, 248);
        let variant = crate::native_theme::ThemeVariant {
            background: crate::native_theme::BackgroundSpec::Solid(light_bg),
            regions: crate::native_theme::RegionsSpec {
                cards: crate::native_theme::RegionGlassSpec {
                    fill: Some(light_bg),
                    opacity: 0.0,
                    blur_px: 16.0,
                    ..crate::native_theme::RegionGlassSpec::default()
                },
                ..crate::native_theme::RegionsSpec::default()
            },
            ..crate::native_theme::ThemeVariant::default()
        };
        let nt =
            crate::native_theme::resolve_variant("test:clear-glass".into(), &variant, false, 1);
        let reg = nt.region(crate::native_theme::RegionKind::Cards);
        assert!(reg.has_glass && reg.fill.a() < 24 && reg.fallback_fill.is_some());

        let ctx = egui::Context::default();
        let rect = Rect::from_min_size(pos2(10.0, 10.0), vec2(300.0, 180.0));
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let slot = ui.painter().add(egui::Shape::Noop);
            paint_native_region_into(
                ui,
                slot,
                rect,
                CornerRadius::same(12),
                crate::native_theme::RegionKind::Cards,
                &nt,
                Color32::WHITE,
                Stroke::NONE,
                egui::epaint::Shadow::NONE,
            );
        });
        out.textures_delta.clear();
        fn find_fill(shape: &egui::Shape, rect: Rect) -> Option<Color32> {
            match shape {
                egui::Shape::Vec(v) => v.iter().find_map(|s| find_fill(s, rect)),
                egui::Shape::Rect(r) if r.rect == rect && r.blur_width == 0.0 => Some(r.fill),
                _ => None,
            }
        }
        let fill = out
            .shapes
            .iter()
            .find_map(|c| find_fill(&c.shape, rect))
            .expect("painted clear-glass fallback fill");
        let [r, g, b, a] = fill.to_srgba_unmultiplied();
        assert!(a >= 235, "fallback fill must be near-opaque: {fill:?}");
        assert!(
            r > 150 && g > 150 && b > 150,
            "light clear-glass fallback must stay light, not solid black: rgba({r},{g},{b},{a})"
        );
    }

    #[test]
    fn paint_native_region_into_scales_fill_shadow_and_border_by_painter_opacity() {
        let fill_color = Color32::from_rgb(40, 80, 140);
        let edge_color = Color32::from_rgb(200, 120, 60);
        let shadow_color = Color32::from_black_alpha(120);
        let border = crate::native_theme::schema::BorderStyle::Accent {
            width: 2.0,
            color: Some(edge_color),
        };
        let variant = crate::native_theme::ThemeVariant {
            border,
            regions: crate::native_theme::RegionsSpec {
                dialog: Some(crate::native_theme::RegionGlassSpec {
                    fill: Some(fill_color),
                    opacity: 1.0,
                    ..crate::native_theme::RegionGlassSpec::default()
                }),
                ..crate::native_theme::RegionsSpec::default()
            },
            ..crate::native_theme::ThemeVariant::default()
        };
        let nt = crate::native_theme::resolve_variant("test:box-opacity".into(), &variant, true, 1);
        let rect = Rect::from_min_size(pos2(20.0, 20.0), vec2(240.0, 120.0));
        let shadow = egui::epaint::Shadow {
            offset: [0, 8],
            blur: 24,
            spread: 0,
            color: shadow_color,
        };
        let paint_at = |opacity: f32| {
            let ctx = egui::Context::default();
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.multiply_opacity(opacity);
                let slot = ui.painter().add(egui::Shape::Noop);
                paint_native_region_into(
                    ui,
                    slot,
                    rect,
                    CornerRadius::same(10),
                    crate::native_theme::RegionKind::Dialog,
                    &nt,
                    Color32::BLACK,
                    Stroke::NONE,
                    shadow,
                );
            });
            out.textures_delta.clear();
            let mut flat = Vec::new();
            fn walk(s: &egui::Shape, out: &mut Vec<egui::Shape>) {
                match s {
                    egui::Shape::Vec(v) => v.iter().for_each(|c| walk(c, out)),
                    egui::Shape::Noop => {}
                    other => out.push(other.clone()),
                }
            }
            out.shapes.iter().for_each(|c| walk(&c.shape, &mut flat));
            flat
        };

        assert!(
            paint_at(0.0).is_empty(),
            "zero painter opacity must emit no card shapes"
        );
        let half = paint_at(0.5);
        let expected_fill = nt
            .region(crate::native_theme::RegionKind::Dialog)
            .fill
            .gamma_multiply(0.5);
        let expected_shadow = shadow_color.gamma_multiply(0.5);
        let expected_border = edge_color.gamma_multiply(0.5);
        assert!(
            half.iter().any(|s| matches!(
                s,
                egui::Shape::Rect(r) if r.rect == rect && r.blur_width == 0.0 && r.fill == expected_fill
            )),
            "fill must scale once by 0.5 ({expected_fill:?}): {half:?}"
        );
        assert!(
            half.iter().any(|s| matches!(
                s,
                egui::Shape::Rect(r) if r.blur_width > 0.0 && r.fill == expected_shadow
            )),
            "shadow must scale once by 0.5 ({expected_shadow:?}): {half:?}"
        );
        assert!(
            half.iter().any(|s| matches!(
                s,
                egui::Shape::Rect(r) if r.stroke.width > 0.0 && r.stroke.color == expected_border
            )),
            "border must scale once by 0.5 ({expected_border:?}): {half:?}"
        );
    }

    #[test]
    fn search_field_scopes_native_box_to_header_and_focus_ring_uses_field_ink() {
        use crate::native_theme::boxes::{BoxSpec, BoxesSpec};
        use crate::native_theme::resolve::contrast_ratio;
        use crate::native_theme::schema::EdgeSpec;
        use crate::native_theme::{self, ThemeVariant};

        struct ResetGuard;
        impl Drop for ResetGuard {
            fn drop(&mut self) {
                native_theme::clear();
            }
        }
        let _guard = ResetGuard;

        const LIGHT_PILL: Color32 = Color32::from_rgb(245, 245, 248);
        let run = |with_border: bool, fill: Option<Color32>, look: SearchLook, rev: u64| {
            let variant = ThemeVariant {
                regions: crate::native_theme::RegionsSpec {
                    topbar: crate::native_theme::RegionGlassSpec {
                        fill: Some(Color32::from_rgb(245, 245, 248)),
                        opacity: 1.0,
                        ..crate::native_theme::RegionGlassSpec::default()
                    },
                    ..crate::native_theme::RegionsSpec::default()
                },
                boxes: BoxesSpec {
                    search: Some(BoxSpec {
                        fill,
                        border: with_border.then_some(EdgeSpec {
                            width: 2.0,
                            color: Color32::from_rgb(220, 40, 40),
                            sides: 15,
                        }),
                        ..BoxSpec::default()
                    }),
                    ..BoxesSpec::default()
                },
                ..ThemeVariant::default()
            };
            let nt = native_theme::resolve_variant("test:search-scope".into(), &variant, true, rev);
            let palette = nt.palette;
            native_theme::set(Some(std::sync::Arc::new(nt)));

            let ctx = egui::Context::default();
            theme::install(&ctx);
            let id = egui::Id::new(("search-scope-field", rev, format!("{look:?}")));
            let mut q = String::from("abc");
            let mut shapes = Vec::new();
            for frame in 0..2 {
                let mut out = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(
                            egui::Pos2::ZERO,
                            vec2(400.0, 120.0),
                        )),
                        ..Default::default()
                    },
                    |ui| {
                        let resp = search_field_in(
                            ui,
                            &palette,
                            Locale::English,
                            id,
                            &mut q,
                            "Search",
                            260.0,
                            look,
                        );
                        if frame == 0 {
                            resp.request_focus();
                        }
                    },
                );
                out.textures_delta.clear();
                shapes = out.shapes;
            }
            let mut rects = Vec::new();
            let mut texts = Vec::new();
            fn walk(
                s: &egui::Shape,
                rects: &mut Vec<egui::epaint::RectShape>,
                texts: &mut Vec<Color32>,
            ) {
                match s {
                    egui::Shape::Vec(v) => v.iter().for_each(|c| walk(c, rects, texts)),
                    egui::Shape::Rect(r) => rects.push(r.clone()),
                    egui::Shape::Text(t) => {
                        let color = t.override_text_color.unwrap_or_else(|| {
                            t.galley
                                .job
                                .sections
                                .first()
                                .map(|sec| sec.format.color)
                                .filter(|c| *c != Color32::PLACEHOLDER)
                                .unwrap_or(t.fallback_color)
                        });
                        texts.push(color);
                    }
                    _ => {}
                }
            }
            shapes
                .iter()
                .for_each(|c| walk(&c.shape, &mut rects, &mut texts));
            (palette, rects, texts)
        };

        // 1. Header field gets boxes.search fill AND a readable (dark) 1px focus ring.
        let (_, header_rects, _) = run(false, Some(LIGHT_PILL), SearchLook::Header, 1);
        assert!(
            header_rects.iter().any(|r| r.fill == LIGHT_PILL),
            "header search field must paint boxes.search fill"
        );
        let focus_stroke = header_rects
            .iter()
            .find(|r| (r.stroke.width - 1.0).abs() < 0.01 && r.rect.width() >= 259.0)
            .expect("focused borderless header search must draw 1px focus ring");
        assert!(
            contrast_ratio(focus_stroke.stroke.color, LIGHT_PILL) >= 4.5,
            "header focus ring {:?} must contrast against light boxes.search pill",
            focus_stroke.stroke.color
        );

        // 2. Non-header fields (`Pill` and `CHOOSER_SEARCH`) do NOT take boxes.search fill or topbar ink.
        for (idx, other) in [SearchLook::Pill, CHOOSER_SEARCH].into_iter().enumerate() {
            for (sub, fill) in [Some(LIGHT_PILL), None].into_iter().enumerate() {
                let (palette, rects, texts) = run(false, fill, other, 10 + (idx * 2 + sub) as u64);
                assert!(
                    !rects.iter().any(|r| r.fill == LIGHT_PILL),
                    "non-header search {other:?} must not paint topbar boxes.search fill"
                );
                assert!(
                    texts
                        .iter()
                        .any(|&c| contrast_ratio(c, palette.window) >= 4.5),
                    "non-header search {other:?} text {texts:?} must contrast against dark local palette {:?}",
                    palette.window
                );
            }
        }

        // 3. Header field whose own boxes.search has a border suppresses the duplicate 1px focus ring.
        let (_, bordered_rects, _) = run(true, Some(LIGHT_PILL), SearchLook::Header, 20);
        assert!(
            !bordered_rects
                .iter()
                .any(|r| (r.stroke.width - 1.0).abs() < 0.01 && r.rect.width() >= 259.0),
            "boxes.search with its own border must suppress the 1px focus ring"
        );
    }

    #[test]
    fn dj_key_display_matches_tidal_plain_standard_keys_and_styles_camelot_pills() {
        use crate::luna::dom::{DomOverlay, HostOverride, Style};
        use crate::luna::dom_anchors::keys::row_cell;

        let item = PlayableItem::Track(
            Track {
                id: Some("k1".into()),
                uri: "tidal:track:k1".into(),
                name: "Keyed Track".into(),
                duration_ms: 200_000,
                audio_analysis: Some(crate::api::models::AudioAnalysis {
                    bpm: Some(128),
                    key: Some("B".into()),
                    key_scale: Some("MINOR".into()),
                }),
                ..Default::default()
            }
            .into(),
        );
        let context = RowContext::Queue;

        let render = |alphanumeric: bool, overlay: Option<DomOverlay>| {
            crate::ui::plugin_dom::test_overlay(overlay);
            let mut app = test_app();
            app.backend.shutdown();
            app.settings.audio_metadata = true;
            app.settings.alphanumeric_keys = alphanumeric;
            let ctx = egui::Context::default();
            theme::install(&ctx);
            theme::apply(&ctx, &app.palette);
            let mut rects: Vec<egui::epaint::RectShape> = Vec::new();
            let mut texts: Vec<(String, Color32)> = Vec::new();
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1500.0, 520.0))),
                    ..Default::default()
                },
                |ui| {
                    with_dj_columns(|| {
                        track_row(
                            ui,
                            &mut app,
                            TrackRow {
                                index: 0,
                                number: Some(1),
                                item: &item,
                                context: &context,
                                show_cover: false,
                                numbered: true,
                                show_album: true,
                                added_at: None,
                                show_added: false,
                                added_by: None,
                                show_added_by: false,
                                compact: false,
                                shift: 0.0,
                                picked: false,
                                picked_songs: &[],
                            },
                        );
                    });
                },
            );
            output.textures_delta.clear();
            fn walk(
                s: &egui::Shape,
                rects: &mut Vec<egui::epaint::RectShape>,
                texts: &mut Vec<(String, Color32)>,
            ) {
                match s {
                    egui::Shape::Vec(v) => v.iter().for_each(|c| walk(c, rects, texts)),
                    egui::Shape::Rect(r) => rects.push(r.clone()),
                    egui::Shape::Text(t) => {
                        let color = t.override_text_color.unwrap_or_else(|| {
                            t.galley
                                .job
                                .sections
                                .first()
                                .map(|sec| sec.format.color)
                                .filter(|c| *c != Color32::PLACEHOLDER)
                                .unwrap_or(t.fallback_color)
                        });
                        texts.push((t.galley.text().to_string(), color));
                    }
                    _ => {}
                }
            }
            output
                .shapes
                .iter()
                .for_each(|c| walk(&c.shape, &mut rects, &mut texts));
            let palette = app.palette;
            crate::ui::plugin_dom::test_overlay(None);
            (palette, rects, texts)
        };

        let find_pill = |rects: &[egui::epaint::RectShape]| {
            rects
                .iter()
                .find(|r| (r.rect.height() - 20.0).abs() < 0.5 && r.rect.width() <= 36.0)
                .cloned()
        };
        let find_text = |texts: &[(String, Color32)], needle: &str| {
            texts
                .iter()
                .find(|(t, _)| t == needle)
                .map(|(_, c)| *c)
                .unwrap_or_else(|| panic!("missing text {needle:?} in {texts:?}"))
        };

        // 1. Standard musical keys (Alphanumeric keys OFF): plain monochrome text, no colored pill.
        let (palette, plain_rects, plain_texts) = render(false, None);
        assert!(
            find_pill(&plain_rects).is_none(),
            "standard musical keys must not draw a colored Camelot pill"
        );
        assert_eq!(find_text(&plain_texts, "Bm"), palette.text);

        // 2. Camelot keys ON (default): colored insight purple pill for 10A.
        let (_, default_rects, default_texts) = render(true, None);
        let default_pill = find_pill(&default_rects).expect("Camelot pill drawn");
        assert_eq!(default_pill.fill, Color32::from_rgb(30, 0, 51));
        assert_eq!(
            find_text(&default_texts, "10A"),
            Color32::from_rgb(194, 110, 255)
        );

        // 3. TidaLuna CSS `filter: grayscale(1)` on `[data-test="track-row-key"]` makes the pill monochrome.
        let mut grey_overlay = DomOverlay {
            version: 1,
            ..DomOverlay::default()
        };
        grey_overlay.hosts.insert(
            row_cell("queue", 0, "key"),
            HostOverride {
                style: Style {
                    filter: Some("grayscale(1)".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        let (_, grey_rects, grey_texts) = render(true, Some(grey_overlay));
        let grey_pill = find_pill(&grey_rects).expect("grayscale Camelot pill drawn");
        let [fr, fg, fb, _] = grey_pill.fill.to_srgba_unmultiplied();
        assert!(
            fr == fg && fg == fb,
            "pill fill should be monochrome: {fr},{fg},{fb}"
        );
        let [tr, tg, tb, _] = find_text(&grey_texts, "10A").to_srgba_unmultiplied();
        assert!(
            tr == tg && tg == tb,
            "pill ink should be monochrome: {tr},{tg},{tb}"
        );

        // 4. Direct CSS styling on `key-pill` overrides fill, ink, and corner radius.
        let mut pill_overlay = DomOverlay {
            version: 1,
            ..DomOverlay::default()
        };
        pill_overlay.hosts.insert(
            row_cell("queue", 0, "key-pill"),
            HostOverride {
                style: Style {
                    background_color: Some("rgb(40, 40, 42)".into()),
                    color: Some("rgb(228, 228, 231)".into()),
                    border_radius: Some("4px".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        let (_, styled_rects, styled_texts) = render(true, Some(pill_overlay));
        let styled_pill = find_pill(&styled_rects).expect("styled Camelot pill drawn");
        assert_eq!(styled_pill.fill, Color32::from_rgb(40, 40, 42));
        assert_eq!(styled_pill.corner_radius, CornerRadius::same(4));
        assert_eq!(
            find_text(&styled_texts, "10A"),
            Color32::from_rgb(228, 228, 231)
        );

        // 5. TIDAL `--market-pill-insight-variant-*` CSS tokens recolor the Camelot pill.
        let mut var_overlay = DomOverlay {
            version: 1,
            ..DomOverlay::default()
        };
        var_overlay.vars.insert(
            "--market-pill-insight-variant-background-color".into(),
            "#222224".into(),
        );
        var_overlay.vars.insert(
            "--market-pill-insight-variant-text-color".into(),
            "#f0f0f2".into(),
        );
        let (_, var_rects, var_texts) = render(true, Some(var_overlay));
        let var_pill = find_pill(&var_rects).expect("token-styled Camelot pill drawn");
        assert_eq!(var_pill.fill, Color32::from_rgb(0x22, 0x22, 0x24));
        assert_eq!(
            find_text(&var_texts, "10A"),
            Color32::from_rgb(0xf0, 0xf0, 0xf2)
        );
    }
}
