//! What CSS puts on a plugin's box beside its fill, pictures and border:
//! every layer of its `box-shadow`, its `outline`, what its `filter` makes of
//! the box and all it holds, and the colours of its scroll bar.

use std::sync::Arc;

use egui::{Color32, LayerId, Rect, Shape};

use super::{Cx, Edges, box_shape, corners_u8, css};
use crate::luna::dom::Style;
use crate::ui::plugin_dom::{self, ShapeFilter};
use crate::ui::shadow_shader;
use crate::ui::theme_layout::{self, BoxShadowLayer};

/// The layers of a box's `box-shadow`, the first on top.
pub(super) struct Shadows(Vec<BoxShadowLayer>);

impl Shadows {
    /// A layer that names no colour takes `current`, the words' own.
    pub(super) fn of(style: &Style, font: f32, current: Color32, cx: &Cx) -> Self {
        let value = style.box_shadow.as_deref();
        let layers = theme_layout::box_shadows_in(value, cx.vars, cx.viewport, font, current);
        Self(layers)
    }

    /// Whether any lies inside the box (`inset`), or any round it.
    pub(super) fn any(&self, inset: bool) -> bool {
        self.0.iter().any(|l| l.inset == inset)
    }

    /// Those round the box `r`, for a place under it.
    pub(super) fn outside(&self, r: Rect, radii: [f32; 4], opacity: f32) -> Shape {
        let layers = self.0.iter().rev().filter(|l| !l.inset);
        let shape = |l: &BoxShadowLayer| {
            // The rings of the first kind only grow.
            if l.spread >= 0.0 {
                Some(plugin_dom::outer_shadow_shape_f32(r, radii, l.shadow()))
            } else {
                shadow_shader::outer_shape(r, corners_u8(radii), l, by_shader(opacity))
            }
        };
        Shape::Vec(layers.filter_map(shape).collect())
    }

    /// Those in `r`, the box inside its border, for a place over its fill
    /// and under what it holds.
    pub(super) fn inside(&self, r: Rect, radii: [f32; 4], opacity: f32) -> Shape {
        let layers = self.0.iter().rev().filter(|l| l.inset);
        let corners = corners_u8(radii);
        let shape = |l| shadow_shader::inset_shape(r, corners, l, by_shader(opacity));
        Shape::Vec(layers.filter_map(shape).collect())
    }
}

/// The painter fades every shape but the shader's by itself.
fn by_shader(opacity: f32) -> f32 {
    if shadow_shader::available() {
        opacity
    } else {
        1.0
    }
}

/// The ring an `outline` draws round the box `r`.
pub(super) fn outline(
    style: &Style,
    r: Rect,
    radii: [f32; 4],
    rot: f32,
    font: f32,
    current: Color32,
    cx: &Cx,
) -> Option<Shape> {
    let value = css::resolve_vars_cow(style.outline.as_deref()?, cx.vars);
    let (width, colour, dash) = plugin_dom::outline_of(&value, font, cx.viewport, current)?;
    let out = width + cx.len(&style.outline_offset, font, 0.0).unwrap_or(0.0);
    let r = r.expand(out);
    let edges = Edges {
        widths: [width; 4],
        colours: [colour; 4],
        dash,
    };
    // A square corner stays one.
    let radii = radii.map(|c| if c > 0.0 { (c + out).max(0.0) } else { 0.0 });
    r.is_positive()
        .then(|| box_shape(r, radii, None, Some(edges), rot))
}

/// A box's `filter`, over everything drawn in `layer` since `from`.
pub(super) struct Filter {
    filter: ShapeFilter,
    layer: LayerId,
    from: usize,
}

impl Filter {
    /// `None` where it changes no colour (a blur is drawn with the words and
    /// pictures themselves).
    pub(super) fn begin(ui: &egui::Ui, style: &Style, font: f32, cx: &Cx) -> Option<Self> {
        let value = css::resolve_vars_cow(style.filter.as_deref()?, cx.vars);
        let layer = ui.layer_id();
        Some(Self {
            filter: ShapeFilter::parse(&value, font, cx.viewport)?,
            layer,
            from: ui.ctx().graphics_mut(|g| g.entry(layer).next_idx().0),
        })
    }

    pub(super) fn end(&self, ui: &egui::Ui, radii: [f32; 4]) {
        let corners = corners_u8(radii);
        ui.ctx().graphics_mut(|g| {
            let list = g.entry(self.layer);
            for i in self.from..list.next_idx().0 {
                list.mutate_shape(egui::layers::ShapeIdx(i), |c| {
                    self.filter.apply(&mut c.shape, corners);
                });
            }
        });
    }
}

/// `scrollbar-color`: the bar's and its track's colours, for the scroll area
/// drawn next in `ui`. Returns the style to go back to, for what is in it and
/// after it.
pub(super) fn bar_colours(ui: &mut egui::Ui, style: &Style, cx: &Cx) -> Option<Arc<egui::Style>> {
    let value = css::resolve_vars_cow(style.scrollbar_color.as_deref()?, cx.vars);
    let mut colours = css::words_iter(&value).map_while(css::color);
    let (thumb, track) = (colours.next()?, colours.next()?);
    let before = Arc::clone(ui.style());
    let visuals = ui.visuals_mut();
    let widgets = &mut visuals.widgets;
    for w in [
        &mut widgets.inactive,
        &mut widgets.hovered,
        &mut widgets.active,
    ] {
        w.fg_stroke.color = thumb;
    }
    visuals.extreme_bg_color = track;
    // A bar with colours of its own is there while there is more to see.
    let bar = &mut ui.spacing_mut().scroll;
    bar.dormant_handle_opacity = 1.0;
    bar.active_handle_opacity = 1.0;
    bar.interact_handle_opacity = 1.0;
    bar.dormant_background_opacity = 1.0;
    bar.active_background_opacity = 1.0;
    bar.interact_background_opacity = 1.0;
    Some(before)
}

#[cfg(test)]
#[path = "box_effects_tests.rs"]
mod tests;
