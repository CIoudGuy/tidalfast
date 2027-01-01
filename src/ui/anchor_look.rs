//! One look per anchor: what the theme cascade makes of a native part's
//! TIDAL element, read through one API.
//!
//! A native part that has a TIDAL anchor (a sidebar row, the play queue, a
//! menu, a pill) asks [`anchor_look`] for its anchor's whole box (fill,
//! gradients and pictures, borders, corners, shadows, opacity, text colour,
//! size and weight, icon fill, padding, scale and translation) instead of
//! reading one property at a time, and [`paint_anchor_box`] paints the box
//! under the part's own content and hands the look back for its words and
//! icons. The anchor carries the part's state as TIDAL's element does
//! (`_selected_`, `_activeButton_`, `aria-pressed`, `[disabled]`), and the
//! pointer's `:hover` reaches it through the bridge's hover events, so the
//! look is always the one for the state the part is in. Read once per
//! overlay version and anchor (an overlay changes with every state the
//! runtime reports), never per frame. `None` while Luna is off or no theme
//! styles the anchor: the part keeps the app's own look, so with no theme
//! nothing changes.

use std::sync::Arc;

use egui::{Color32, CornerRadius, Rect};

use super::{css, host, host_moved, moving, on, own_fill, style_color, viewport};
use crate::luna::dom::{HostOverride, Style};

/// The anchor a look was read for. Every look compares alike in it.
#[derive(Clone, Debug, Default)]
pub struct LookKey(Option<Arc<str>>);

impl PartialEq for LookKey {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// CSS border line style per side.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BorderStyle {
    #[default]
    None,
    Solid,
    Dashed,
    Dotted,
    Double,
}

/// Full 4-side border description (top, right, bottom, left): widths, colors,
/// and styles.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BorderSides {
    pub widths: [f32; 4],
    pub colors: [Color32; 4],
    pub styles: [BorderStyle; 4],
}

impl BorderSides {
    /// Uniform solid border on all four sides, if applicable.
    pub fn uniform_solid(&self) -> Option<(f32, Color32)> {
        let w = self.widths[0];
        let c = self.colors[0];
        let all_w = w > 0.0 && self.widths.iter().all(|v| (*v - w).abs() < 0.01);
        let all_c = c.a() > 0 && self.colors.iter().all(|v| *v == c);
        let all_s = self.styles.iter().all(|s| *s == BorderStyle::Solid);
        (all_w && all_c && all_s).then_some((w, c))
    }

    /// Solid border where all visible sides share one colour.
    pub fn uniform_color_solid(&self) -> Option<([f32; 4], Color32)> {
        let mut color: Option<Color32> = None;
        let mut out_w = [0.0f32; 4];
        for (out, ((&w, &style), &col)) in out_w
            .iter_mut()
            .zip(self.widths.iter().zip(&self.styles).zip(&self.colors))
        {
            if w > 0.0 && style != BorderStyle::None && col.a() > 0 {
                if style != BorderStyle::Solid {
                    return None;
                }
                match color {
                    None => color = Some(col),
                    Some(c) if c != col => return None,
                    Some(_) => {}
                }
                *out = w;
            }
        }
        color.map(|c| (out_w, c))
    }

    /// Whether at least one side has positive width, visible style, and non-zero alpha.
    pub fn has_visible_side(&self) -> bool {
        (0..4).any(|i| {
            self.widths[i] > 0.0 && self.styles[i] != BorderStyle::None && self.colors[i].a() > 0
        })
    }

    /// Helper for a solid border with one colour across `widths`.
    pub fn solid(widths: [f32; 4], color: Color32) -> Self {
        Self {
            widths,
            colors: [color; 4],
            styles: widths.map(|w| {
                if w > 0.0 {
                    BorderStyle::Solid
                } else {
                    BorderStyle::None
                }
            }),
        }
    }
}

/// Lazy corner radius specification resolved against a painted box's smaller
/// dimension: `pct * min(rect.width(), rect.height()) + px`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CornerSpec {
    pub pct: f32,
    pub px: f32,
}

/// Lazy CSS `translate()` specification resolved against a painted box's
/// dimensions: `vec2(pct_x * rect.width() + px_x, pct_y * rect.height() + px_y)`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TranslateSpec {
    pub pct_x: f32,
    pub px_x: f32,
    pub pct_y: f32,
    pub px_y: f32,
}

/// Everything a theme's rules give one anchor, resolved.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AnchorLook {
    /// The anchor, for [`AnchorLook::claim`].
    pub key: LookKey,
    /// The box's `background-color` (with its backdrop filter's veil folded
    /// in where the filter is not drawn, see [`super::super::backdrop`]).
    /// `Some(TRANSPARENT)` when the theme clears the part's own fill
    /// (`background: none`, `background-color: transparent`).
    pub fill: Option<Color32>,
    /// The box's `backdrop-filter`, drawn under its fill (only where
    /// backdrop filters are drawn).
    pub backdrop: Option<Arc<super::super::backdrop::Backdrop>>,
    /// The gradient a native theme's own box has in the place of its fill.
    pub ramp: Option<Arc<super::super::theme_gradient::Angled>>,
    /// The box has layers beyond its fill: `background-image` gradients and
    /// pictures, `::before` / `::after` boxes, frosted glass or a uniform
    /// border (painted by [`super::paint_host_layers_rounded`]).
    pub layers: bool,
    /// The theme's corners, one to four.
    pub corners: Option<CornerRadius>,
    /// Lazy percentage / `calc()` corner radii (`nw`, `ne`, `se`, `sw`)
    /// resolved against the actual painted `Rect` when `border-radius` has
    /// `< 50%` percentages without explicit CSS `width`/`height`.
    pub corners_spec: Option<[CornerSpec; 4]>,
    /// A border on some sides only (`border-width: 0 0 1px 0`), top right
    /// bottom left, and its colour (painted with the layers, as a border on
    /// all four sides is).
    pub sides: Option<([f32; 4], Color32)>,
    /// Full 4-side border widths, colors, and styles (including `dashed`,
    /// `dotted`, `double`, and per-side colors).
    pub sides_styled: Option<BorderSides>,
    /// `border-image` gradient with its 4-side border widths (`[t, r, b, l]`).
    pub border_image: Option<([f32; 4], Arc<super::super::theme_gradient::Angled>)>,
    /// The first outer `box-shadow` layer.
    pub shadow: Option<egui::epaint::Shadow>,
    /// The first inset `box-shadow` layer: colour, blur, spread (the cotton
    /// candy family's glow inside the selected navigation pill).
    pub glow: Option<(Color32, f32, f32)>,
    /// All parsed CSS `box-shadow` layers (outer and inset) in declaration
    /// order with full floating-point offsets, blur, and spread.
    pub box_shadows: Vec<super::super::theme_layout::BoxShadowLayer>,
    /// All parsed CSS `text-shadow` layers in declaration order.
    pub text_shadow: Vec<super::super::theme_layout::TextShadowLayer>,
    /// The box's `opacity`.
    pub opacity: Option<f32>,
    /// The colour of the box's words.
    pub text: Option<Color32>,
    /// A rule leaves the words the colour around them (`color: inherit`,
    /// or a variable the theme never defines).
    pub text_inherits: bool,
    /// The colour of the box's icons: its `fill`, else its words' colour.
    pub icon: Option<Color32>,
    /// The words' size in points and weight.
    pub font_size: Option<f32>,
    pub font_weight: Option<u16>,
    /// `text-transform: uppercase` (`Some(false)` for `none`).
    pub uppercase: Option<bool>,
    /// The box's `padding`, top right bottom left, in points.
    pub padding: Option<[f32; 4]>,
    /// The box's `transform: scale()` (and its `scale`, which the runtime
    /// folds into the `transform`): every scale in it, multiplied.
    pub scale: Option<f32>,
    /// The box's `transform: translate()` fixed-length component.
    pub translate: egui::Vec2,
    /// Lazy percentage / `calc()` `translate()` component resolved against the
    /// painted box's actual `Rect` width and height.
    pub translate_spec: Option<TranslateSpec>,
}

impl AnchorLook {
    /// The part that asks paints the anchor's box fill from this look itself,
    /// so it is not painted for it.
    pub fn claim_fill(&self) {
        if let Some(key) = &self.key.0 {
            super::underlay::claim_fill_of(key);
        }
    }

    /// The part that asks paints the anchor's borders/glow from this look itself.
    pub fn claim_border(&self) {
        if let Some(key) = &self.key.0 {
            super::underlay::claim_border_of(key);
        }
    }

    /// The part that asks paints the anchor's box layers from this look itself.
    pub fn claim_layers(&self) {
        if let Some(key) = &self.key.0 {
            super::underlay::claim_layers_of(key);
        }
    }

    /// The part that asks paints the anchor's box from this look itself,
    /// so it is not painted for it (the pass-end painter of unclaimed boxes).
    pub fn claim(&self) {
        if let Some(key) = &self.key.0 {
            super::underlay::claim_key(key);
        }
    }

    /// The look paints a box: a fill, layers, a border or a shadow. Pure
    /// predicate: querying does not claim the anchor's box.
    pub fn paints_box(&self) -> bool {
        self.fill.is_some()
            || self.ramp.is_some()
            || self.backdrop.is_some()
            || self.layers
            || self.sides.is_some()
            || self.sides_styled.is_some()
            || self.border_image.is_some()
            || self.shadow.is_some()
            || self.glow.is_some()
            || !self.box_shadows.is_empty()
    }

    /// Whether the look has any outer `box-shadow` layer.
    pub fn has_outer_shadow(&self) -> bool {
        self.shadow.is_some() || self.box_shadows.iter().any(|l| !l.inset)
    }

    /// Whether the look has any inset `box-shadow` layer.
    pub fn has_inset_shadow(&self) -> bool {
        self.glow.is_some() || self.box_shadows.iter().any(|l| l.inset)
    }

    /// The part's corners: the theme's, else `native`.
    pub fn corners_or(&self, native: CornerRadius) -> CornerRadius {
        self.corners.unwrap_or(native)
    }

    /// Resolves the box's corners against its actual painted `Rect`, evaluating
    /// any lazy percentage / `calc()` `< 50%` `border-radius` spec.
    pub fn corners_for(&self, r: Rect, native: CornerRadius) -> CornerRadius {
        if let Some(specs) = self.corners_spec {
            let reference = r.width().min(r.height()).max(0.0);
            let eval = |s: CornerSpec| (s.pct * reference + s.px).clamp(0.0, 255.0).round() as u8;
            return CornerRadius {
                nw: eval(specs[0]),
                ne: eval(specs[1]),
                se: eval(specs[2]),
                sw: eval(specs[3]),
            };
        }
        self.corners.unwrap_or(native)
    }

    /// Resolves the box's `transform: translate()` against its painted `Rect`.
    pub fn translate_for(&self, r: Rect) -> egui::Vec2 {
        match self.translate_spec {
            Some(s) => egui::vec2(s.pct_x * r.width() + s.px_x, s.pct_y * r.height() + s.px_y),
            None => self.translate,
        }
    }

    /// Whether the look carries any translation (fixed or percentage-based).
    pub fn has_translate(&self) -> bool {
        self.translate != egui::Vec2::ZERO || self.translate_spec.is_some()
    }

    /// The theme's padding (top, right, bottom, left), for a part that
    /// lays the box out by it.
    pub fn pad(&self) -> Option<[f32; 4]> {
        if let Some(key) = &self.key.0 {
            super::underlay::claim_layout_of(key);
        }
        self.padding
    }

    /// How far the theme moves the box, for a part that moves it itself.
    pub fn moved(&self) -> egui::Vec2 {
        if let Some(key) = &self.key.0 {
            super::underlay::claim_transform_of(key);
        }
        self.translate
    }

    /// The fill to draw instead of the part's own `native` one: the theme's
    /// (see-through when it clears it), else the native fill. Claims fill only.
    pub fn fill_or(&self, native: Color32) -> Color32 {
        self.claim_fill();
        self.fill.unwrap_or(native)
    }

    /// The words' colour: the theme's, else `native`.
    pub fn text_or(&self, native: Color32) -> Color32 {
        self.words().unwrap_or(native)
    }

    /// The colour of the box's words, for a part that colours them itself.
    pub fn words(&self) -> Option<Color32> {
        if let Some(key) = &self.key.0 {
            super::underlay::claim_words_of(key);
        }
        self.text
    }

    /// The icons' colour: the theme's, else `native`.
    pub fn icon_or(&self, native: Color32) -> Color32 {
        self.icon.unwrap_or(native)
    }
}

/// The look a theme gives anchor `key` in the state it has now, read once
/// per overlay version. `None` while Luna is off, the anchor is hidden, or
/// no theme rule styles it.
pub fn anchor_look(key: &str) -> Option<Arc<AnchorLook>> {
    if !on() {
        return None;
    }
    let vp = viewport();
    super::underlay::quiet(|| {
        super::with(|s| {
            let version = s.overlay.version;
            if s.theme_boxes
                .as_ref()
                .is_none_or(|(v, at, _)| *v != version || *at != vp)
            {
                s.theme_boxes = Some((version, vp, super::ThemeBoxes::default()));
            }
            if let Some(hit) = s
                .theme_boxes
                .as_ref()
                .and_then(|(_, _, b)| b.looks.get(key).cloned())
            {
                return hit;
            }
            let made = if let Some(h) = s.host(key) {
                let hash = super::hash_host(h);
                let reused = s
                    .theme_boxes
                    .as_ref()
                    .and_then(|(_, _, b)| b.looks_by_hash.get(&hash))
                    .and_then(|(sample, tmpl)| (s.host(sample) == Some(h)).then(|| tmpl.clone()));
                let tmpl = match reused {
                    Some(tmpl) => tmpl,
                    None => {
                        let parsed = look_of(h, &s.vars, vp);
                        if let Some((_, _, b)) = s.theme_boxes.as_mut() {
                            b.looks_by_hash
                                .entry(hash)
                                .or_insert_with(|| (key.to_string(), parsed.clone()));
                        }
                        parsed
                    }
                };
                tmpl.map(|mut look| {
                    look.key = LookKey(Some(Arc::from(key)));
                    Arc::new(look)
                })
            } else {
                None
            };
            if let Some((_, _, b)) = s.theme_boxes.as_mut() {
                b.looks.insert(key.to_string(), made.clone());
            }
            made
        })
    })
}

/// [`anchor_look`] for one host's override.
/// Runs inside the bridge's state: nothing here may reach it again.
pub(super) fn look_of(
    h: &HostOverride,
    vars: &std::collections::BTreeMap<String, String>,
    viewport: [f32; 2],
) -> Option<AnchorLook> {
    if h.hidden() {
        return None;
    }
    let s = &h.style;
    let cleared = || {
        // `background: none` beside no fill of its own clears the part's.
        s.background_image
            .as_deref()
            .is_some_and(|v| {
                v.trim()
                    .trim_end_matches("!important")
                    .trim()
                    .eq_ignore_ascii_case("none")
            })
            .then_some(Color32::TRANSPARENT)
    };
    let backdrop = super::backdrop_of(h, vars).map(Arc::new);
    // Over a backdrop filter it draws, the box's fill is the theme's.
    let fill = if backdrop.is_some() {
        super::unveiled_fill(h, vars)
    } else {
        own_fill(h, vars)
    }
    .or_else(cleared);
    // A background clipped to the words (`background-clip: text`) paints
    // the words, not the box.
    let on_words = s.background_clip.as_deref().is_some_and(|v| {
        v.trim()
            .trim_end_matches("!important")
            .trim()
            .eq_ignore_ascii_case("text")
    });
    let fill = fill.filter(|_| !on_words);
    let layers = !on_words && !super::box_layers(h, vars, viewport).is_empty();
    let font_size = s.font_size.as_deref().and_then(|v| {
        let v = super::resolve_vars_cow(v, vars);
        css::length(&v, 14.0, 14.0, viewport).filter(|n| *n > 0.0)
    });
    // `em` in the box's own lengths is its own text size (TIDAL's medium
    // market buttons are 16 points: the cotton candy family's `.9em`
    // corners on the Play pill are 14.4), else TIDAL's 14.
    let em = font_size.unwrap_or(14.0);
    let size = own_size(s, vars, viewport, em);
    let (corners, corners_spec) = match s.border_radius.as_deref() {
        Some(v) => corners_and_spec(v, vars, viewport, em, size),
        None => (None, None),
    };
    let border_image = s
        .border_image
        .as_deref()
        .and_then(|v| {
            let resolved = css::resolve_vars(v, vars);
            super::super::theme_gradient::parse_any_cached(&resolved)
        })
        .and_then(|g| border_widths_for_image(s, vars, viewport, em).map(|w| (w, g)));
    let parsed_sides = parse_border_sides(s, vars, viewport, em);
    // Uniform solid 4-side borders belong to `box_layers` (`BoxLayer::Border`);
    // non-uniform widths, per-side colors, or dashed/dotted/double styles live
    // on `sides_styled` (and `sides` when all visible sides share one solid
    // color).
    let sides_styled = parsed_sides.filter(|bs| bs.uniform_solid().is_none());
    let sides = sides_styled.and_then(|bs| bs.uniform_color_solid());
    let box_shadows =
        super::super::theme_layout::box_shadows(s.box_shadow.as_deref(), vars, viewport, em);
    let shadow = box_shadows
        .iter()
        .find(|l| !l.inset)
        .map(|l| egui::epaint::Shadow {
            offset: [
                l.offset_x.clamp(-64.0, 64.0).round() as i8,
                l.offset_y.clamp(-64.0, 64.0).round() as i8,
            ],
            blur: l.blur.clamp(0.0, 96.0).round() as u8,
            spread: l.spread.clamp(0.0, 64.0).round() as u8,
            color: l.color,
        });
    let glow = box_shadows
        .iter()
        .find(|l| l.inset)
        .map(|l| (l.color, l.blur, l.spread.max(0.0)));
    let text_shadow =
        super::super::theme_layout::text_shadows(s.text_shadow.as_deref(), vars, viewport, em);
    let opacity = s.opacity.as_deref().and_then(css::opacity);
    // Preserve explicit `color: transparent` / `fill: transparent` (e.g.
    // ASCII/glyph icon replacement themes), except when `background-clip: text`
    // is active where transparent text fill relies on a text-clipped gradient.
    let text = style_color(s, |s| s.color.as_ref(), vars).filter(|c| c.a() > 0 || !on_words);
    let text_inherits = s
        .color
        .as_deref()
        .is_some_and(|c| c.trim().eq_ignore_ascii_case("inherit"));
    let icon = style_color(s, |s| s.fill.as_ref(), vars)
        .filter(|c| c.a() > 0 || !on_words)
        .or(text);
    let font_weight = s.font_weight.as_deref().and_then(|v| {
        let v = super::resolve_vars_cow(v, vars);
        (!matches!(v.trim(), "inherit" | "")).then(|| css::weight(v.trim()))
    });
    let uppercase = s.text_transform.as_deref().map(|v| {
        v.trim()
            .trim_end_matches("!important")
            .trim()
            .eq_ignore_ascii_case("uppercase")
    });
    let padding = padding(s, vars, viewport, em);
    let transform = s
        .transform
        .as_deref()
        .map(|t| super::resolve_vars_cow(t, vars));
    let scale = transform
        .as_deref()
        .and_then(super::super::theme_motion::transform_scale);
    let (translate, translate_spec) = transform.as_deref().map_or((egui::Vec2::ZERO, None), |t| {
        parse_translate_spec(t, em, viewport)
    });
    let look = AnchorLook {
        key: LookKey::default(),
        fill,
        backdrop,
        ramp: None,
        layers,
        corners,
        corners_spec,
        sides,
        sides_styled,
        border_image,
        shadow,
        glow,
        box_shadows,
        text_shadow,
        opacity,
        text,
        text_inherits,
        icon,
        font_size,
        font_weight,
        uppercase,
        padding,
        scale,
        translate,
        translate_spec,
    };
    (look != AnchorLook::default()).then_some(look)
}

/// The box's own `width` and `height` where the theme gives them as
/// lengths (not `%` of a parent, `auto` or the like).
fn own_size(
    s: &Style,
    vars: &std::collections::BTreeMap<String, String>,
    viewport: [f32; 2],
    em: f32,
) -> [Option<f32>; 2] {
    [s.width.as_deref(), s.height.as_deref()].map(|v| {
        let v = css::resolve_vars(v?, vars);
        let v = v.trim().trim_end_matches("!important").trim();
        if v.ends_with('%') {
            return None;
        }
        css::length(v, em, 0.0, viewport).filter(|n| n.is_finite() && *n > 0.0)
    })
}

/// Decomposes a CSS length/percentage/`calc()` expression into an affine
/// `(pct, px)` pair (`pct * reference + px`).
fn affine_length(word: &str, em: f32, viewport: [f32; 2]) -> Option<(f32, f32)> {
    let w = word.trim();
    if w == "0" || w == "+0" || w == "-0" {
        return Some((0.0, 0.0));
    }
    let px = css::length(w, em, 0.0, viewport)?;
    let at100 = css::length(w, em, 100.0, viewport)?;
    let pct = (at100 - px) / 100.0;
    (px.is_finite() && pct.is_finite()).then_some((pct, px))
}

/// Parses `translate`, `translate3d`, `translateX`, and `translateY` from a
/// resolved `transform` string into `(fixed_vec2, optional_lazy_pct_spec)`.
fn parse_translate_spec(
    written: &str,
    em: f32,
    viewport: [f32; 2],
) -> (egui::Vec2, Option<TranslateSpec>) {
    let lower = written.to_ascii_lowercase();
    let mut rest = lower.as_str();
    let mut spec = TranslateSpec::default();
    while let Some(open) = rest.find('(') {
        let name = rest[..open]
            .trim()
            .rsplit([' ', ')'])
            .next()
            .unwrap_or("")
            .trim();
        let Some(close) = matching_paren(&rest[open..]) else {
            break;
        };
        let args = split_top_args(&rest[open + 1..open + close]);
        rest = &rest[open + close + 1..];
        let arg = |i: usize| -> (f32, f32) {
            args.get(i)
                .and_then(|a| affine_length(a, em, viewport))
                .unwrap_or((0.0, 0.0))
        };
        match name {
            "translate" | "translate3d" => {
                let (px_pct, px_val) = arg(0);
                let (py_pct, py_val) = arg(1);
                spec.pct_x += px_pct;
                spec.px_x += px_val;
                spec.pct_y += py_pct;
                spec.px_y += py_val;
            }
            "translatex" => {
                let (px_pct, px_val) = arg(0);
                spec.pct_x += px_pct;
                spec.px_x += px_val;
            }
            "translatey" => {
                let (py_pct, py_val) = arg(0);
                spec.pct_y += py_pct;
                spec.px_y += py_val;
            }
            _ => {}
        }
    }
    let fixed = egui::vec2(spec.px_x, spec.px_y);
    let lazy = (spec.pct_x.abs() > 1e-5 || spec.pct_y.abs() > 1e-5).then_some(spec);
    (fixed, lazy)
}

/// Parses `border-radius` into an eager `CornerRadius` plus an optional lazy
/// `[CornerSpec; 4]` when any corner contains a `< 50%` percentage or
/// percentage-bearing `calc()` without explicit CSS `width`/`height`.
fn corners_and_spec(
    value: &str,
    vars: &std::collections::BTreeMap<String, String>,
    viewport: [f32; 2],
    em: f32,
    size: [Option<f32>; 2],
) -> (Option<CornerRadius>, Option<[CornerSpec; 4]>) {
    let v = css::resolve_vars(value, vars);
    let v = v.trim().trim_end_matches("!important").trim();
    let v = v.split('/').next().unwrap_or_default();
    let words = css::words(v);
    if words.is_empty() {
        return (None, None);
    }
    let mut parsed_u8: Vec<u8> = Vec::with_capacity(words.len());
    let mut parsed_spec: Vec<CornerSpec> = Vec::with_capacity(words.len());
    let mut needs_lazy = false;
    let known_min = match size {
        [Some(a), Some(b)] => Some(a.min(b)),
        [Some(a), None] | [None, Some(a)] => Some(a),
        [None, None] => None,
    };
    for w in &words {
        let Some((pct, px)) = affine_length(w, em, viewport) else {
            return (None, None);
        };
        let resolved = if pct.abs() > 1e-5 {
            match known_min {
                Some(ref_side) => pct * ref_side + px,
                None if pct >= 0.5 && px >= 0.0 => 255.0,
                None => {
                    needs_lazy = true;
                    px.max(0.0)
                }
            }
        } else {
            px
        };
        parsed_u8.push(resolved.clamp(0.0, 255.0).round() as u8);
        parsed_spec.push(if let Some(ref_side) = known_min {
            CornerSpec {
                pct: 0.0,
                px: (pct * ref_side + px).max(0.0),
            }
        } else {
            CornerSpec { pct, px }
        });
    }
    let expand_u8 = |v: &[u8]| -> Option<CornerRadius> {
        let (nw, ne, se, sw) = match v {
            [a] => (*a, *a, *a, *a),
            [a, b] => (*a, *b, *a, *b),
            [a, b, c] => (*a, *b, *c, *b),
            [a, b, c, d, ..] => (*a, *b, *c, *d),
            [] => return None,
        };
        Some(CornerRadius { nw, ne, se, sw })
    };
    let expand_spec = |v: &[CornerSpec]| -> Option<[CornerSpec; 4]> {
        match v {
            [a] => Some([*a, *a, *a, *a]),
            [a, b] => Some([*a, *b, *a, *b]),
            [a, b, c] => Some([*a, *b, *c, *b]),
            [a, b, c, d, ..] => Some([*a, *b, *c, *d]),
            [] => None,
        }
    };
    let eager = expand_u8(&parsed_u8);
    let lazy = if needs_lazy {
        expand_spec(&parsed_spec)
    } else {
        None
    };
    (eager, lazy)
}

fn parse_border_style_word(word: &str) -> Option<BorderStyle> {
    if word.eq_ignore_ascii_case("none") || word.eq_ignore_ascii_case("hidden") {
        Some(BorderStyle::None)
    } else if word.eq_ignore_ascii_case("solid")
        || word.eq_ignore_ascii_case("groove")
        || word.eq_ignore_ascii_case("ridge")
        || word.eq_ignore_ascii_case("inset")
        || word.eq_ignore_ascii_case("outset")
    {
        Some(BorderStyle::Solid)
    } else if word.eq_ignore_ascii_case("dashed") {
        Some(BorderStyle::Dashed)
    } else if word.eq_ignore_ascii_case("dotted") {
        Some(BorderStyle::Dotted)
    } else if word.eq_ignore_ascii_case("double") {
        Some(BorderStyle::Double)
    } else {
        None
    }
}

fn expand_four<T: Copy>(items: &[T]) -> Option<[T; 4]> {
    match items {
        [a] => Some([*a; 4]),
        [v, h] => Some([*v, *h, *v, *h]),
        [t, h, b] => Some([*t, *h, *b, *h]),
        [t, r, b, l, ..] => Some([*t, *r, *b, *l]),
        [] => None,
    }
}

fn border_keyword_width(word: &str, em: f32, viewport: [f32; 2]) -> Option<f32> {
    if word.eq_ignore_ascii_case("thin") {
        Some(1.0)
    } else if word.eq_ignore_ascii_case("medium") {
        Some(3.0)
    } else if word.eq_ignore_ascii_case("thick") {
        Some(5.0)
    } else {
        css::border_length(word, em, viewport)
    }
}

/// Parses 4-side border widths for `border-image` (where `border-color` may be
/// `transparent` while the border width still gives the painted strip thickness).
pub(super) fn border_widths_for_image(
    s: &Style,
    vars: &std::collections::BTreeMap<String, String>,
    viewport: [f32; 2],
    em: f32,
) -> Option<[f32; 4]> {
    let mut base_w = 0.0_f32;
    let mut has_style = false;
    if let Some(raw_border) = s.border.as_deref() {
        let resolved = css::resolve_vars(raw_border, vars);
        let clean = resolved.trim().trim_end_matches("!important").trim();
        if clean.eq_ignore_ascii_case("none") || clean == "0" || clean.eq_ignore_ascii_case("unset")
        {
            return None;
        }
        let mut explicit_w = None;
        for w in css::words_iter(clean) {
            if let Some(st) = parse_border_style_word(w) {
                if st == BorderStyle::None {
                    return None;
                }
                has_style = true;
            } else if let Some(px) = border_keyword_width(w, em, viewport) {
                explicit_w = Some(px);
            }
        }
        if has_style {
            base_w = explicit_w.unwrap_or(3.0);
        }
    }
    let widths = s
        .border_width
        .as_deref()
        .map(|v| css::resolve_vars(v, vars))
        .and_then(|v| {
            let clean = v.trim().trim_end_matches("!important").trim();
            let parsed: Vec<f32> = css::words(clean)
                .iter()
                .map(|w| border_keyword_width(w, em, viewport))
                .collect::<Option<_>>()?;
            expand_four(&parsed)
        })
        .unwrap_or([base_w; 4]);
    (widths.iter().any(|w| *w > 0.0) && (has_style || s.border_width.is_some())).then_some(widths)
}

/// Parses all 4 side widths, 4 side colors (checking `s.border_color` with
/// fallback to `s.border` and `currentColor`), and 4 side styles
/// (`solid`/`dashed`/`dotted`/`double`/`none`) using the element's resolved `em`.
pub(super) fn parse_border_sides(
    s: &Style,
    vars: &std::collections::BTreeMap<String, String>,
    viewport: [f32; 2],
    em: f32,
) -> Option<BorderSides> {
    let raw_border = s.border.as_deref()?;
    let resolved_border = css::resolve_vars(raw_border, vars);
    let clean_border = resolved_border.trim().trim_end_matches("!important").trim();
    if clean_border.eq_ignore_ascii_case("none")
        || clean_border == "0"
        || clean_border.eq_ignore_ascii_case("unset")
    {
        return None;
    }
    let current_color = style_color(s, |st| st.color.as_ref(), vars).unwrap_or(Color32::GRAY);
    let mut base_width: Option<f32> = None;
    let mut base_color: Option<Color32> = None;
    let mut parsed_styles: Vec<BorderStyle> = Vec::new();
    for w in css::words_iter(clean_border) {
        if let Some(st) = parse_border_style_word(w) {
            parsed_styles.push(st);
        } else if let Some(px) = border_keyword_width(w, em, viewport) {
            base_width = Some(px);
        } else if w.eq_ignore_ascii_case("currentcolor") {
            base_color = Some(current_color);
        } else if let Some(c) = css::color(w) {
            base_color = Some(c);
        }
    }
    if parsed_styles.is_empty() {
        return None;
    }
    let mut styles = expand_four(&parsed_styles)?;
    if styles.iter().all(|st| *st == BorderStyle::None) {
        return None;
    }
    let default_w = base_width.unwrap_or(3.0);
    let mut widths = s
        .border_width
        .as_deref()
        .map(|v| css::resolve_vars(v, vars))
        .and_then(|v| {
            let clean = v.trim().trim_end_matches("!important").trim();
            let parsed: Vec<f32> = css::words(clean)
                .iter()
                .map(|w| border_keyword_width(w, em, viewport))
                .collect::<Option<_>>()?;
            expand_four(&parsed)
        })
        .unwrap_or([default_w; 4]);
    for i in 0..4 {
        if styles[i] == BorderStyle::None || widths[i] <= 0.0 {
            widths[i] = 0.0;
            styles[i] = BorderStyle::None;
        }
    }
    let fallback_color = base_color.unwrap_or(current_color);
    let colors = s
        .border_color
        .as_deref()
        .map(|v| css::resolve_vars(v, vars))
        .and_then(|v| {
            let clean = v.trim().trim_end_matches("!important").trim();
            let parsed: Vec<Color32> = css::words(clean)
                .iter()
                .map(|w| {
                    if w.eq_ignore_ascii_case("currentcolor") {
                        Some(current_color)
                    } else {
                        css::color(w)
                    }
                })
                .collect::<Option<_>>()?;
            expand_four(&parsed)
        })
        .unwrap_or([fallback_color; 4]);
    let result = BorderSides {
        widths,
        colors,
        styles,
    };
    result.has_visible_side().then_some(result)
}

/// A border on some sides only (`border-width`, which the runtime writes
/// for `border-style: solid none none none` too), as its widths top right
/// bottom left and colour. A uniform solid border on all four sides is
/// handled by `BoxLayer::Border`.
pub(super) fn some_sides(
    s: &Style,
    vars: &std::collections::BTreeMap<String, String>,
    viewport: [f32; 2],
) -> Option<([f32; 4], Color32)> {
    let em = s
        .font_size
        .as_deref()
        .and_then(|v| {
            let v = super::resolve_vars_cow(v, vars);
            css::length(&v, 14.0, 14.0, viewport).filter(|n| *n > 0.0)
        })
        .unwrap_or(14.0);
    let bs = parse_border_sides(s, vars, viewport, em)?;
    if bs.uniform_solid().is_some() {
        return None;
    }
    bs.uniform_color_solid()
}

/// The box's `padding` and its `padding-*` sides, in points (`em` of the
/// box's text size `em`).
fn padding(
    s: &Style,
    vars: &std::collections::BTreeMap<String, String>,
    viewport: [f32; 2],
    em: f32,
) -> Option<[f32; 4]> {
    let len = |v: &str| css::length(v, em, 0.0, viewport);
    let mut out = s.padding.as_deref().and_then(|v| {
        let v = css::resolve_vars(v, vars);
        let n: Vec<f32> = css::words(&v)
            .iter()
            .map(|w| len(w))
            .collect::<Option<_>>()?;
        match n.as_slice() {
            [a] => Some([*a; 4]),
            [v, h] => Some([*v, *h, *v, *h]),
            [t, h, b] => Some([*t, *h, *b, *h]),
            [t, r, b, l, ..] => Some([*t, *r, *b, *l]),
            [] => None,
        }
    });
    for (i, side) in [
        &s.padding_top,
        &s.padding_right,
        &s.padding_bottom,
        &s.padding_left,
    ]
    .into_iter()
    .enumerate()
    {
        if let Some(v) = side
            .as_deref()
            .and_then(|v| len(&css::resolve_vars(v, vars)))
        {
            out.get_or_insert([0.0; 4])[i] = v;
        }
    }
    out
}

/// Paints the box a theme gives anchor `key` in `r`, under the content the
/// part draws after: its outer shadow, fill (fading by the anchor's
/// `transition`), gradients, pictures and `::before` / `::after` boxes,
/// borders, and inset glow, with the theme's corners or `native`. Returns
/// the look for the part's words and icons; `None` (and nothing drawn)
/// while no theme styles the anchor.
pub fn paint_anchor_box(
    ui: &egui::Ui,
    key: &str,
    r: Rect,
    native: CornerRadius,
) -> Option<Arc<AnchorLook>> {
    let look = anchor_look(key)?;
    paint_look(ui, key, &look, r, native);
    Some(look)
}

/// Draws a native part with `add` as the theme's `transform` moves and
/// scales its anchor `key`: everything `add` paints (the box, its words
/// and icons) scaled about the box's `transform-origin` in `r` (its centre
/// unless set) and moved by its translations, as Chromium draws a box with
/// a `transform` (its `scale` and `translate` properties included, which
/// the runtime folds into it): its room in the layout and where it takes
/// the pointer stay as they were. The scale the box's animations give it
/// now (a `scale` keyframe as the pointer comes onto it) and its
/// `transition` on the way between states are followed. With no transform
/// `add` draws as it would. Turns are left out.
pub fn scaled<R>(ui: &mut egui::Ui, key: &str, r: Rect, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let start = shapes_mark(ui);
    let out = add(ui);
    scale_shapes(ui, key, start..shapes_mark(ui), r);
    out
}

/// Where the next shape painted in `ui`'s layer goes, for [`scale_shapes`].
pub fn shapes_mark(ui: &egui::Ui) -> egui::layers::ShapeIdx {
    let layer = ui.layer_id();
    ui.ctx().graphics_mut(|g| g.entry(layer).next_idx())
}

/// [`scaled`] for a part whose box is known only once it is drawn (the
/// player bar's `._utilityButtons_`, as wide as its buttons): transforms
/// the shapes `ui`'s layer got in `range` as the theme transforms anchor
/// `key`, its box `r`.
pub fn scale_shapes(
    ui: &egui::Ui,
    key: &str,
    range: std::ops::Range<egui::layers::ShapeIdx>,
    r: Rect,
) {
    super::underlay::claim_transform_of(key);
    let Some(t) = box_transform(ui.ctx(), key, r) else {
        return;
    };
    // The shapes move, their clip stays where it is on the screen, as an
    // ancestor's clip does for a transformed box.
    let layer = ui.layer_id();
    ui.ctx().graphics_mut(|g| {
        let list = g.entry(layer);
        for i in range.start.0..range.end.0.min(list.next_idx().0) {
            list.mutate_shape(egui::layers::ShapeIdx(i), |c| c.shape.transform(t));
        }
    });
}

/// The transform the theme gives anchor `key` now, its box `r`, on the
/// screen: `None` while it leaves the box where it is.
pub fn box_transform(ctx: &egui::Context, key: &str, r: Rect) -> Option<egui::emath::TSTransform> {
    use egui::emath::TSTransform;
    let found = super::with(|s| {
        let h = s.host(key)?;
        if !super::on() || h.hidden() {
            return None;
        }
        let st = &h.style;
        if st.transform.is_none() && st.animation.is_none() {
            return None;
        }
        let written = st
            .transform
            .as_deref()
            .map(|t| css::resolve_vars(t, &s.vars))
            .unwrap_or_default();
        let own = super::super::theme_motion::transform_scale(&written).unwrap_or(1.0);
        let animated = super::super::theme_motion::scale_at(
            ctx,
            key,
            st,
            &s.overlay.keyframes,
            own,
            h.anim_gen,
        );
        Some((
            written,
            own,
            animated.unwrap_or(own),
            super::moving(st, "transform"),
            st.transform_origin.clone(),
            st.left
                .as_deref()
                .map(|l| css::resolve_vars(l, &s.vars))
                .is_some_and(|l| l.trim().trim_end_matches("!important").trim() == "50%"),
        ))
    })?;
    let (written, own, k, spec, origin, left_half) = found;
    let k = super::host_moved(key, "scale", Some(k), spec, |m| &mut m.numbers)?;
    // The written transform, function by function, about the origin; a
    // scale its animation or transition has elsewhere now scales on top.
    let mut m = TSTransform::IDENTITY;
    let lower = written.to_ascii_lowercase();
    let mut rest = lower.as_str();
    let len = |v: &str, reference: f32| {
        css::length(v.trim(), 14.0, reference, super::viewport()).filter(|l| l.is_finite())
    };
    while let Some(open) = rest.find('(') {
        let name = rest[..open]
            .trim()
            .rsplit([' ', ')'])
            .next()
            .unwrap_or("")
            .trim();
        let Some(close) = matching_paren(&rest[open..]) else {
            break;
        };
        let args = split_top_args(&rest[open + 1..open + close]);
        rest = &rest[open + close + 1..];
        let arg =
            |i: usize, reference: f32| args.get(i).and_then(|a| len(a, reference)).unwrap_or(0.0);
        let step = match name {
            "translate" | "translate3d" => {
                TSTransform::from_translation(egui::vec2(arg(0, r.width()), arg(1, r.height())))
            }
            "translatex" => TSTransform::from_translation(egui::vec2(arg(0, r.width()), 0.0)),
            "translatey" => TSTransform::from_translation(egui::vec2(0.0, arg(0, r.height()))),
            "scale" | "scale3d" => {
                match super::super::theme_motion::scale_property(
                    &args[..args.len().min(2)].join(" "),
                ) {
                    Some(k) => TSTransform::from_scaling(k),
                    None => continue,
                }
            }
            _ => continue,
        };
        m = m * step;
    }
    if own > 0.0 && (k - own).abs() > 1e-4 {
        m = TSTransform::from_scaling((k / own).clamp(0.0, 8.0)) * m;
    }
    // CSS centering idiom `left: 50%; transform: translateX(-50%)` (TIDAL's
    // artist profile backdrop, Tidal TUI's `#progressBar`): Tidalfast draws
    // the box centred without applying `left: 50%`, so cancel the matching
    // `-50%` X shift rather than sliding the box half a width off-screen left.
    // Placed `::before`/`::after` boxes already had `left: 50%` applied in
    // `underlay::pseudo_rect`, so keep their `-50%` centering shift intact.
    let is_pseudo = key.ends_with("::before") || key.ends_with("::after");
    if left_half && !is_pseudo && r.width() > 0.0 && m.translation.x <= -0.45 * r.width() {
        m.translation.x += 0.5 * r.width();
    }
    if !m.scaling.is_finite() || !m.translation.is_finite() {
        return None;
    }
    let moved = (m.scaling - 1.0).abs() > 1e-4 || m.translation.length() > 1e-3;
    if !moved {
        return None;
    }
    let at = origin_in(origin.as_deref(), r).to_vec2();
    Some(TSTransform::from_translation(at) * m * TSTransform::from_translation(-at))
}

/// The point `transform-origin` names in `r` (keywords, percentages and
/// lengths, `x y`; one value sets x, or y for `top` / `bottom`); the
/// centre while unset.
fn origin_in(value: Option<&str>, r: Rect) -> egui::Pos2 {
    let mut x = 0.5_f32;
    let mut y = 0.5_f32;
    let mut px: Option<f32> = None;
    let mut py: Option<f32> = None;
    let Some(value) = value else {
        return r.center();
    };
    let words: Vec<String> = value
        .trim()
        .trim_end_matches("!important")
        .split_whitespace()
        .map(str::to_ascii_lowercase)
        .collect();
    // Keywords name their own axis; the rest are x then y.
    let mut axis = 0;
    for w in &words {
        match w.as_str() {
            "left" => x = 0.0,
            "right" => x = 1.0,
            "top" => y = 0.0,
            "bottom" => y = 1.0,
            "center" => {}
            other => {
                let v = if let Some(p) = other.strip_suffix('%') {
                    p.parse::<f32>().ok().map(|n| (n / 100.0, None))
                } else {
                    css::length(other, 14.0, f32::NAN, [0.0, 0.0])
                        .filter(|l| l.is_finite())
                        .map(|l| (0.0, Some(l)))
                };
                if let Some((f, l)) = v {
                    if axis == 0 {
                        x = f;
                        px = l;
                    } else {
                        y = f;
                        py = l;
                    }
                }
            }
        }
        if !matches!(w.as_str(), "top" | "bottom") {
            axis += 1;
        }
        if axis > 1 {
            break;
        }
    }
    egui::pos2(
        r.left() + px.unwrap_or(r.width() * x),
        r.top() + py.unwrap_or(r.height() * y),
    )
}

/// The box a theme gives the words at `ui`'s cursor when they are a flex
/// item of their own (a list row's title, `span._titleText_`): as wide as
/// the words and their padding and border, the 20 points of their line
/// high, and centred across the row. Moves the cursor past the box's left
/// edge and returns what the words leave of it on their right.
pub fn paint_words_box(
    ui: &mut egui::Ui,
    key: &str,
    words: &str,
    font: egui::FontId,
    color: Color32,
) -> f32 {
    const LINE: f32 = 20.0;
    let Some(look) = anchor_look(key).filter(|l| l.paints_box()) else {
        return 0.0;
    };
    let [top, right, bottom, left] = card_inset(key, &look);
    let at = ui.available_rect_before_wrap();
    let width = ui
        .painter()
        .layout_no_wrap(words.to_owned(), font, color)
        .size()
        .x;
    let height = LINE + top + bottom;
    let r = Rect::from_min_size(
        egui::pos2(at.left(), at.center().y - height / 2.0),
        egui::vec2((width + left + right).min(at.width()), height),
    );
    paint_look(ui, key, &look, r, CornerRadius::ZERO);
    ui.add_space(left);
    right
}

/// The room TIDAL's `span.context-menu` takes above the main container while
/// a menu is open. It is an empty inline box, which takes no line until
/// something gives it a side: padding or a border on its left or right
/// (measured in Edge on the capture, top and bottom edges alone give none). The line is the 20 points of TIDAL's `line-height`, the bar stays
/// where it is, and so a theme's `[class*="menu"] { border-right }` lowers
/// the sidebar and the page for as long as the menu is open.
pub fn context_menu_line() -> f32 {
    const LINE: f32 = 20.0;
    let key = crate::luna::dom_anchors::keys::CONTEXT_MENU_LINE;
    let Some(look) = anchor_look(key) else {
        return 0.0;
    };
    let inset = card_inset(key, &look);
    let inline = host(key, |h, _| {
        Some(
            h.style
                .display
                .as_deref()
                .is_none_or(|d| d.trim() == "inline"),
        )
    });
    if inline == Some(true) && (inset[1] > 0.0 || inset[3] > 0.0) {
        LINE
    } else {
        0.0
    }
}

/// [`paint_anchor_box`] with a look already read.
pub fn paint_look(ui: &egui::Ui, key: &str, look: &AnchorLook, r: Rect, native: CornerRadius) {
    paint_with(ui, key, look, r, native, Color32::TRANSPARENT);
}

fn take_scratch_shapes(
    ctx: &egui::Context,
    scratch: egui::LayerId,
    from: usize,
) -> Vec<egui::Shape> {
    ctx.graphics_mut(|g| {
        let list = g.entry(scratch);
        let to = list.next_idx().0;
        let mut shapes = Vec::with_capacity(to.saturating_sub(from));
        for i in from..to {
            list.mutate_shape(egui::layers::ShapeIdx(i), |c| {
                let s = std::mem::replace(&mut c.shape, egui::Shape::Noop);
                if !matches!(s, egui::Shape::Noop) {
                    shapes.push(s);
                }
            });
        }
        shapes
    })
}

/// [`paint_look`] split into its under-content shapes (backdrop, shadow,
/// fill, non-border layers) and its perimeter shapes (borders, inset glow),
/// optionally omitting `look.fill`, `look.border`, `look.layers`,
/// `look.shadow`, or `look.backdrop` when a native part already painted them.
#[allow(clippy::too_many_arguments)]
pub(super) fn paint_look_split_granular(
    ui: &egui::Ui,
    key: &str,
    look: &AnchorLook,
    r: Rect,
    native: CornerRadius,
    opacity: f32,
    skip_fill: bool,
    skip_border: bool,
    skip_layers: bool,
    skip_shadow: bool,
    skip_backdrop: bool,
) -> (Vec<egui::Shape>, Vec<egui::Shape>) {
    let ctx = ui.ctx();
    let layer = ui.layer_id();
    let corner = look.corners_for(r, native);
    let opacity = opacity.clamp(0.0, 1.0);
    let backdrop_opacity = (ui.opacity() * opacity).clamp(0.0, 1.0);
    let scratch = egui::LayerId::new(layer.order, egui::Id::new(("anchor-look-scratch", layer)));
    let fade_shapes = |shapes: &mut [egui::Shape]| {
        if opacity < 1.0 {
            for shape in shapes.iter_mut() {
                egui::epaint::shape_transform::adjust_colors(shape, move |c| {
                    *c = c.gamma_multiply(opacity);
                });
            }
        }
    };
    let need_under_layers = look.layers && !skip_layers;
    let has_outer = !skip_shadow && look.has_outer_shadow();
    let has_under = need_under_layers
        || (!skip_backdrop && look.backdrop.is_some())
        || has_outer
        || (!skip_fill && look.fill.is_some());
    let mut under = if has_under && opacity > 0.0 {
        let mut shapes = Vec::new();
        if !skip_backdrop
            && let Some(backdrop) = &look.backdrop
            && let Some(shape) =
                super::super::backdrop::shape(r, corner, backdrop, backdrop_opacity)
        {
            shapes.push(shape);
        }
        if has_outer {
            push_outer_shadows(&mut shapes, r, corner, look, backdrop_opacity);
        }
        if !skip_fill {
            let spec = host(key, |h, _| Some(moving(&h.style, "background-color"))).flatten();
            if let Some(fill) = host_moved(key, "look-fill", look.fill, spec, |m| &mut m.colors)
                && fill.a() > 0
            {
                let faded = if opacity < 1.0 {
                    fill.gamma_multiply(opacity)
                } else {
                    fill
                };
                shapes.push(egui::Shape::rect_filled(r, corner, faded));
            }
        }
        if need_under_layers {
            let from = ctx.graphics_mut(|g| g.entry(scratch).next_idx().0);
            let scratch_ui = egui::Ui::new(
                ctx.clone(),
                scratch.id,
                egui::UiBuilder::new().layer_id(scratch).max_rect(r),
            );
            super::paint_host_layers_split(
                &scratch_ui,
                key,
                r,
                Some(corner),
                look.backdrop.is_some(),
                true,
                false,
            );
            let mut layer_shapes = take_scratch_shapes(ctx, scratch, from);
            fade_shapes(&mut layer_shapes);
            shapes.extend(layer_shapes);
        }
        shapes
    } else {
        Vec::new()
    };
    let has_inset = !skip_border && look.has_inset_shadow();
    let has_border = !skip_border
        && (look.layers
            || look.border_image.is_some()
            || look.sides_styled.is_some()
            || look.sides.is_some()
            || has_inset);
    let mut border = if has_border && opacity > 0.0 {
        let from = ctx.graphics_mut(|g| g.entry(scratch).next_idx().0);
        let scratch_ui = egui::Ui::new(
            ctx.clone(),
            scratch.id,
            egui::UiBuilder::new().layer_id(scratch).max_rect(r),
        );
        if look.layers {
            super::paint_host_layers_split(
                &scratch_ui,
                key,
                r,
                Some(corner),
                look.backdrop.is_some(),
                false,
                true,
            );
        } else if let Some((sides, ref grad)) = look.border_image {
            paint_border_image(scratch_ui.painter(), r, sides, grad);
        } else if let Some(ref bs) = look.sides_styled {
            paint_sides_styled(scratch_ui.painter(), r, corner, bs);
        } else if let Some((sides, color)) = look.sides {
            paint_sides_styled(
                scratch_ui.painter(),
                r,
                corner,
                &BorderSides::solid(sides, color),
            );
        }
        let mut shapes = take_scratch_shapes(ctx, scratch, from);
        fade_shapes(&mut shapes);
        if has_inset {
            push_inset_shadows(&mut shapes, r, corner, look, backdrop_opacity);
        }
        shapes
    } else {
        Vec::new()
    };
    if look.has_translate() {
        under.iter_mut().for_each(unsnap);
        border.iter_mut().for_each(unsnap);
    }
    (under, border)
}

/// A native part with its own fill: paints the part in `r` as the theme
/// has its anchor `key` (see [`paint_anchor_box`]), the theme's fill over
/// `native_fill` (which shows where the theme gives none), or, with no
/// theme rule for the anchor, the part's own `native_fill` in `native`
/// corners as before. Returns the look for the part's words and icons.
pub fn paint_part(
    ui: &egui::Ui,
    key: &str,
    r: Rect,
    native: CornerRadius,
    native_fill: Color32,
) -> Option<Arc<AnchorLook>> {
    match anchor_look(key) {
        Some(look) => {
            paint_with(ui, key, &look, r, native, native_fill);
            Some(look)
        }
        None => {
            if native_fill.a() > 0 {
                ui.painter().rect_filled(r, native, native_fill);
            }
            None
        }
    }
}

/// The look draws more than one colour: a backdrop filter, shadow, gradients
/// or pictures, `::before` / `::after` boxes, borders or an inset glow.
pub fn paints_beyond_fill(look: &AnchorLook) -> bool {
    look.backdrop.is_some()
        || look.layers
        || look.sides.is_some()
        || look.sides_styled.is_some()
        || look.border_image.is_some()
        || look.has_outer_shadow()
        || look.has_inset_shadow()
}

/// [`paint_look`] for a part that works its fill out itself from the
/// theme's (a hover shade, a disabled fade): the theme's shadow, then
/// `fill`, then its gradients, pictures, borders and glow, in `corner`.
pub fn paint_look_with_fill(
    ui: &egui::Ui,
    key: &str,
    look: &AnchorLook,
    r: Rect,
    corner: CornerRadius,
    fill: Color32,
) {
    let own = AnchorLook {
        fill: None,
        corners: None,
        corners_spec: None,
        ..look.clone()
    };
    paint_with(ui, key, &own, r, corner, fill);
}

/// The look of a box a theme puts round a native part's contents, laid out
/// after it is read (the player bar's `._trackContent_` round the title
/// and artists, `._utilityButtons_` round the right-hand buttons: the
/// cotton candy family's light rounded cards), or a native theme's own
/// box. `None` while no theme gives the anchor a box.
pub fn part_card(key: &str) -> Option<Arc<AnchorLook>> {
    anchor_look(key)
        .filter(|l| l.paints_box())
        .or_else(|| super::super::theme_boxes::of(key))
        .filter(|l| l.paints_box())
}

/// What lies between a [`part_card`]'s edge and its contents on each side
/// (top, right, bottom, left): its padding, and its border outside that, as
/// CSS boxes have them (Sugarcoat's 3-point border round its bar cards).
pub fn card_inset(key: &str, look: &AnchorLook) -> [f32; 4] {
    let pad = look.pad().unwrap_or([0.0; 4]).map(|p| p.clamp(0.0, 64.0));
    let border = super::underlay::quiet(|| super::outline_sides(key, Color32::TRANSPARENT))
        .map(|(sides, _)| sides)
        .or_else(|| look.sides_styled.as_ref().map(|s| s.widths))
        .map_or([0.0; 4], |sides| sides.map(|w| w.clamp(0.0, 16.0)));
    std::array::from_fn(|i| pad[i] + border[i])
}

/// Lays the card [`part_card`] read for anchor `key` round `content`
/// (grown by the box's padding and border, [`card_inset`]) into the paint
/// slot `slot`, kept under the contents before they were drawn: its whole
/// look (shadow, fill, gradients and pictures, borders, inset glow) in its
/// corners. Returns where the card is.
pub fn paint_card(
    ui: &egui::Ui,
    slot: egui::layers::ShapeIdx,
    key: &str,
    look: &AnchorLook,
    content: Rect,
) -> Rect {
    let [t, right, b, l] = card_inset(key, look);
    let r = Rect::from_min_max(
        content.min - egui::vec2(l, t),
        content.max + egui::vec2(right, b),
    );
    paint_box_in(ui, slot, key, look, r);
    r
}

/// Paints the whole look a theme gives anchor `key` (shadow, fill,
/// gradients and pictures, borders, inset glow, in its corners) in `r`,
/// into the paint slot `slot` kept under a part drawn before its box was
/// known (a header button's, laid out by the button itself).
pub fn paint_box_in(
    ui: &egui::Ui,
    slot: egui::layers::ShapeIdx,
    key: &str,
    look: &AnchorLook,
    r: Rect,
) {
    let ctx = ui.ctx();
    let layer = ui.layer_id();
    let scratch = egui::LayerId::new(layer.order, egui::Id::new(("anchor-look-scratch", layer)));
    let from = ctx.graphics_mut(|g| g.entry(scratch).next_idx().0);
    let scratch_ui = egui::Ui::new(
        ctx.clone(),
        scratch.id,
        egui::UiBuilder::new().layer_id(scratch).max_rect(r),
    );
    paint_with(
        &scratch_ui,
        key,
        look,
        r,
        CornerRadius::ZERO,
        Color32::TRANSPARENT,
    );
    let shapes = take_scratch_shapes(ctx, scratch, from);
    ui.painter().set(slot, egui::Shape::Vec(shapes));
}

/// Paints a floating card or popover (`MODAL`, `SEARCH_POPOVER`) into the
/// reserved under-content `slot` using `key`'s themed [`AnchorLook`] when a
/// theme styles it, falling back to `native_fill`, `native_stroke`, and
/// `native_shadow` in `native_corners` when unstyled (or for properties the
/// theme did not override).
#[allow(clippy::too_many_arguments)]
pub fn paint_card_into(
    ui: &egui::Ui,
    slot: egui::layers::ShapeIdx,
    key: &str,
    r: Rect,
    native_corners: CornerRadius,
    native_fill: Color32,
    native_stroke: egui::Stroke,
    native_shadow: egui::epaint::Shadow,
) {
    let Some(look) = anchor_look(key) else {
        let mut shapes = Vec::new();
        if native_shadow != egui::epaint::Shadow::NONE {
            shapes.push(egui::Shape::from(native_shadow.as_shape(r, native_corners)));
        }
        if native_fill.a() > 0 {
            shapes.push(egui::Shape::rect_filled(r, native_corners, native_fill));
        }
        if native_stroke.width > 0.0 && native_stroke.color != Color32::TRANSPARENT {
            shapes.push(egui::Shape::rect_stroke(
                r,
                native_corners,
                native_stroke,
                egui::StrokeKind::Inside,
            ));
        }
        ui.painter().set(slot, egui::Shape::Vec(shapes));
        return;
    };
    let corner = look.corners_for(r, native_corners);
    let ctx = ui.ctx();
    let layer = ui.layer_id();
    let scratch = egui::LayerId::new(layer.order, egui::Id::new(("anchor-look-scratch", layer)));
    let from = ctx.graphics_mut(|g| g.entry(scratch).next_idx().0);
    let scratch_ui = egui::Ui::new(
        ctx.clone(),
        scratch.id,
        egui::UiBuilder::new().layer_id(scratch).max_rect(r),
    );
    if !look.has_outer_shadow() && native_shadow != egui::epaint::Shadow::NONE {
        scratch_ui.painter().add(native_shadow.as_shape(r, corner));
    }
    paint_with(&scratch_ui, key, &look, r, native_corners, native_fill);
    if look.sides.is_none()
        && look.sides_styled.is_none()
        && look.border_image.is_none()
        && !look.layers
        && native_stroke.width > 0.0
        && native_stroke.color != Color32::TRANSPARENT
    {
        scratch_ui
            .painter()
            .rect_stroke(r, corner, native_stroke, egui::StrokeKind::Inside);
    }
    let shapes = take_scratch_shapes(ctx, scratch, from);
    ui.painter().set(slot, egui::Shape::Vec(shapes));
}

/// The effective surface fill behind text on a themed card/popover `key`
/// (compositing translucent fills over `backdrop`), for `overlay_palette`.
pub fn card_surface_fill(key: &str, native_fill: Color32, backdrop: Color32) -> Color32 {
    let Some(fill) = anchor_look(key).and_then(|l| l.fill).filter(|c| c.a() > 0) else {
        return native_fill;
    };
    let [fr, fg, fb, fa] = fill.to_srgba_unmultiplied();
    if fa == 255 {
        return fill;
    }
    let [br, bg, bb, _] = backdrop.to_srgba_unmultiplied();
    let a = f32::from(fa) / 255.0;
    let inv = 1.0 - a;
    Color32::from_rgb(
        (f32::from(fr) * a + f32::from(br) * inv).round() as u8,
        (f32::from(fg) * a + f32::from(bg) * inv).round() as u8,
        (f32::from(fb) * a + f32::from(bb) * inv).round() as u8,
    )
}

/// The colour of anchor `key`'s words: the look's, on its way there by the
/// anchor's `transition` for `color`, else `native`.
pub fn look_text(key: &str, look: Option<&AnchorLook>, native: Color32) -> Color32 {
    super::underlay::claim_words_of(key);
    let Some(look) = look else {
        return native;
    };
    let spec = host(key, |h, _| Some(moving(&h.style, "color"))).flatten();
    host_moved(key, "look-color", look.text, spec, |m| &mut m.colors).unwrap_or(native)
}

fn paint_with(
    ui: &egui::Ui,
    key: &str,
    look: &AnchorLook,
    r: Rect,
    native: CornerRadius,
    native_fill: Color32,
) {
    // A box with a `transform` is drawn where the transform puts it, a
    // fraction of a pixel included, its edges shaded where they cross a
    // pixel: Chromium lays it out and moves it as a whole, where it puts
    // an unmoved box's edges on whole pixels (the cotton candy family's
    // `translateY(-1.1em)` song list box: its border from 490.6, not 491).
    if look.has_translate() {
        let layer = ui.layer_id();
        let start = ui.ctx().graphics_mut(|g| g.entry(layer).next_idx());
        paint_box(ui, key, look, r, native, native_fill);
        ui.ctx().graphics_mut(|g| {
            let list = g.entry(layer);
            for i in start.0..list.next_idx().0 {
                list.mutate_shape(egui::layers::ShapeIdx(i), |c| unsnap(&mut c.shape));
            }
        });
    } else {
        paint_box(ui, key, look, r, native, native_fill);
    }
}

/// Every rectangle in `shape` drawn where it is, not on whole pixels.
fn unsnap(shape: &mut egui::Shape) {
    match shape {
        egui::Shape::Rect(rect) => rect.round_to_pixels = Some(false),
        egui::Shape::Vec(shapes) => shapes.iter_mut().for_each(unsnap),
        _ => {}
    }
}

fn push_outer_shadows(
    shapes: &mut Vec<egui::Shape>,
    r: Rect,
    corner: CornerRadius,
    look: &AnchorLook,
    opacity: f32,
) {
    let mut painted_any = false;
    for layer in look.box_shadows.iter().rev().filter(|l| !l.inset) {
        painted_any = true;
        if let Some(shape) = super::outer_shadow_layer_shape(r, corner, layer, opacity) {
            shapes.push(shape);
        }
    }
    if !painted_any && let Some(mut shadow) = look.shadow {
        if opacity < 1.0 {
            shadow.color = shadow.color.gamma_multiply(opacity);
        }
        let shape = super::outer_shadow_shape(r, corner, shadow);
        if !matches!(shape, egui::Shape::Noop) {
            shapes.push(shape);
        }
    }
}

fn paint_outer_shadows(
    painter: &egui::Painter,
    r: Rect,
    corner: CornerRadius,
    look: &AnchorLook,
    opacity: f32,
) {
    let mut painted_any = false;
    for layer in look.box_shadows.iter().rev().filter(|l| !l.inset) {
        painted_any = true;
        super::paint_outer_shadow_layer(painter, r, corner, layer, opacity);
    }
    if !painted_any && let Some(mut shadow) = look.shadow {
        if opacity < 1.0 {
            shadow.color = shadow.color.gamma_multiply(opacity);
        }
        super::paint_outer_shadow(painter, r, corner, shadow);
    }
}

fn push_inset_shadows(
    shapes: &mut Vec<egui::Shape>,
    r: Rect,
    corner: CornerRadius,
    look: &AnchorLook,
    opacity: f32,
) {
    let mut painted_any = false;
    for layer in look.box_shadows.iter().rev().filter(|l| l.inset) {
        painted_any = true;
        if let Some(shape) = super::super::shadow_shader::inset_shape(r, corner, layer, opacity) {
            shapes.push(shape);
        }
    }
    if !painted_any && let Some((color, blur, spread)) = look.glow {
        let fallback = super::super::theme_layout::BoxShadowLayer {
            offset_x: 0.0,
            offset_y: 0.0,
            blur,
            spread,
            color,
            inset: true,
        };
        if let Some(shape) = super::super::shadow_shader::inset_shape(r, corner, &fallback, opacity)
        {
            shapes.push(shape);
        }
    }
}

fn paint_inset_shadows(
    painter: &egui::Painter,
    r: Rect,
    corner: CornerRadius,
    look: &AnchorLook,
    opacity: f32,
) {
    let mut painted_any = false;
    for layer in look.box_shadows.iter().rev().filter(|l| l.inset) {
        painted_any = true;
        super::paint_inset_shadow_layer(painter, r, corner, layer, opacity);
    }
    if !painted_any && let Some((color, blur, spread)) = look.glow {
        super::paint_inset_glow_at(painter, r, corner, color, blur, spread, opacity);
    }
}

fn paint_box(
    ui: &egui::Ui,
    key: &str,
    look: &AnchorLook,
    r: Rect,
    native: CornerRadius,
    native_fill: Color32,
) {
    let corner = look.corners_for(r, native);
    let painter = ui.painter();
    let opacity = painter.opacity();
    // What lies behind the box, filtered, before anything of the box.
    if let Some(backdrop) = &look.backdrop {
        super::super::backdrop::paint(painter, r, corner, backdrop);
        super::underlay::claim_backdrop_of(key);
    }
    if look.has_outer_shadow() {
        paint_outer_shadows(painter, r, corner, look, opacity);
        super::underlay::claim_shadow_of(key);
    }
    let spec = host(key, |h, _| Some(moving(&h.style, "background-color"))).flatten();
    let fill =
        host_moved(key, "look-fill", look.fill, spec, |m| &mut m.colors).unwrap_or(native_fill);
    if let Some(ramp) = &look.ramp {
        super::super::theme_gradient::paint(
            painter,
            r,
            Some(corner),
            ramp,
            ramp.angle,
            ramp.position,
        );
    } else if fill.a() > 0 {
        painter.rect_filled(r, corner, fill);
    }
    if look.fill.is_some() || fill.a() > 0 {
        super::underlay::claim_fill_of(key);
    }
    // Gradients, pictures, `::before` / `::after` boxes and borders (on
    // every side or some, including `border-image` and styled borders).
    if look.layers {
        super::paint_look_layers(ui, key, r, Some(corner), look.backdrop.is_some());
        if super::has_paint_layers(key) {
            super::underlay::claim_layers_of(key);
        }
        if look.sides.is_some()
            || look.sides_styled.is_some()
            || look.border_image.is_some()
            || super::has_border_layer(key)
        {
            super::underlay::claim_border_of(key);
        }
    } else if let Some((sides, ref grad)) = look.border_image {
        paint_border_image(painter, r, sides, grad);
        super::underlay::claim_border_of(key);
    } else if let Some(ref bs) = look.sides_styled {
        paint_sides_styled(painter, r, corner, bs);
        super::underlay::claim_border_of(key);
    } else if let Some((sides, color)) = look.sides {
        paint_sides_styled(painter, r, corner, &BorderSides::solid(sides, color));
        super::underlay::claim_border_of(key);
    }
    if look.has_inset_shadow() {
        paint_inset_shadows(painter, r, corner, look, opacity);
        super::underlay::claim_border_of(key);
    }
    super::underlay::part_painted(ui, key);
}

/// Clamps `[nw, ne, se, sw]` radii proportionally to `r`'s size per CSS
/// Backgrounds & Borders Level 3.
fn clamp_corner_radii(r: Rect, corners: CornerRadius) -> [f32; 4] {
    let w = r.width().max(0.0);
    let h = r.height().max(0.0);
    let rad = [
        f32::from(corners.nw),
        f32::from(corners.ne),
        f32::from(corners.se),
        f32::from(corners.sw),
    ];
    let mut f = 1.0_f32;
    for (sum, lim) in [
        (rad[0] + rad[1], w),
        (rad[2] + rad[3], w),
        (rad[0] + rad[3], h),
        (rad[1] + rad[2], h),
    ] {
        if sum > lim && sum > 0.0 {
            f = f.min(lim / sum);
        }
    }
    rad.map(|v| v * f)
}

/// Clamps border widths `[t, r, b, l]` proportionally when opposing sides
/// exceed the box dimensions.
fn clamp_side_widths(r: Rect, widths: [f32; 4]) -> [f32; 4] {
    let [mut t, mut right, mut b, mut l] = widths.map(|v| v.max(0.0));
    let w = r.width().max(0.0);
    let h = r.height().max(0.0);
    if t + b > h && t + b > 0.0 {
        let s = h / (t + b);
        t *= s;
        b *= s;
    }
    if l + right > w && l + right > 0.0 {
        let s = w / (l + right);
        l *= s;
        right *= s;
    }
    [t, right, b, l]
}

/// Samples a corner arc from `a0` to `a1` (radians, y-down clockwise),
/// returning `(outer_pos, inner_pos)` pairs along the non-overlapping mitered
/// rounded border ribbon.
#[allow(clippy::too_many_arguments)]
fn push_corner_arc(
    outer: &mut Vec<egui::Pos2>,
    inner: &mut Vec<egui::Pos2>,
    out_center: egui::Pos2,
    out_r: f32,
    in_center: egui::Pos2,
    in_rx: f32,
    in_ry: f32,
    a0: f32,
    a1: f32,
) {
    if out_r < 0.5 {
        outer.push(out_center);
        inner.push(in_center);
        return;
    }
    let span = (a1 - a0).abs();
    let steps = if span < 1e-4 {
        0
    } else {
        (((out_r * span * 0.5).ceil() as usize).clamp(6, 24)).max(1)
    };
    for i in 0..=steps {
        let frac = if steps == 0 {
            0.0
        } else {
            i as f32 / steps as f32
        };
        let a = a0 + (a1 - a0) * frac;
        let (sa, ca) = a.sin_cos();
        outer.push(egui::pos2(
            out_center.x + out_r * ca,
            out_center.y + out_r * sa,
        ));
        inner.push(egui::pos2(
            in_center.x + in_rx * ca,
            in_center.y + in_ry * sa,
        ));
    }
}

/// Emits one non-overlapping mitered solid border side mesh following `corners`.
fn paint_solid_side(
    painter: &egui::Painter,
    r: Rect,
    corners: [f32; 4],
    widths: [f32; 4],
    side: usize,
    color: Color32,
) {
    use std::f32::consts::{FRAC_PI_2, PI};
    let [t, right, b, l] = widths;
    if widths[side] <= 0.0 || color.a() == 0 {
        return;
    }
    let [rnw, rne, rse, rsw] = corners;
    let split = |w_a: f32, w_b: f32, a_start: f32| -> f32 {
        let sum = w_a + w_b;
        if sum > 1e-5 {
            a_start + FRAC_PI_2 * (w_a / sum)
        } else {
            a_start + FRAC_PI_2 * 0.5
        }
    };
    let s_nw = split(l, t, PI);
    let s_ne = split(t, right, 1.5 * PI);
    let s_se = split(right, b, 0.0);
    let s_sw = split(b, l, FRAC_PI_2);

    let nw_oc = egui::pos2(r.min.x + rnw, r.min.y + rnw);
    let ne_oc = egui::pos2(r.max.x - rne, r.min.y + rne);
    let se_oc = egui::pos2(r.max.x - rse, r.max.y - rse);
    let sw_oc = egui::pos2(r.min.x + rsw, r.max.y - rsw);

    let nw_irx = (rnw - l).max(0.0);
    let nw_iry = (rnw - t).max(0.0);
    let ne_irx = (rne - right).max(0.0);
    let ne_iry = (rne - t).max(0.0);
    let se_irx = (rse - right).max(0.0);
    let se_iry = (rse - b).max(0.0);
    let sw_irx = (rsw - l).max(0.0);
    let sw_iry = (rsw - b).max(0.0);

    let nw_ic = egui::pos2(r.min.x + l + nw_irx, r.min.y + t + nw_iry);
    let ne_ic = egui::pos2(r.max.x - right - ne_irx, r.min.y + t + ne_iry);
    let se_ic = egui::pos2(r.max.x - right - se_irx, r.max.y - b - se_iry);
    let sw_ic = egui::pos2(r.min.x + l + sw_irx, r.max.y - b - sw_iry);

    let mut outer = Vec::with_capacity(32);
    let mut inner = Vec::with_capacity(32);
    match side {
        0 => {
            // Top: NW corner (s_nw..1.5*PI) -> NE corner (1.5*PI..s_ne).
            push_corner_arc(
                &mut outer,
                &mut inner,
                nw_oc,
                rnw,
                nw_ic,
                nw_irx,
                nw_iry,
                s_nw,
                1.5 * PI,
            );
            push_corner_arc(
                &mut outer,
                &mut inner,
                ne_oc,
                rne,
                ne_ic,
                ne_irx,
                ne_iry,
                1.5 * PI,
                s_ne,
            );
        }
        1 => {
            // Right: NE corner (s_ne..2*PI) -> SE corner (0..s_se).
            push_corner_arc(
                &mut outer,
                &mut inner,
                ne_oc,
                rne,
                ne_ic,
                ne_irx,
                ne_iry,
                s_ne,
                2.0 * PI,
            );
            push_corner_arc(
                &mut outer, &mut inner, se_oc, rse, se_ic, se_irx, se_iry, 0.0, s_se,
            );
        }
        2 => {
            // Bottom: SE corner (s_se..0.5*PI) -> SW corner (0.5*PI..s_sw).
            push_corner_arc(
                &mut outer, &mut inner, se_oc, rse, se_ic, se_irx, se_iry, s_se, FRAC_PI_2,
            );
            push_corner_arc(
                &mut outer, &mut inner, sw_oc, rsw, sw_ic, sw_irx, sw_iry, FRAC_PI_2, s_sw,
            );
        }
        _ => {
            // Left: SW corner (s_sw..PI) -> NW corner (PI..s_nw).
            push_corner_arc(
                &mut outer, &mut inner, sw_oc, rsw, sw_ic, sw_irx, sw_iry, s_sw, PI,
            );
            push_corner_arc(
                &mut outer, &mut inner, nw_oc, rnw, nw_ic, nw_irx, nw_iry, PI, s_nw,
            );
        }
    }
    if outer.len() < 2 {
        return;
    }
    let mut mesh = egui::Mesh::default();
    mesh.vertices.reserve(outer.len() * 2);
    mesh.indices.reserve((outer.len() - 1) * 6);
    for (o, i) in outer.iter().zip(&inner) {
        mesh.colored_vertex(*o, color);
        mesh.colored_vertex(*i, color);
    }
    for k in 0..(outer.len() - 1) as u32 {
        let a = k * 2;
        mesh.add_triangle(a, a + 2, a + 1);
        mesh.add_triangle(a + 1, a + 2, a + 3);
    }
    painter.add(egui::Shape::mesh(mesh));
}

/// Centerline polyline for one side of a rounded border inset by `widths`.
fn side_centerline(r: Rect, corners: [f32; 4], widths: [f32; 4], side: usize) -> Vec<egui::Pos2> {
    use std::f32::consts::{FRAC_PI_2, PI};
    let [t, right, b, l] = widths;
    let [rnw, rne, rse, rsw] = corners;
    let split = |w_a: f32, w_b: f32, a_start: f32| -> f32 {
        let sum = w_a + w_b;
        if sum > 1e-5 {
            a_start + FRAC_PI_2 * (w_a / sum)
        } else {
            a_start + FRAC_PI_2 * 0.5
        }
    };
    let s_nw = split(l, t, PI);
    let s_ne = split(t, right, 1.5 * PI);
    let s_se = split(right, b, 0.0);
    let s_sw = split(b, l, FRAC_PI_2);

    let mut pts = Vec::with_capacity(24);
    let mut push_arc = |cx: f32, cy: f32, rx: f32, ry: f32, a0: f32, a1: f32| {
        let max_r = rx.max(ry);
        if max_r < 0.5 {
            pts.push(egui::pos2(cx, cy));
            return;
        }
        let steps = (((max_r * (a1 - a0).abs() * 0.5).ceil() as usize).clamp(4, 20)).max(1);
        for i in 0..=steps {
            let a = a0 + (a1 - a0) * (i as f32 / steps as f32);
            let (sa, ca) = a.sin_cos();
            pts.push(egui::pos2(cx + rx * ca, cy + ry * sa));
        }
    };
    let nw_rx = (rnw - l * 0.5).max(0.0);
    let nw_ry = (rnw - t * 0.5).max(0.0);
    let ne_rx = (rne - right * 0.5).max(0.0);
    let ne_ry = (rne - t * 0.5).max(0.0);
    let se_rx = (rse - right * 0.5).max(0.0);
    let se_ry = (rse - b * 0.5).max(0.0);
    let sw_rx = (rsw - l * 0.5).max(0.0);
    let sw_ry = (rsw - b * 0.5).max(0.0);

    let nw_c = (r.min.x + l * 0.5 + nw_rx, r.min.y + t * 0.5 + nw_ry);
    let ne_c = (r.max.x - right * 0.5 - ne_rx, r.min.y + t * 0.5 + ne_ry);
    let se_c = (r.max.x - right * 0.5 - se_rx, r.max.y - b * 0.5 - se_ry);
    let sw_c = (r.min.x + l * 0.5 + sw_rx, r.max.y - b * 0.5 - sw_ry);

    match side {
        0 => {
            push_arc(nw_c.0, nw_c.1, nw_rx, nw_ry, s_nw, 1.5 * PI);
            push_arc(ne_c.0, ne_c.1, ne_rx, ne_ry, 1.5 * PI, s_ne);
        }
        1 => {
            push_arc(ne_c.0, ne_c.1, ne_rx, ne_ry, s_ne, 2.0 * PI);
            push_arc(se_c.0, se_c.1, se_rx, se_ry, 0.0, s_se);
        }
        2 => {
            push_arc(se_c.0, se_c.1, se_rx, se_ry, s_se, FRAC_PI_2);
            push_arc(sw_c.0, sw_c.1, sw_rx, sw_ry, FRAC_PI_2, s_sw);
        }
        _ => {
            push_arc(sw_c.0, sw_c.1, sw_rx, sw_ry, s_sw, PI);
            push_arc(nw_c.0, nw_c.1, nw_rx, nw_ry, PI, s_nw);
        }
    }
    pts.dedup_by(|a, b| (*a - *b).length_sq() < 1e-4);
    pts
}

/// Paints a dashed or dotted stroke along `pts` (either open per side or closed).
pub(super) fn paint_styled_polyline(
    painter: &egui::Painter,
    pts: &[egui::Pos2],
    closed: bool,
    width: f32,
    color: Color32,
    style: BorderStyle,
) {
    if pts.len() < 2 || width <= 0.0 || color.a() == 0 {
        return;
    }
    // Build cumulative arc lengths.
    let seg_count = if closed { pts.len() } else { pts.len() - 1 };
    let mut cum = Vec::with_capacity(seg_count + 1);
    cum.push(0.0_f32);
    let mut total = 0.0_f32;
    for i in 0..seg_count {
        let a = pts[i];
        let b = pts[(i + 1) % pts.len()];
        total += (b - a).length();
        cum.push(total);
    }
    if total < 1e-3 {
        return;
    }
    let sample_at = |dist: f32| -> egui::Pos2 {
        let d = dist.clamp(0.0, total);
        let idx = cum
            .partition_point(|&v| v < d)
            .saturating_sub(1)
            .min(seg_count - 1);
        let seg_len = (cum[idx + 1] - cum[idx]).max(1e-6);
        let frac = ((d - cum[idx]) / seg_len).clamp(0.0, 1.0);
        pts[idx].lerp(pts[(idx + 1) % pts.len()], frac)
    };
    match style {
        BorderStyle::Dotted => {
            let radius = (width * 0.5).max(0.5);
            let step = (width * 2.0).max(2.0);
            let count = (total / step).floor().max(1.0) as usize;
            let spacing = total / count as f32;
            let start = if closed { 0.0 } else { radius.min(total * 0.5) };
            let mut d = start;
            while d <= total - if closed { spacing * 0.25 } else { 0.0 } + 1e-3 {
                painter.circle_filled(sample_at(d), radius, color);
                d += spacing;
            }
        }
        BorderStyle::Dashed => {
            let dash = (width * 3.0).max(4.0);
            let gap = (width * 1.8).max(2.5);
            let period = dash + gap;
            let stroke = egui::Stroke::new(width, color);
            let mut d = 0.0_f32;
            while d < total - 1e-3 {
                let d_end = (d + dash).min(total);
                if d_end - d > 0.25 {
                    let mut run = Vec::with_capacity(4);
                    run.push(sample_at(d));
                    // Include intermediate polyline vertices inside `(d, d_end)`
                    // so dashes bend cleanly around rounded corners.
                    let start_idx = cum.partition_point(|&v| v <= d);
                    for (k, &len) in cum.iter().enumerate().skip(start_idx) {
                        if len >= d_end {
                            break;
                        }
                        run.push(pts[k % pts.len()]);
                    }
                    run.push(sample_at(d_end));
                    painter.add(egui::Shape::line(run, stroke));
                }
                d += period;
            }
        }
        BorderStyle::Solid | BorderStyle::Double | BorderStyle::None => {}
    }
}

/// Paints a full 4-side border following `corners`, with non-overlapping
/// mitered corner joins (so translucent borders never double-blend at corners)
/// and clean `solid`, `dashed`, `dotted`, and `double` styles.
pub fn paint_sides_styled(
    painter: &egui::Painter,
    r: Rect,
    corners: CornerRadius,
    border: &BorderSides,
) {
    if !r.is_positive() || !border.has_visible_side() {
        return;
    }
    if let Some((w, color)) = border.uniform_solid() {
        painter.rect_stroke(
            r,
            corners,
            egui::Stroke::new(w, color),
            egui::StrokeKind::Inside,
        );
        return;
    }
    let widths = clamp_side_widths(r, border.widths);
    let rad = clamp_corner_radii(r, corners);

    // Uniform dashed / dotted / double fast paths around the whole perimeter.
    let all_same_w = widths[0] > 0.0 && widths.iter().all(|w| (*w - widths[0]).abs() < 0.01);
    let all_same_c =
        border.colors[0].a() > 0 && border.colors.iter().all(|c| *c == border.colors[0]);
    let all_same_s = border.styles.iter().all(|s| *s == border.styles[0]);
    if all_same_w && all_same_c && all_same_s {
        let w = widths[0];
        let color = border.colors[0];
        match border.styles[0] {
            BorderStyle::Double => {
                if w < 3.0 {
                    painter.rect_stroke(
                        r,
                        corners,
                        egui::Stroke::new(w, color),
                        egui::StrokeKind::Inside,
                    );
                } else {
                    let band = (w / 3.0).floor().max(1.0);
                    painter.rect_stroke(
                        r,
                        corners,
                        egui::Stroke::new(band, color),
                        egui::StrokeKind::Inside,
                    );
                    let inset = w - band;
                    let inner_r = r.shrink(inset);
                    if inner_r.is_positive() {
                        let shrink_c =
                            |v: u8| (f32::from(v) - inset).max(0.0).clamp(0.0, 255.0).round() as u8;
                        let inner_cr = CornerRadius {
                            nw: shrink_c(corners.nw),
                            ne: shrink_c(corners.ne),
                            se: shrink_c(corners.se),
                            sw: shrink_c(corners.sw),
                        };
                        painter.rect_stroke(
                            inner_r,
                            inner_cr,
                            egui::Stroke::new(band, color),
                            egui::StrokeKind::Inside,
                        );
                    }
                }
                return;
            }
            BorderStyle::Dashed | BorderStyle::Dotted => {
                let half = w * 0.5;
                let center_r = r.shrink(half);
                if center_r.is_positive() {
                    let shrink_c =
                        |v: u8| (f32::from(v) - half).max(0.0).clamp(0.0, 255.0).round() as u8;
                    let center_cr = CornerRadius {
                        nw: shrink_c(corners.nw),
                        ne: shrink_c(corners.ne),
                        se: shrink_c(corners.se),
                        sw: shrink_c(corners.sw),
                    };
                    let loop_pts = super::rounded_outline(center_r, center_cr);
                    paint_styled_polyline(painter, &loop_pts, true, w, color, border.styles[0]);
                }
                return;
            }
            BorderStyle::Solid | BorderStyle::None => {}
        }
    }

    // Per-side rendering with non-overlapping mitered joins.
    for side in 0..4 {
        let w = widths[side];
        let color = border.colors[side];
        let style = border.styles[side];
        if w <= 0.0 || color.a() == 0 || style == BorderStyle::None {
            continue;
        }
        match style {
            BorderStyle::Solid => paint_solid_side(painter, r, rad, widths, side, color),
            BorderStyle::Double => {
                if w < 3.0 {
                    paint_solid_side(painter, r, rad, widths, side, color);
                } else {
                    let band = (w / 3.0).floor().max(1.0);
                    let outer_w = widths.map(|v| v.min(band));
                    paint_solid_side(painter, r, rad, outer_w, side, color);
                    let inset = w - band;
                    let inner_r = Rect::from_min_max(
                        egui::pos2(
                            r.min.x
                                + if widths[3] >= 3.0 {
                                    widths[3] - (widths[3] / 3.0).floor().max(1.0)
                                } else {
                                    0.0
                                },
                            r.min.y
                                + if widths[0] >= 3.0 {
                                    widths[0] - (widths[0] / 3.0).floor().max(1.0)
                                } else {
                                    0.0
                                },
                        ),
                        egui::pos2(
                            r.max.x
                                - if widths[1] >= 3.0 {
                                    widths[1] - (widths[1] / 3.0).floor().max(1.0)
                                } else {
                                    0.0
                                },
                            r.max.y
                                - if widths[2] >= 3.0 {
                                    widths[2] - (widths[2] / 3.0).floor().max(1.0)
                                } else {
                                    0.0
                                },
                        ),
                    );
                    if inner_r.is_positive() {
                        let inner_rad = rad.map(|v| (v - inset).max(0.0));
                        paint_solid_side(painter, inner_r, inner_rad, outer_w, side, color);
                    }
                }
            }
            BorderStyle::Dashed | BorderStyle::Dotted => {
                let pts = side_centerline(r, rad, widths, side);
                paint_styled_polyline(painter, &pts, false, w, color, style);
            }
            BorderStyle::None => {}
        }
    }
}

/// Paints `border-image` gradient strips for every positive side in `sides`
/// (`[top, right, bottom, left]`) inside `rect`, supporting both horizontal /
/// vertical strips (with fractional pixel coverage on thin 1-2 px dividers)
/// and arbitrary angled gradients clipped to non-overlapping mitered trapezoids.
pub(super) fn paint_border_image(
    painter: &egui::Painter,
    rect: Rect,
    sides: [f32; 4],
    g: &super::super::theme_gradient::Angled,
) {
    if !rect.is_positive() {
        return;
    }
    let widths = clamp_side_widths(rect, sides);
    let [t, right, b, l] = widths;
    if t <= 0.0 && right <= 0.0 && b <= 0.0 && l <= 0.0 {
        return;
    }
    let line = super::super::theme_gradient::line_length(g, rect.size());
    let g = &*super::super::theme_gradient::for_line(g, line);
    let norm_angle = g.angle.rem_euclid(360.0);
    let horizontal = (norm_angle - 90.0).abs() < 0.01 || (norm_angle - 270.0).abs() < 0.01;
    let vertical = norm_angle.abs() < 0.01 || (norm_angle - 180.0).abs() < 0.01;

    if !horizontal && !vertical {
        // Diagonal / arbitrary angle: generate the box-wide gradient mesh once
        // and clip it to each non-overlapping mitered side trapezoid.
        let Some(full) = super::super::theme_gradient::mesh(rect, None, g, g.angle, g.position)
        else {
            return;
        };
        let traps = [
            (
                t,
                [
                    rect.left_top(),
                    rect.right_top(),
                    egui::pos2(rect.max.x - right, rect.min.y + t),
                    egui::pos2(rect.min.x + l, rect.min.y + t),
                ],
            ),
            (
                right,
                [
                    rect.right_top(),
                    rect.right_bottom(),
                    egui::pos2(rect.max.x - right, rect.max.y - b),
                    egui::pos2(rect.max.x - right, rect.min.y + t),
                ],
            ),
            (
                b,
                [
                    rect.right_bottom(),
                    rect.left_bottom(),
                    egui::pos2(rect.min.x + l, rect.max.y - b),
                    egui::pos2(rect.max.x - right, rect.max.y - b),
                ],
            ),
            (
                l,
                [
                    rect.left_bottom(),
                    rect.left_top(),
                    egui::pos2(rect.min.x + l, rect.min.y + t),
                    egui::pos2(rect.min.x + l, rect.max.y - b),
                ],
            ),
        ];
        for (w, poly) in traps {
            if w > 0.0 {
                let clipped = super::clip_mesh(&full, &poly);
                if !clipped.vertices.is_empty() {
                    painter.add(egui::Shape::mesh(clipped));
                }
            }
        }
        return;
    }

    let strips = [
        (
            t,
            Rect::from_min_max(rect.min, egui::pos2(rect.max.x, rect.min.y + t)),
        ),
        (
            right,
            Rect::from_min_max(
                egui::pos2(rect.max.x - right, rect.min.y + t),
                egui::pos2(rect.max.x, rect.max.y - b),
            ),
        ),
        (
            b,
            Rect::from_min_max(egui::pos2(rect.min.x, rect.max.y - b), rect.max),
        ),
        (
            l,
            Rect::from_min_max(
                egui::pos2(rect.min.x, rect.min.y + t),
                egui::pos2(rect.min.x + l, rect.max.y - b),
            ),
        ),
    ];
    for (w, strip) in strips {
        if w <= 0.0 || !strip.is_positive() {
            continue;
        }
        let (from, to) = if horizontal {
            let f = (strip.min.x - rect.min.x) / rect.width().max(1.0);
            let e = (strip.max.x - rect.min.x) / rect.width().max(1.0);
            if (norm_angle - 270.0).abs() < 0.01 {
                (1.0 - e, 1.0 - f)
            } else {
                (f, e)
            }
        } else {
            let f = (strip.min.y - rect.min.y) / rect.height().max(1.0);
            let e = (strip.max.y - rect.min.y) / rect.height().max(1.0);
            if norm_angle.abs() < 0.01 {
                (1.0 - e, 1.0 - f)
            } else {
                (f, e)
            }
        };
        let part: std::borrow::Cow<'_, super::super::theme_gradient::Angled> =
            if (to - from) < 1.0 - 1e-3 {
                let mut sliced = g.clone();
                sliced.stops = (0..=8)
                    .map(|i| {
                        let at = i as f32 / 8.0;
                        (
                            at,
                            super::super::theme_gradient::color_at(g, from + (to - from) * at),
                        )
                    })
                    .collect();
                std::borrow::Cow::Owned(sliced)
            } else {
                std::borrow::Cow::Borrowed(g)
            };
        super::super::theme_gradient::paint(painter, strip, None, &part, g.angle, g.position);
    }
}

/// A border on the sides that have one, inside `r`.
pub fn paint_sides(painter: &egui::Painter, r: Rect, sides: [f32; 4], color: Color32) {
    paint_sides_styled(
        painter,
        r,
        CornerRadius::ZERO,
        &BorderSides::solid(sides, color),
    );
}

/// What stands on the frame [`crate::ui::widgets::menu_frame`] gives a popup
/// menu whose box a theme paints beyond one colour (a gradient, a picture, a
/// border, a `::before` box): a line without a width, in a colour nothing
/// else uses, which `paint_menu_boxes` replaces at the frame's end with the
/// theme's box, in the menu's own rect. egui's frames take one colour, and
/// every menu shares that frame, so the box is laid in where the frame put
/// it.
pub const MENU_BOX_MARK: Color32 = Color32::from_rgba_premultiplied(60, 20, 80, 100);

/// That on egui's submenu frames (`window_stroke`) while a theme gives
/// TIDAL's submenu box (`div._subMenu_706d970`) a look: replaced at the
/// frame's end like [`MENU_BOX_MARK`], with the submenu's box.
pub const SUBMENU_BOX_MARK: Color32 = Color32::from_rgba_premultiplied(20, 60, 80, 100);

/// `frame` with `mark` on it, as large as it was. Its fill stays the menu's:
/// a list in it that scrolls fades into that.
pub fn marked(frame: egui::Frame, mark: Color32) -> egui::Frame {
    let line = egui::Margin::same(frame.stroke.width.round() as i8);
    egui::Frame {
        inner_margin: frame.inner_margin + line,
        stroke: egui::Stroke::new(0.0, mark),
        ..frame
    }
}

/// How opaque a frame's box with `mark` on it is (a menu fading in multiplies
/// the mark like every colour in it), `None` without the mark.
pub fn mark_opacity(frame: &egui::epaint::RectShape, mark: Color32) -> Option<f32> {
    let line = frame.stroke.color;
    let share = f32::from(line.a()) / f32::from(mark.a());
    let near = |i: usize| (f32::from(line[i]) - f32::from(mark[i]) * share).abs() <= 1.0;
    (frame.stroke.width == 0.0 && line.a() >= 4 && (0..3).all(near)).then_some(share)
}

/// Which box a marked frame stands for: `Some((false, opacity))` for a
/// menu's ([`MENU_BOX_MARK`]), `Some((true, opacity))` for a submenu's
/// ([`SUBMENU_BOX_MARK`]).
fn mark_kind(frame: &egui::epaint::RectShape) -> Option<(bool, f32)> {
    let kind = |sub, mark| mark_opacity(frame, mark).map(|o| (sub, o));
    kind(false, MENU_BOX_MARK).or_else(|| kind(true, SUBMENU_BOX_MARK))
}

/// The look a theme gives TIDAL's submenu box (`div._subMenu_706d970`,
/// inside a menu row: Cotton Candy Nights' gradient), when it paints one.
pub fn submenu_box_look() -> Option<Arc<AnchorLook>> {
    if !on() {
        return None;
    }
    anchor_look(crate::luna::dom_anchors::keys::THEME_SUBMENU).filter(|l| l.paints_box())
}

/// The looks of TIDAL's menu box under a theme, when they are more than a
/// colour: the popover round the menu and the menu itself
/// (`div._contextMenu_[role=menu]`, whose fill the palette takes already).
/// `None` while the menus keep their one-colour frame.
pub fn menu_box_looks() -> Option<[Option<Arc<AnchorLook>>; 2]> {
    use crate::luna::dom_anchors::keys::{THEME_MENU, THEME_MENU_BOX};
    if !on() {
        return None;
    }
    let outer = anchor_look(THEME_MENU_BOX);
    let menu = anchor_look(THEME_MENU);
    let more = |l: &Option<Arc<AnchorLook>>| {
        l.as_ref().is_some_and(|l| {
            l.backdrop.is_some()
                || l.layers
                || l.sides.is_some()
                || l.sides_styled.is_some()
                || l.border_image.is_some()
                || l.has_outer_shadow()
                || l.has_inset_shadow()
        })
    };
    let outer_more = outer.as_ref().is_some_and(|l| l.paints_box());
    (outer_more || more(&menu)).then_some([outer, menu])
}

/// Whether the theme gives TIDAL's context menu (`div._contextMenu_
/// [role=menu]`) a fully transparent `background-color` of its own.
pub fn menu_see_through() -> bool {
    host(crate::luna::dom_anchors::keys::THEME_MENU, |h, vars| {
        style_color(&h.style, |s| s.background_color.as_ref(), vars)
    })
    .is_some_and(|c| c.a() == 0)
}

/// Lays the theme's menu box ([`menu_box_looks`]) into every menu frame
/// with [`MENU_BOX_MARK`] on it this frame: the menu's colour
/// (`native_fill`, the palette's), then the popover's and the menu's boxes.
pub fn paint_menu_boxes(ctx: &egui::Context, native_fill: Color32) {
    use crate::luna::dom_anchors::keys::{CONTEXT_MENU, THEME_MENU, THEME_MENU_BOX, THEME_SUBMENU};
    let menus = menu_box_looks();
    let submenu = submenu_box_look();
    if menus.is_none() && submenu.is_none() {
        return;
    }
    // The marked frames: layer, shape index, rect, clip, corners, opacity
    // and whether it is a submenu's.
    let layers: Vec<egui::LayerId> = ctx.memory(|m| m.layer_ids().collect());
    let mut marked = Vec::new();
    ctx.graphics(|g| {
        for layer in &layers {
            let Some(list) = g.get(*layer) else {
                continue;
            };
            for (i, c) in list.all_entries().enumerate() {
                if let Some((rect, corner, (sub, opacity))) = marked_rect(&c.shape) {
                    marked.push((*layer, i, rect, c.clip_rect, corner, opacity, sub));
                }
            }
        }
    });
    for (layer, index, rect, clip, corner, opacity, sub) in marked {
        let scratch = egui::LayerId::new(
            layer.order,
            egui::Id::new("anchor-look-menu").with(layer.id).with(index),
        );
        let mut ui = egui::Ui::new(
            ctx.clone(),
            scratch.id,
            egui::UiBuilder::new().layer_id(scratch).max_rect(rect),
        );
        ui.multiply_opacity(opacity);
        if sub {
            // The submenu's box: its fill (or the menu's colour where it
            // gives none), gradients, borders and glow.
            if let Some(look) = &submenu {
                paint_with(&ui, THEME_SUBMENU, look, rect, corner, native_fill);
            } else {
                ui.painter().rect_filled(rect, corner, native_fill);
            }
        } else {
            // A menu the theme makes see-through (`background-color:
            // transparent`) has nothing of TIDAL's under the theme's box:
            // its `::before` glass lies over the page (half black over the
            // blurred page), not over the menu's colour. When the menu itself
            // carries a `backdrop-filter` or outer shadow, defer its fill
            // into `paint_with` so the backdrop and shadow paint underneath
            // the menu fill instead of on top of it.
            let [outer, menu] = menus.clone().unwrap_or_default();
            let see_through = menu_see_through();
            let outer_defers = outer
                .as_ref()
                .is_some_and(|l| l.backdrop.is_some() || l.has_outer_shadow());
            let menu_defers = menu
                .as_ref()
                .is_some_and(|l| l.backdrop.is_some() || l.has_outer_shadow());
            let defer_fill = !see_through && (outer_defers || menu_defers);
            if !see_through && !defer_fill {
                ui.painter().rect_filled(rect, corner, native_fill);
                super::underlay::claim_fill_of(CONTEXT_MENU);
            }
            let mut deferred_painted = false;
            for (key, look) in [(THEME_MENU_BOX, &outer), (THEME_MENU, &menu)] {
                if let Some(look) = look {
                    // The menu's own fill is the palette's, laid already or
                    // passed here under its (or the outer box's) backdrop/shadow.
                    let pass_to_outer = key == THEME_MENU_BOX
                        && defer_fill
                        && menu.is_none()
                        && look.fill.is_none();
                    let (boxed_fill, pass_native) = if key == THEME_MENU_BOX {
                        (
                            look.fill,
                            if pass_to_outer {
                                native_fill
                            } else {
                                Color32::TRANSPARENT
                            },
                        )
                    } else if defer_fill {
                        (None, native_fill)
                    } else {
                        (None, Color32::TRANSPARENT)
                    };
                    let boxed = AnchorLook {
                        fill: boxed_fill,
                        ..AnchorLook::clone(look)
                    };
                    paint_with(&ui, key, &boxed, rect, corner, pass_native);
                    if key == THEME_MENU_BOX {
                        if look.fill.is_some() {
                            super::underlay::claim_fill_of(THEME_MENU_BOX);
                        }
                        if pass_to_outer {
                            super::underlay::claim_fill_of(CONTEXT_MENU);
                            deferred_painted = true;
                        }
                    } else if key == THEME_MENU {
                        if defer_fill {
                            super::underlay::claim_fill_of(CONTEXT_MENU);
                            deferred_painted = true;
                        }
                        if look.backdrop.is_some() {
                            super::underlay::claim_backdrop_of(CONTEXT_MENU);
                        }
                        if look.has_outer_shadow() {
                            super::underlay::claim_shadow_of(CONTEXT_MENU);
                        }
                        if look.layers && super::has_paint_layers(THEME_MENU) {
                            super::underlay::claim_layers_of(CONTEXT_MENU);
                        }
                        if look.sides.is_some()
                            || look.sides_styled.is_some()
                            || look.border_image.is_some()
                            || look.has_inset_shadow()
                            || super::has_border_layer(THEME_MENU)
                        {
                            super::underlay::claim_border_of(CONTEXT_MENU);
                        }
                    }
                }
            }
            if defer_fill && !deferred_painted {
                ui.painter().rect_filled(rect, corner, native_fill);
                super::underlay::claim_fill_of(CONTEXT_MENU);
            }
        }
        let shapes = ctx.graphics_mut(|g| {
            let list = g.entry(scratch);
            let shapes: Vec<egui::Shape> = list.all_entries().map(|c| c.shape.clone()).collect();
            for i in 0..shapes.len() {
                list.reset_shape(egui::layers::ShapeIdx(i));
            }
            shapes
        });
        ctx.graphics_mut(|g| {
            g.entry(layer)
                .mutate_shape(egui::layers::ShapeIdx(index), |c| {
                    c.shape =
                        replace_mark(std::mem::replace(&mut c.shape, egui::Shape::Noop), &shapes);
                    c.clip_rect = clip;
                });
        });
    }
}

/// The rect and corners of a frame with [`MENU_BOX_MARK`] or
/// [`SUBMENU_BOX_MARK`] on it (alone, or beside its shadow), and which.
fn marked_rect(shape: &egui::Shape) -> Option<(Rect, CornerRadius, (bool, f32))> {
    match shape {
        egui::Shape::Rect(r) => mark_kind(r).map(|kind| (r.rect, r.corner_radius, kind)),
        egui::Shape::Vec(v) => v.iter().find_map(marked_rect),
        _ => None,
    }
}

/// `shape` with its marked rect replaced by `boxed`.
fn replace_mark(shape: egui::Shape, boxed: &[egui::Shape]) -> egui::Shape {
    match shape {
        egui::Shape::Rect(r) if mark_kind(&r).is_some() => egui::Shape::Vec(boxed.to_vec()),
        egui::Shape::Vec(v) => {
            egui::Shape::Vec(v.into_iter().map(|s| replace_mark(s, boxed)).collect())
        }
        other => other,
    }
}

/// Byte offset of the closing `)` matching the opening `(` at `s[0]`,
/// respecting nested parentheses such as `translateX(calc(-100% + 70px))`.
pub(super) fn matching_paren(s: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (i, ch) in s.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

/// Splits a CSS function's argument list on commas or top-level whitespace
/// without splitting inside nested calls such as `calc(-100% + 70px)`.
pub(super) fn split_top_args(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut start: Option<usize> = None;
    for (i, ch) in s.char_indices() {
        match ch {
            '(' => {
                start.get_or_insert(i);
                depth += 1;
            }
            ')' => {
                depth = depth.saturating_sub(1);
            }
            ',' | ' ' | '\t' | '\n' | '\r' if depth == 0 => {
                if let Some(a) = start.take() {
                    let part = s[a..i].trim();
                    if !part.is_empty() {
                        out.push(part);
                    }
                }
            }
            _ => {
                start.get_or_insert(i);
            }
        }
    }
    if let Some(a) = start {
        let part = s[a..].trim();
        if !part.is_empty() {
            out.push(part);
        }
    }
    out
}

/// Resolves an anchor styled with `position: absolute|fixed`, inset offsets
/// (`left`/`right`/`top`/`bottom`), CSS `width`/`height`, and `transform:
/// translate(...)` (including nested `calc(...)`) inside `container`.
/// Returns the positioned CSS box and any explicit `text-align`.
pub fn positioned_box_in(
    key: &str,
    container: Rect,
    fallback_size: egui::Vec2,
) -> Option<(Rect, Option<egui::Align>)> {
    let vp = super::viewport();
    let out = super::with(|s| {
        if !super::on() {
            return None;
        }
        let h = s.overlay.hosts.get(key)?;
        if h.hidden() {
            return None;
        }
        let st = &h.style;
        let pos = st.position.as_deref()?.trim();
        if !matches!(pos, "absolute" | "fixed") {
            return None;
        }
        let parse_len = |opt: &Option<String>, reference: f32| -> Option<f32> {
            let raw = opt.as_deref()?;
            let resolved = css::resolve_vars(raw, &s.vars);
            let clean = resolved.trim().trim_end_matches("!important").trim();
            css::length(clean, 14.0, reference, vp).filter(|v| v.is_finite())
        };
        let left = parse_len(&st.left, container.width());
        let right = parse_len(&st.right, container.width());
        let top = parse_len(&st.top, container.height());
        let bottom = parse_len(&st.bottom, container.height());
        if left.is_none() && right.is_none() && top.is_none() && bottom.is_none() {
            return None;
        }
        let box_w = parse_len(&st.width, container.width()).unwrap_or(fallback_size.x);
        let box_h = parse_len(&st.height, container.height()).unwrap_or(fallback_size.y);
        let x = match (left, right) {
            (Some(l), _) => container.left() + l,
            (None, Some(r)) => container.right() - r - box_w,
            (None, None) => container.left(),
        };
        let y = match (top, bottom) {
            (Some(t), _) => container.top() + t,
            (None, Some(b)) => container.bottom() - b - box_h,
            (None, None) => container.center().y - box_h / 2.0,
        };
        let mut tx = 0.0_f32;
        let mut ty = 0.0_f32;
        if let Some(raw_xf) = st.transform.as_deref() {
            let resolved = css::resolve_vars(raw_xf, &s.vars).to_ascii_lowercase();
            let mut rest = resolved.as_str();
            while let Some(open) = rest.find('(') {
                let name = rest[..open]
                    .trim()
                    .rsplit([' ', ')'])
                    .next()
                    .unwrap_or("")
                    .trim();
                let Some(close) = matching_paren(&rest[open..]) else {
                    break;
                };
                let args = split_top_args(&rest[open + 1..open + close]);
                rest = &rest[open + close + 1..];
                let arg = |i: usize, reference: f32| {
                    args.get(i)
                        .and_then(|a| css::length(a.trim(), 14.0, reference, vp))
                        .filter(|v| v.is_finite())
                        .unwrap_or(0.0)
                };
                match name {
                    "translate" | "translate3d" => {
                        tx += arg(0, box_w);
                        ty += arg(1, box_h);
                    }
                    "translatex" => tx += arg(0, box_w),
                    "translatey" => ty += arg(0, box_h),
                    _ => {}
                }
            }
        }
        let align = st.text_align.as_deref().and_then(|a| match a.trim() {
            "left" | "start" => Some(egui::Align::Min),
            "right" | "end" => Some(egui::Align::Max),
            "center" => Some(egui::Align::Center),
            _ => None,
        });
        Some((
            Rect::from_min_size(egui::pos2(x + tx, y + ty), egui::vec2(box_w, box_h)),
            align,
        ))
    })?;
    super::underlay::claim_transform_of(key);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn parse_border_sides_reads_four_widths_colors_styles_and_resolved_em() {
        let vars = BTreeMap::new();
        let style = Style {
            font_size: Some("20px".into()),
            border: Some("1px dashed #112233".into()),
            border_width: Some("0.5em 0.25em 2px 0".into()),
            border_color: Some("#ff0000 #00ff00 #0000ff #ffffff".into()),
            ..Style::default()
        };
        let bs =
            parse_border_sides(&style, &vars, [1280.0, 800.0], 20.0).expect("parsed 4-side border");
        assert_eq!(bs.widths, [10.0, 5.0, 2.0, 0.0]);
        assert_eq!(bs.colors[0], Color32::from_rgb(255, 0, 0));
        assert_eq!(bs.colors[1], Color32::from_rgb(0, 255, 0));
        assert_eq!(bs.colors[2], Color32::from_rgb(0, 0, 255));
        assert_eq!(
            bs.styles,
            [
                BorderStyle::Dashed,
                BorderStyle::Dashed,
                BorderStyle::Dashed,
                BorderStyle::None,
            ]
        );
    }

    #[test]
    fn mitered_translucent_sides_never_double_blend_at_corners() {
        let ctx = egui::Context::default();
        let rect = Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(100.0, 60.0));
        let translucent = Color32::from_rgba_unmultiplied(255, 0, 0, 128);
        let bs = BorderSides::solid([10.0, 10.0, 0.0, 0.0], translucent);
        let mut out = ctx.run_ui(Default::default(), |ui| {
            paint_sides_styled(ui.painter(), rect, CornerRadius::ZERO, &bs);
        });
        out.textures_delta.clear();
        // Sample inside the top-right corner miter region: only ONE side covers
        // (97, 2) and (98, 6), so over black background red channel stays ~128,
        // never double-blended ~192.
        let top_corner =
            super::super::test_colour_at(&out.shapes, egui::pos2(95.0, 2.0), Color32::BLACK);
        let right_corner =
            super::super::test_colour_at(&out.shapes, egui::pos2(98.0, 7.0), Color32::BLACK);
        assert!(
            (i32::from(top_corner.r()) - 128).abs() <= 4,
            "top corner double-blended: {top_corner:?}"
        );
        assert!(
            (i32::from(right_corner.r()) - 128).abs() <= 4,
            "right corner double-blended: {right_corner:?}"
        );
    }

    #[test]
    fn dashed_dotted_double_and_rounded_borders_emit_geometry() {
        let ctx = egui::Context::default();
        let rect = Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(120.0, 60.0));
        let red = Color32::from_rgb(255, 0, 0);
        for style in [
            BorderStyle::Dashed,
            BorderStyle::Dotted,
            BorderStyle::Double,
        ] {
            let bs = BorderSides {
                widths: [4.0; 4],
                colors: [red; 4],
                styles: [style; 4],
            };
            let mut out = ctx.run_ui(Default::default(), |ui| {
                paint_sides_styled(ui.painter(), rect, CornerRadius::same(12), &bs);
            });
            out.textures_delta.clear();
            assert!(!out.shapes.is_empty(), "expected shapes for {style:?}");
        }
    }

    #[test]
    fn lazy_percent_border_radius_and_translate_resolve_against_painted_rect() {
        let vars = BTreeMap::new();
        let host = HostOverride {
            style: Style {
                border_radius: Some("20% calc(25% - 2px)".into()),
                transform: Some("translate(10%, calc(-50% + 4px))".into()),
                ..Style::default()
            },
            ..HostOverride::default()
        };
        let look = look_of(&host, &vars, [1280.0, 800.0]).expect("look");
        assert!(look.corners_spec.is_some());
        assert!(look.translate_spec.is_some());
        let r = Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(200.0, 100.0));
        // min(200, 100) = 100 -> 20% = 20, calc(25% - 2px) = 23.
        let cr = look.corners_for(r, CornerRadius::ZERO);
        assert_eq!(
            cr,
            CornerRadius {
                nw: 20,
                ne: 23,
                se: 20,
                sw: 23
            }
        );
        // width = 200 -> 10% = 20; height = 100 -> -50% + 4 = -46.
        let tr = look.translate_for(r);
        assert!(
            (tr.x - 20.0).abs() < 1e-3 && (tr.y - (-46.0)).abs() < 1e-3,
            "{tr:?}"
        );
    }

    #[test]
    fn border_image_renders_in_paint_look_for_any_element() {
        let mut overlay = crate::luna::dom::DomOverlay::default();
        overlay.hosts.insert(
            "sidebar-nav".into(),
            HostOverride {
                style: Style {
                    border: Some("2px solid transparent".into()),
                    border_width: Some("2px 0 0 0".into()),
                    border_image: Some("linear-gradient(to right, #ff0000, #0000ff) 1".into()),
                    ..Style::default()
                },
                ..HostOverride::default()
            },
        );
        super::super::test_overlay(Some(overlay));
        let look = anchor_look("sidebar-nav").expect("border-image look");
        assert!(look.border_image.is_some());
        assert!(look.paints_box());
        let ctx = egui::Context::default();
        let rect = Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(100.0, 40.0));
        let mut out = ctx.run_ui(Default::default(), |ui| {
            paint_look(ui, "sidebar-nav", &look, rect, CornerRadius::ZERO);
        });
        super::super::test_overlay(None);
        out.textures_delta.clear();
        let left = super::super::test_colour_at(&out.shapes, egui::pos2(2.0, 1.0), Color32::BLACK);
        let right =
            super::super::test_colour_at(&out.shapes, egui::pos2(98.0, 1.0), Color32::BLACK);
        assert!(
            left.r() > 200 && right.b() > 200,
            "left={left:?} right={right:?}"
        );
    }
}
