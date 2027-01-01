//! Versioned `.tidalfast-theme.json` schema, hex color serde, and bounds clamping.

use std::collections::hash_map::DefaultHasher;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::ops::Deref;
use std::path::{Component, Path, PathBuf, Prefix};
use std::sync::{Arc, OnceLock};

use egui::Color32;
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};

use super::boxes::BoxesSpec;
use super::fonts::{WebFont, sanitize_font_list, sanitize_web_fonts};
use super::words::RegionWords;

pub const SCHEMA_VERSION: u32 = 1;
pub const IMPORTER_REV: u32 = 4;
pub const MAX_BLUR_PX: f32 = 28.0;
pub const MAX_BG_LAYERS: usize = 16;
pub const MAX_GRADIENT_STOPS: usize = 32;
/// Stops looked at when a longer list is thinned to the limit.
const MAX_SOURCE_STOPS: usize = 1024;
/// How far, summed over the four channels, a stop may be from the ramp its
/// neighbours give to be left out of a list over the limit.
const REDUNDANT_STOP: u32 = 32;
pub const MAX_DOTS_SPACING: f32 = 2048.0;
pub const MAX_BORDER_WIDTH: f32 = 2.0;
/// Largest corner radius a theme may give cards, buttons and panels.
pub const MAX_CORNER_RADIUS: f32 = 24.0;
pub const MAX_BAR_MARGIN_X: f32 = 24.0;
pub const MAX_BAR_MARGIN_BOTTOM: f32 = 18.0;
pub const MAX_SIDEBAR_MARGIN: f32 = 16.0;
pub const MAX_FLOAT_RADIUS: u8 = 24;
pub const MAX_WALLPAPER_BYTES: usize = 8 * 1024 * 1024;
const MAX_DATA_URI_CHARS: usize = 11 * 1024 * 1024;

#[inline]
pub(crate) fn finite_clamp(v: f32, default: f32, min: f32, max: f32) -> f32 {
    if v.is_finite() {
        v.clamp(min, max)
    } else {
        default
    }
}

#[inline]
pub(crate) fn finite_angle(deg: f32) -> f32 {
    if deg.is_finite() {
        deg.rem_euclid(360.0)
    } else {
        180.0
    }
}

fn default_schema() -> u32 {
    SCHEMA_VERSION
}

fn default_one() -> f32 {
    1.0
}

pub fn parse_hex_color(input: &str) -> Option<Color32> {
    let s = input.trim().strip_prefix('#')?;
    if !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let v = u32::from_str_radix(s, 16).ok()?;
    let (r, g, b, a) = match s.len() {
        3 => {
            let n = |k: u32| ((k & 0xF) as u8) * 17;
            (n(v >> 8), n(v >> 4), n(v), 255)
        }
        4 => {
            let n = |k: u32| ((k & 0xF) as u8) * 17;
            (n(v >> 12), n(v >> 8), n(v >> 4), n(v))
        }
        6 => ((v >> 16) as u8, (v >> 8) as u8, v as u8, 255),
        8 => ((v >> 24) as u8, (v >> 16) as u8, (v >> 8) as u8, v as u8),
        _ => return None,
    };
    Some(Color32::from_rgba_unmultiplied(r, g, b, a))
}

pub fn format_hex_color(c: Color32) -> String {
    let [r, g, b, a] = c.to_srgba_unmultiplied();
    if a == 255 {
        format!("#{r:02X}{g:02X}{b:02X}")
    } else {
        format!("#{r:02X}{g:02X}{b:02X}{a:02X}")
    }
}

pub(super) mod color_hex {
    use super::*;
    pub fn serialize<S: Serializer>(c: &Color32, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&format_hex_color(*c))
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Color32, D::Error> {
        let raw = String::deserialize(d)?;
        parse_hex_color(&raw).ok_or_else(|| de::Error::custom(format!("invalid hex: {raw:?}")))
    }
}

pub(super) mod opt_hex {
    use super::*;
    pub fn serialize<S: Serializer>(c: &Option<Color32>, s: S) -> Result<S::Ok, S::Error> {
        c.map(format_hex_color).serialize(s)
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Color32>, D::Error> {
        match Option::<String>::deserialize(d)? {
            Some(t) if !t.trim().is_empty() => parse_hex_color(&t)
                .map(Some)
                .ok_or_else(|| de::Error::custom(format!("invalid hex: {t:?}"))),
            _ => Ok(None),
        }
    }
}

mod stops_hex {
    use super::*;
    use serde::de::{SeqAccess, Visitor};
    #[derive(Serialize, Deserialize)]
    struct HexStop(f32, String);
    pub fn serialize<S: Serializer>(stops: &[(f32, Color32)], s: S) -> Result<S::Ok, S::Error> {
        let out: Vec<_> = stops
            .iter()
            .take(MAX_GRADIENT_STOPS)
            .map(|(p, c)| HexStop(*p, format_hex_color(*c)))
            .collect();
        out.serialize(s)
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<(f32, Color32)>, D::Error> {
        struct StopsVisitor;
        impl<'de> Visitor<'de> for StopsVisitor {
            type Value = Vec<(f32, Color32)>;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a sequence of [position, hex] gradient stops")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut out =
                    Vec::with_capacity(seq.size_hint().unwrap_or(0).min(MAX_GRADIENT_STOPS));
                while let Some(HexStop(p, h)) = seq.next_element()? {
                    if out.len() < MAX_GRADIENT_STOPS {
                        let c = parse_hex_color(&h)
                            .ok_or_else(|| de::Error::custom(format!("bad stop: {h:?}")))?;
                        out.push((finite_clamp(p, 0.0, -2.0, 4.0), c));
                    }
                }
                Ok(out)
            }
        }
        d.deserialize_seq(StopsVisitor)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    #[default]
    Dark,
    Light,
    Adaptive,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CompatBadge {
    #[default]
    Native,
    ExactCssImport,
    VisualImportSimplified {
        #[serde(default)]
        notes: Vec<String>,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImportReport {
    pub badge: CompatBadge,
    pub warnings: Vec<String>,
}

/// Immutable, reference-counted data URI payload with a lazily cached full
/// content hash so per-frame wallpaper lookups stay O(1) without raw-pointer
/// caching or re-hashing multi-megabyte payloads on every frame.
#[derive(Clone)]
pub struct DataUriPayload {
    inner: Arc<DataUriInner>,
}

struct DataUriInner {
    text: Box<str>,
    hash: OnceLock<u64>,
}

impl DataUriPayload {
    pub fn new(text: impl Into<Box<str>>) -> Self {
        Self {
            inner: Arc::new(DataUriInner {
                text: text.into(),
                hash: OnceLock::new(),
            }),
        }
    }

    #[inline]
    pub fn as_str(&self) -> &str {
        &self.inner.text
    }

    /// Full content hash computed at most once per immutable payload allocation.
    pub fn content_hash(&self) -> u64 {
        *self.inner.hash.get_or_init(|| {
            let mut h = DefaultHasher::new();
            (self.inner.text.len(), self.inner.text.as_bytes()).hash(&mut h);
            h.finish()
        })
    }
}

impl Deref for DataUriPayload {
    type Target = str;

    #[inline]
    fn deref(&self) -> &str {
        self.as_str()
    }
}

impl AsRef<str> for DataUriPayload {
    #[inline]
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl From<String> for DataUriPayload {
    fn from(s: String) -> Self {
        Self::new(s.into_boxed_str())
    }
}

impl From<&str> for DataUriPayload {
    fn from(s: &str) -> Self {
        Self::new(s)
    }
}

impl fmt::Debug for DataUriPayload {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.as_str(), f)
    }
}

impl PartialEq for DataUriPayload {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner) || self.as_str() == other.as_str()
    }
}

impl Eq for DataUriPayload {}

impl Serialize for DataUriPayload {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for DataUriPayload {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer).map(Self::from)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum WallpaperSource {
    Url(String),
    File(PathBuf),
    DataUri(DataUriPayload),
}

impl WallpaperSource {
    pub fn is_safe(&self) -> bool {
        match self {
            Self::Url(url) => {
                let t = url.trim();
                t.len() <= 2048
                    && !t.chars().any(|c| c.is_whitespace() || c.is_control())
                    && crate::luna::themes::is_safe_remote_https_url(t)
            }
            Self::File(path) => is_safe_local_file_path(path),
            Self::DataUri(uri) => {
                uri.len() <= MAX_DATA_URI_CHARS
                    && uri
                        .get(..32)
                        .unwrap_or(uri.as_str())
                        .to_ascii_lowercase()
                        .strip_prefix("data:image/")
                        .is_some_and(|rest| {
                            ["png", "jpeg", "jpg", "webp", "gif"].iter().any(|e| {
                                rest.starts_with(e) && rest[e.len()..].starts_with(";base64,")
                            })
                        })
            }
        }
    }
}

pub(crate) fn is_safe_local_file_path(path: &Path) -> bool {
    if path.as_os_str().is_empty() {
        return false;
    }
    let raw = path.to_string_lossy();
    if raw.chars().any(char::is_control) {
        return false;
    }
    if raw.starts_with("\\\\")
        || raw.starts_with("//")
        || raw.starts_with("\\?")
        || raw.starts_with("\\.")
        || raw.starts_with("/dev/")
        || raw.starts_with("/proc/")
        || raw.starts_with("/sys/")
    {
        return false;
    }
    if let Some(Component::Prefix(prefix)) = path.components().next()
        && matches!(
            prefix.kind(),
            Prefix::UNC(..) | Prefix::VerbatimUNC(..) | Prefix::DeviceNS(..) | Prefix::Verbatim(..)
        )
    {
        return false;
    }
    true
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BackgroundLayer {
    Linear {
        angle_deg: f32,
        #[serde(with = "stops_hex")]
        stops: Vec<(f32, Color32)>,
        #[serde(default)]
        oklab: bool,
    },
    Radial {
        center: [f32; 2],
        radius: [f32; 2],
        #[serde(with = "stops_hex")]
        stops: Vec<(f32, Color32)>,
        #[serde(default)]
        is_circle: bool,
    },
    Dots {
        spacing: f32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        spacing_y: Option<f32>,
        radius: f32,
        #[serde(with = "color_hex")]
        color: Color32,
        #[serde(default)]
        offset: [f32; 2],
    },
    Wallpaper {
        source: WallpaperSource,
        #[serde(default = "default_one")]
        opacity: f32,
        #[serde(default)]
        blur_px: f32,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum BackgroundSpec {
    Solid(#[serde(with = "color_hex")] Color32),
    LinearGradient {
        angle_deg: f32,
        #[serde(with = "stops_hex")]
        stops: Vec<(f32, Color32)>,
        #[serde(default)]
        oklab: bool,
    },
    RadialGradient {
        center: [f32; 2],
        radius: f32,
        #[serde(with = "stops_hex")]
        stops: Vec<(f32, Color32)>,
    },
    Wallpaper {
        source: WallpaperSource,
        #[serde(default)]
        dim: f32,
        #[serde(default, with = "opt_hex")]
        tint: Option<Color32>,
        #[serde(default)]
        blur_px: f32,
    },
    Layered {
        #[serde(with = "color_hex")]
        base: Color32,
        #[serde(default)]
        layers: Vec<BackgroundLayer>,
    },
}

impl Default for BackgroundSpec {
    fn default() -> Self {
        Self::Solid(Color32::TRANSPARENT)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PaletteSpec {
    #[serde(skip_serializing_if = "Option::is_none", with = "opt_hex")]
    pub window: Option<Color32>,
    #[serde(skip_serializing_if = "Option::is_none", with = "opt_hex")]
    pub sidebar: Option<Color32>,
    #[serde(skip_serializing_if = "Option::is_none", with = "opt_hex")]
    pub main: Option<Color32>,
    #[serde(skip_serializing_if = "Option::is_none", with = "opt_hex")]
    pub panel: Option<Color32>,
    #[serde(skip_serializing_if = "Option::is_none", with = "opt_hex")]
    pub surface: Option<Color32>,
    #[serde(skip_serializing_if = "Option::is_none", with = "opt_hex")]
    pub surface_hover: Option<Color32>,
    #[serde(skip_serializing_if = "Option::is_none", with = "opt_hex")]
    pub surface_active: Option<Color32>,
    #[serde(skip_serializing_if = "Option::is_none", with = "opt_hex")]
    pub card: Option<Color32>,
    #[serde(skip_serializing_if = "Option::is_none", with = "opt_hex")]
    pub player_bar: Option<Color32>,
    #[serde(skip_serializing_if = "Option::is_none", with = "opt_hex")]
    pub overlay: Option<Color32>,
    #[serde(skip_serializing_if = "Option::is_none", with = "opt_hex")]
    pub text: Option<Color32>,
    #[serde(skip_serializing_if = "Option::is_none", with = "opt_hex")]
    pub secondary: Option<Color32>,
    #[serde(skip_serializing_if = "Option::is_none", with = "opt_hex")]
    pub dim: Option<Color32>,
    #[serde(skip_serializing_if = "Option::is_none", with = "opt_hex")]
    pub hairline: Option<Color32>,
    #[serde(skip_serializing_if = "Option::is_none", with = "opt_hex")]
    pub accent: Option<Color32>,
    #[serde(skip_serializing_if = "Option::is_none", with = "opt_hex")]
    pub playing_lossless: Option<Color32>,
    #[serde(skip_serializing_if = "Option::is_none", with = "opt_hex")]
    pub playing_max: Option<Color32>,
    #[serde(skip_serializing_if = "Option::is_none", with = "opt_hex")]
    pub danger: Option<Color32>,
}

impl PaletteSpec {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RegionGlassSpec {
    #[serde(skip_serializing_if = "Option::is_none", with = "opt_hex")]
    pub fill: Option<Color32>,
    pub opacity: f32,
    pub blur_px: f32,
    pub saturate: f32,
    pub brightness: f32,
}

impl Default for RegionGlassSpec {
    fn default() -> Self {
        Self {
            fill: None,
            opacity: 1.0,
            blur_px: 0.0,
            saturate: 1.0,
            brightness: 1.0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RegionsSpec {
    pub sidebar: RegionGlassSpec,
    pub player_bar: RegionGlassSpec,
    pub topbar: RegionGlassSpec,
    pub titlebar: RegionGlassSpec,
    pub queue: RegionGlassSpec,
    pub cards: RegionGlassSpec,
    pub menu: RegionGlassSpec,
    /// Dialogs, where they are not filled as menus are.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dialog: Option<RegionGlassSpec>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PlayerBarStyle {
    #[default]
    Docked,
    Floating {
        margin_x: f32,
        margin_bottom: f32,
        radius: u8,
        #[serde(default = "default_true")]
        shadow: bool,
    },
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SidebarStyle {
    #[default]
    Docked,
    Floating {
        margin: f32,
        radius: u8,
        #[serde(default = "default_true")]
        shadow: bool,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CornerStyle {
    Sharp,
    Subtle,
    #[default]
    Default,
    Rounded,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BorderStyle {
    #[default]
    None,
    Subtle,
    Crisp,
    Accent {
        width: f32,
        #[serde(default, skip_serializing_if = "Option::is_none", with = "opt_hex")]
        color: Option<Color32>,
    },
}

impl BorderStyle {
    /// Whether both draw the same lines, in whatever colour.
    pub fn same_lines(self, other: Self) -> bool {
        match (self, other) {
            (Self::Accent { width: a, .. }, Self::Accent { width: b, .. }) => a == b,
            _ => self == other,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScrollbarSpec {
    #[serde(skip_serializing_if = "Option::is_none", with = "opt_hex")]
    pub thumb: Option<Color32>,
    #[serde(skip_serializing_if = "Option::is_none", with = "opt_hex")]
    pub thumb_hover: Option<Color32>,
    #[serde(skip_serializing_if = "Option::is_none", with = "opt_hex")]
    pub track: Option<Color32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub radius: Option<u8>,
    pub always_visible: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FontStyle {
    #[default]
    Default,
    Monospace,
    System,
    Custom,
}

/// Sanitizes an OS font family name (local lookup only, zero remote fetches).
pub(crate) fn sanitize_font_family(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_matches(|c| matches!(c, '"' | '\'')).trim();
    if trimmed.is_empty()
        || trimmed.contains("..")
        || trimmed
            .chars()
            .any(|c| c.is_control() || matches!(c, '/' | '\\' | ':' | '\0'))
    {
        return None;
    }
    let clean: String = trimmed.chars().take(80).collect();
    let clean = clean.trim().to_string();
    (!clean.is_empty()).then_some(clean)
}

/// What a theme makes of the cover TIDAL lays behind the header of an
/// album, a playlist, a mix or a radio. What it leaves unset stays TIDAL's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HeaderArtSpec {
    /// No cover there: the page shows.
    pub hidden: bool,
    /// The cover alone, without the veil TIDAL lays over it.
    pub plain: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub brightness: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blur_px: Option<f32>,
    /// As tall as the page, not only behind the header.
    pub full_height: bool,
}

impl HeaderArtSpec {
    pub fn is_tidals(&self) -> bool {
        *self == Self::default()
    }
}

/// The titles a theme writes in another colour than the rest of its words.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TitlesSpec {
    /// A page's own (TIDAL's `h1`).
    #[serde(with = "opt_hex", skip_serializing_if = "Option::is_none")]
    pub page: Option<Color32>,
    /// An album's or a playlist's.
    #[serde(with = "opt_hex", skip_serializing_if = "Option::is_none")]
    pub header: Option<Color32>,
    #[serde(with = "opt_hex", skip_serializing_if = "Option::is_none")]
    pub artist: Option<Color32>,
    /// The headings over a page's shelves.
    #[serde(with = "opt_hex", skip_serializing_if = "Option::is_none")]
    pub section: Option<Color32>,
}

impl TitlesSpec {
    pub fn is_unset(&self) -> bool {
        *self == Self::default()
    }
}

/// Exact corner radii in points, more precise than the [`CornerStyle`] they
/// were read with. They count only while the theme still has that style, so
/// picking another one in the theme editor takes over.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RadiiSpec {
    pub style: CornerStyle,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub card: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub button: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub panel: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub popup: Option<f32>,
}

/// One region's outline; a width of 0 is a region without one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EdgeSpec {
    pub width: f32,
    #[serde(with = "color_hex")]
    pub color: Color32,
    /// Which sides have it, as bits: 1 top, 2 right, 4 bottom, 8 left.
    pub sides: u8,
}

impl EdgeSpec {
    pub fn is_drawn(&self) -> bool {
        self.width > 0.0 && self.color.a() > 0
    }
}

/// Outlines region by region, which count only while the theme keeps the
/// [`BorderStyle`] they were read with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EdgesSpec {
    pub style: BorderStyle,
    /// The palette's border colour they were read beside. Another one, picked
    /// in the theme editor, recolours them all.
    #[serde(skip_serializing_if = "Option::is_none", with = "opt_hex")]
    pub hairline: Option<Color32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sidebar: Option<EdgeSpec>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub player_bar: Option<EdgeSpec>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub topbar: Option<EdgeSpec>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub queue: Option<EdgeSpec>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cards: Option<EdgeSpec>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub menu: Option<EdgeSpec>,
}

impl EdgesSpec {
    /// The outlines the regions have here.
    pub(crate) fn each(&mut self) -> impl Iterator<Item = &mut EdgeSpec> {
        [
            &mut self.sidebar,
            &mut self.player_bar,
            &mut self.topbar,
            &mut self.queue,
            &mut self.cards,
            &mut self.menu,
        ]
        .into_iter()
        .flatten()
    }
}

/// The page's Play button: its fill and the colour of its words.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ButtonSpec {
    #[serde(with = "color_hex")]
    pub fill: Color32,
    #[serde(with = "color_hex")]
    pub ink: Color32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThemeVariant {
    pub palette: PaletteSpec,
    pub background: BackgroundSpec,
    pub regions: RegionsSpec,
    pub player_bar: PlayerBarStyle,
    pub sidebar: SidebarStyle,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sidebar_flush_left: bool,
    pub corners: CornerStyle,
    pub border: BorderStyle,
    pub scrollbar: ScrollbarSpec,
    pub font: FontStyle,
    /// A `font-family` list, for [`FontStyle::Custom`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_family: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub web_fonts: Vec<WebFont>,
    #[serde(default, skip_serializing_if = "HeaderArtSpec::is_tidals")]
    pub header_art: HeaderArtSpec,
    pub override_now_playing_bg: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub now_playing_bg: Option<BackgroundSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radii: Option<RadiiSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edges: Option<EdgesSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub button: Option<ButtonSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "opt_hex")]
    pub progress: Option<Color32>,
    /// A faint tint over the player bar as far as the song has played.
    #[serde(default, skip_serializing_if = "Option::is_none", with = "opt_hex")]
    pub progress_tint: Option<Color32>,
    #[serde(default, skip_serializing_if = "TitlesSpec::is_unset")]
    pub titles: TitlesSpec,
    #[serde(default, skip_serializing_if = "BoxesSpec::is_unset")]
    pub boxes: BoxesSpec,
    /// The words of single regions, where they are not the page's.
    #[serde(default, skip_serializing_if = "RegionWords::is_unset")]
    pub words: RegionWords,
    /// The text colour `button`, `progress`, `titles` and `words` were read
    /// beside. With another one they follow the text, and all but `words` do
    /// on a page it cannot be read on.
    #[serde(default, skip_serializing_if = "Option::is_none", with = "opt_hex")]
    pub read_text: Option<Color32>,
}

impl ThemeVariant {
    /// Whether the theme has lines round single parts and no style for all.
    pub fn has_only_own_lines(&self) -> bool {
        let none = BorderStyle::None;
        let edges = self.edges.filter(|e| e.style == none);
        self.border == none
            && (edges.is_some_and(|mut e| e.each().any(|e| e.is_drawn()))
                || (self.boxes.border == none && self.boxes.has_lines()))
    }

    /// Another style of lines. Those of single parts count beside the style
    /// they were read with, so what was read beside none goes with it here.
    pub fn set_border(&mut self, border: BorderStyle) {
        self.border = border;
        if border != BorderStyle::None {
            return;
        }
        self.edges = self.edges.filter(|e| e.style != border);
        if self.boxes.border == border {
            self.boxes.clear_lines();
        }
    }

    pub fn sanitize(&mut self) {
        self.boxes.sanitize();
        // Their borders count beside the same style as the theme's, so it is
        // kept in the same range.
        clamp_border(&mut self.boxes.border);
        sanitize_bg(&mut self.background);
        if let Some(bg) = &mut self.now_playing_bg {
            sanitize_bg(bg);
        }
        if let Some(b) = &mut self.header_art.brightness {
            *b = finite_clamp(*b, 1.0, 0.0, 1.0);
        }
        if let Some(b) = &mut self.header_art.blur_px {
            *b = finite_clamp(*b, 0.0, 0.0, MAX_BLUR_PX);
        }
        for reg in [
            &mut self.regions.sidebar,
            &mut self.regions.player_bar,
            &mut self.regions.topbar,
            &mut self.regions.titlebar,
            &mut self.regions.queue,
            &mut self.regions.cards,
            &mut self.regions.menu,
        ]
        .into_iter()
        .chain(&mut self.regions.dialog)
        {
            reg.opacity = finite_clamp(reg.opacity, 1.0, 0.0, 1.0);
            reg.blur_px = finite_clamp(reg.blur_px, 0.0, 0.0, MAX_BLUR_PX);
            reg.saturate = finite_clamp(reg.saturate, 1.0, 0.2, 2.5);
            reg.brightness = finite_clamp(reg.brightness, 1.0, 0.3, 1.8);
        }
        if let PlayerBarStyle::Floating {
            margin_x,
            margin_bottom,
            radius,
            ..
        } = &mut self.player_bar
        {
            *margin_x = finite_clamp(*margin_x, 12.0, 4.0, MAX_BAR_MARGIN_X);
            *margin_bottom = finite_clamp(*margin_bottom, 10.0, 4.0, MAX_BAR_MARGIN_BOTTOM);
            *radius = (*radius).min(MAX_FLOAT_RADIUS);
        }
        if let SidebarStyle::Floating { margin, radius, .. } = &mut self.sidebar {
            *margin = finite_clamp(*margin, 10.0, 4.0, MAX_SIDEBAR_MARGIN);
            *radius = (*radius).min(MAX_FLOAT_RADIUS);
        }
        clamp_border(&mut self.border);
        if let Some(w) = &mut self.scrollbar.width {
            *w = finite_clamp(*w, 8.0, 0.0, 16.0);
        }
        if let Some(r) = &mut self.radii {
            for v in [&mut r.card, &mut r.button, &mut r.panel, &mut r.popup]
                .into_iter()
                .flatten()
            {
                *v = finite_clamp(*v, 8.0, 0.0, MAX_CORNER_RADIUS);
            }
        }
        if let Some(e) = &mut self.edges {
            // They count only while this is the border's style, clamped too.
            clamp_border(&mut e.style);
            for edge in e.each() {
                edge.width = finite_clamp(edge.width, 1.0, 0.0, MAX_BORDER_WIDTH);
            }
        }
        self.font_family = self.font_family.as_deref().and_then(sanitize_font_list);
        sanitize_web_fonts(&mut self.web_fonts);
        if self.font == FontStyle::Custom && self.font_family.is_none() {
            self.font = FontStyle::Default;
        }
    }

    fn strip_file_wallpapers(&mut self) {
        strip_bg_file_wallpapers(&mut self.background);
        if let Some(bg) = &mut self.now_playing_bg {
            strip_bg_file_wallpapers(bg);
        }
    }
}

fn strip_bg_file_wallpapers(bg: &mut BackgroundSpec) {
    match bg {
        BackgroundSpec::Wallpaper {
            source: WallpaperSource::File(_),
            ..
        } => {
            *bg = BackgroundSpec::Solid(Color32::TRANSPARENT);
        }
        BackgroundSpec::Layered { layers, .. } => {
            layers.retain(|l| {
                !matches!(
                    l,
                    BackgroundLayer::Wallpaper {
                        source: WallpaperSource::File(_),
                        ..
                    }
                )
            });
        }
        _ => {}
    }
}

fn clamp_border(border: &mut BorderStyle) {
    if let BorderStyle::Accent { width, .. } = border {
        *width = finite_clamp(*width, 1.0, 0.5, MAX_BORDER_WIDTH);
    }
}

fn clamp_stops(stops: &mut Vec<(f32, Color32)>) {
    stops.truncate(MAX_SOURCE_STOPS);
    for (p, _) in stops.iter_mut() {
        *p = finite_clamp(*p, 0.0, -2.0, 4.0);
    }
    stops.sort_by(|a, b| a.0.total_cmp(&b.0));
    thin_stops(stops);
    stops.truncate(MAX_GRADIENT_STOPS);
}

/// Takes stops the ramp between their neighbours already gives out of a list
/// over the limit, the closest first. An Oklab gradient arrives with seven
/// such stops between each pair it was written with, and cutting the list
/// short would lose its far end.
pub(super) fn thin_stops(stops: &mut Vec<(f32, Color32)>) {
    while stops.len() > MAX_GRADIENT_STOPS {
        let off = |w: &[(f32, Color32)]| {
            let ((a, ca), (at, color), (b, cb)) = (w[0], w[1], w[2]);
            let k = if b > a { (at - a) / (b - a) } else { 1.0 };
            let ramp = ca.lerp_to_gamma(cb, k);
            (0..4)
                .map(|i| u32::from(color[i].abs_diff(ramp[i])))
                .sum::<u32>()
        };
        match stops.windows(3).map(off).enumerate().min_by_key(|e| e.1) {
            Some((i, error)) if error <= REDUNDANT_STOP => stops.remove(i + 1),
            _ => return,
        };
    }
}

fn sanitize_bg(bg: &mut BackgroundSpec) {
    match bg {
        BackgroundSpec::Solid(_) => {}
        BackgroundSpec::LinearGradient {
            angle_deg, stops, ..
        } => {
            *angle_deg = finite_angle(*angle_deg);
            clamp_stops(stops);
        }
        BackgroundSpec::RadialGradient {
            center,
            radius,
            stops,
        } => {
            center[0] = finite_clamp(center[0], 0.5, -2.0, 3.0);
            center[1] = finite_clamp(center[1], 0.5, -2.0, 3.0);
            *radius = finite_clamp(*radius, 0.8, 0.05, 4.0);
            clamp_stops(stops);
        }
        BackgroundSpec::Wallpaper {
            source,
            dim,
            blur_px,
            ..
        } => {
            *dim = finite_clamp(*dim, 0.0, 0.0, 0.95);
            *blur_px = finite_clamp(*blur_px, 0.0, 0.0, MAX_BLUR_PX);
            if let WallpaperSource::Url(u) = source {
                let trimmed = u.trim();
                if trimmed.len() != u.len() {
                    *u = trimmed.to_string();
                }
            }
            if !source.is_safe() {
                *bg = BackgroundSpec::Solid(Color32::TRANSPARENT);
            }
        }
        BackgroundSpec::Layered { layers, .. } => {
            layers.truncate(MAX_BG_LAYERS);
            layers.retain_mut(|layer| match layer {
                BackgroundLayer::Linear {
                    angle_deg, stops, ..
                } => {
                    *angle_deg = finite_angle(*angle_deg);
                    clamp_stops(stops);
                    true
                }
                BackgroundLayer::Radial {
                    center,
                    radius,
                    stops,
                    ..
                } => {
                    center[0] = finite_clamp(center[0], 0.5, -2.0, 3.0);
                    center[1] = finite_clamp(center[1], 0.5, -2.0, 3.0);
                    radius[0] = finite_clamp(radius[0], 0.5, 0.02, 4.0);
                    radius[1] = finite_clamp(radius[1], 0.5, 0.02, 4.0);
                    clamp_stops(stops);
                    true
                }
                BackgroundLayer::Dots {
                    spacing,
                    spacing_y,
                    radius,
                    offset,
                    ..
                } => {
                    *spacing = finite_clamp(*spacing, 32.0, 2.0, MAX_DOTS_SPACING);
                    if let Some(sy) = spacing_y {
                        *sy = finite_clamp(*sy, *spacing, 2.0, MAX_DOTS_SPACING);
                    }
                    *radius = finite_clamp(*radius, 1.0, 0.5, 16.0);
                    offset[0] = finite_clamp(offset[0], 0.0, -4096.0, 4096.0);
                    offset[1] = finite_clamp(offset[1], 0.0, -4096.0, 4096.0);
                    true
                }
                BackgroundLayer::Wallpaper {
                    source,
                    opacity,
                    blur_px,
                } => {
                    *opacity = finite_clamp(*opacity, 1.0, 0.0, 1.0);
                    *blur_px = finite_clamp(*blur_px, 0.0, 0.0, MAX_BLUR_PX);
                    if let WallpaperSource::Url(u) = source {
                        let trimmed = u.trim();
                        if trimmed.len() != u.len() {
                            *u = trimmed.to_string();
                        }
                    }
                    source.is_safe()
                }
            });
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NativeTheme {
    #[serde(default = "default_schema")]
    pub schema: u32,
    #[serde(default)]
    pub importer_rev: u32,
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_url: Option<String>,
    #[serde(default)]
    pub mode: ThemeMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dark: Option<ThemeVariant>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub light: Option<ThemeVariant>,
    #[serde(default)]
    pub compat: CompatBadge,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub builtin: bool,
    /// Theme Studio saved edits into an imported theme: it is not compiled
    /// from its CSS again when the importer changes.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hand_edited: bool,
}

impl Default for NativeTheme {
    fn default() -> Self {
        Self {
            schema: SCHEMA_VERSION,
            importer_rev: 0,
            id: String::new(),
            name: "Untitled Theme".into(),
            author: None,
            source_url: None,
            mode: ThemeMode::Dark,
            dark: Some(ThemeVariant::default()),
            light: None,
            compat: CompatBadge::Native,
            builtin: false,
            hand_edited: false,
        }
    }
}

impl NativeTheme {
    /// Whether this imported CSS theme was compiled with an older importer
    /// revision and should be recompiled from cached CSS when available.
    pub fn needs_recompile(&self) -> bool {
        self.id.starts_with("luna:") && self.importer_rev < IMPORTER_REV && !self.hand_edited
    }
    /// Picks the active variant and resolved dark flag for `system_dark`.
    /// Returns `None` when an Adaptive theme intentionally leaves the current
    /// color scheme on stock TIDAL (e.g. a light-only adaptive theme in Dark).
    pub fn variant_for(&self, system_dark: bool) -> Option<(&ThemeVariant, bool)> {
        let dark = || self.dark.as_ref().map(|v| (v, true));
        let light = || self.light.as_ref().map(|v| (v, false));
        match self.mode {
            ThemeMode::Dark => dark().or_else(light),
            ThemeMode::Light => light().or_else(dark),
            ThemeMode::Adaptive if system_dark => dark(),
            ThemeMode::Adaptive => light(),
        }
    }

    pub fn active_variant_mut(&mut self, system_dark: bool) -> &mut ThemeVariant {
        let want_dark = matches!(self.mode, ThemeMode::Dark)
            || (matches!(self.mode, ThemeMode::Adaptive) && system_dark);
        let slot = if want_dark {
            &mut self.dark
        } else {
            &mut self.light
        };
        slot.get_or_insert_with(ThemeVariant::default)
    }

    pub fn sanitized(mut self) -> Self {
        if self.schema == 0 {
            self.schema = SCHEMA_VERSION;
        }
        if self.name.trim().is_empty() {
            self.name = "Untitled Theme".into();
        }
        for v in [&mut self.dark, &mut self.light].into_iter().flatten() {
            v.sanitize();
        }
        self
    }

    pub fn to_json_pretty(&self) -> Result<String, String> {
        serde_json::to_string_pretty(self).map_err(|e| format!("Failed to encode theme: {e}"))
    }

    /// Parses an untrusted external `.tidalfast-theme.json` string, stripping
    /// any local filesystem wallpaper references before sanitizing.
    pub fn from_json_str(raw: &str) -> Result<Self, String> {
        let mut theme = Self::from_local_json_str(raw)?;
        for v in [&mut theme.dark, &mut theme.light].into_iter().flatten() {
            v.strip_file_wallpapers();
        }
        Ok(theme)
    }

    /// Parses a locally stored theme file from the app's own themes directory,
    /// preserving validated non-UNC local wallpaper paths picked by the user.
    pub(crate) fn from_local_json_str(raw: &str) -> Result<Self, String> {
        let raw = raw.strip_prefix('\u{feff}').unwrap_or(raw);
        let mut theme: Self =
            serde_json::from_str(raw).map_err(|e| format!("Invalid theme JSON: {e}"))?;
        if theme.schema > SCHEMA_VERSION {
            return Err(format!("Unsupported theme schema version {}", theme.schema));
        }
        theme.builtin = false;
        Ok(theme.sanitized())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Notepad and PowerShell may put a byte order mark before the text.
    #[test]
    fn a_theme_file_with_a_byte_order_mark_is_read() {
        let json = r#"{ "id": "user:marked", "name": "Marked", "dark": {} }"#;
        let theme = NativeTheme::from_json_str(&format!("\u{feff}{json}")).unwrap();
        assert_eq!(theme.name, "Marked");
    }

    #[test]
    fn rejects_unc_device_and_strips_file_wallpapers_from_external_json() {
        for bad in [
            r"\\attacker\share\img.png",
            "//attacker/share/img.png",
            r"\\?\UNC\attacker\share\img.png",
            r"\\.\PhysicalDrive0",
            "/dev/zero",
            "",
        ] {
            assert!(
                !WallpaperSource::File(PathBuf::from(bad)).is_safe(),
                "expected unsafe: {bad:?}"
            );
        }
        assert!(WallpaperSource::File(PathBuf::from("C:\\wallpapers\\bg.png")).is_safe());

        let mut theme = NativeTheme {
            id: "user:ext".into(),
            ..NativeTheme::default()
        };
        theme.dark.as_mut().unwrap().background = BackgroundSpec::Wallpaper {
            source: WallpaperSource::File(PathBuf::from("C:\\wallpapers\\bg.png")),
            dim: 0.2,
            tint: None,
            blur_px: 0.0,
        };
        let json = theme.to_json_pretty().unwrap();
        let imported = NativeTheme::from_json_str(&json).unwrap();
        assert_eq!(
            imported.dark.unwrap().background,
            BackgroundSpec::Solid(Color32::TRANSPARENT)
        );
        let local = NativeTheme::from_local_json_str(&json).unwrap();
        assert!(matches!(
            local.dark.unwrap().background,
            BackgroundSpec::Wallpaper {
                source: WallpaperSource::File(_),
                ..
            }
        ));
    }

    #[test]
    fn outlines_and_corners_from_a_file_stay_in_range_and_in_use() {
        let raw = r##"{"id": "user:t", "name": "T", "dark": {
            "border": {"kind": "accent", "width": 5.0, "color": "#ff0000"},
            "edges": {
                "style": {"kind": "accent", "width": 5.0, "color": "#ff0000"},
                "sidebar": {"width": 900.0, "color": "#00ff00", "sides": 255},
                "queue": {"width": -3.0, "color": "#00ff00", "sides": 0}
            },
            "radii": {"style": "default", "card": 1e30, "button": -4.0}
        }}"##;
        let v = NativeTheme::from_json_str(raw).unwrap().dark.unwrap();
        let (edges, radii) = (v.edges.unwrap(), v.radii.unwrap());
        assert_eq!(edges.sidebar.unwrap().width, MAX_BORDER_WIDTH);
        assert_eq!(edges.queue.unwrap().width, 0.0);
        assert_eq!(
            (radii.card, radii.button),
            (Some(MAX_CORNER_RADIUS), Some(0.0))
        );
        // The outlines count only while the border is the one they came with.
        assert_eq!(edges.style, v.border);
    }

    /// The boxes' borders count beside a border of the same style, which is
    /// kept in range, and a number too large for a float must not be saved as
    /// one that no longer loads.
    #[test]
    fn a_wide_border_leaves_the_boxes_theirs_and_the_file_readable() {
        for width in ["3.0", "1e39"] {
            let raw = format!(
                r##"{{"id": "user:t", "name": "T", "dark": {{
                    "border": {{"kind": "accent", "width": {width}}},
                    "boxes": {{
                        "border": {{"kind": "accent", "width": {width}}},
                        "songs": {{"fill": "#222222",
                            "border": {{"width": 2.0, "color": "#ff0000", "sides": 15}}}}
                    }}
                }}}}"##
            );
            let theme = NativeTheme::from_json_str(&raw).unwrap();
            let json = theme.to_json_pretty().unwrap();
            assert!(NativeTheme::from_local_json_str(&json).is_ok(), "{width}");
            let shown = crate::native_theme::resolve(&theme, true, 1).unwrap();
            assert!(shown.boxes.songs.unwrap().border.is_some(), "{width}");
        }
    }

    #[test]
    fn sanitizes_nan_inf_excess_stops_and_large_dot_spacing() {
        let stops: Vec<(f32, Color32)> = (0..100)
            .map(|i| (1.0 - i as f32 / 100.0, Color32::WHITE))
            .collect();
        let mut v = ThemeVariant {
            background: BackgroundSpec::Layered {
                base: Color32::BLACK,
                layers: vec![
                    BackgroundLayer::Linear {
                        angle_deg: f32::NAN,
                        stops,
                        oklab: false,
                    },
                    BackgroundLayer::Radial {
                        center: [f32::INFINITY, f32::NEG_INFINITY],
                        radius: [f32::NAN, 0.0],
                        stops: vec![(f32::NAN, Color32::RED)],
                        is_circle: true,
                    },
                    BackgroundLayer::Dots {
                        spacing: 1600.0,
                        spacing_y: Some(1200.0),
                        radius: f32::NAN,
                        color: Color32::WHITE,
                        offset: [f32::INFINITY, f32::NAN],
                    },
                ],
            },
            ..ThemeVariant::default()
        };
        v.regions.sidebar.blur_px = f32::NAN;
        v.regions.sidebar.opacity = f32::INFINITY;
        v.sanitize();
        assert_eq!(v.regions.sidebar.blur_px, 0.0);
        assert_eq!(v.regions.sidebar.opacity, 1.0);
        let BackgroundSpec::Layered { layers, .. } = v.background else {
            panic!("expected layered background");
        };
        match &layers[0] {
            BackgroundLayer::Linear {
                angle_deg, stops, ..
            } => {
                assert!(angle_deg.is_finite());
                assert_eq!(stops.len(), MAX_GRADIENT_STOPS);
                assert!(stops.windows(2).all(|w| w[0].0 <= w[1].0));
            }
            _ => panic!("expected linear"),
        }
        match &layers[2] {
            BackgroundLayer::Dots {
                spacing,
                spacing_y,
                radius,
                offset,
                ..
            } => {
                assert_eq!(*spacing, 1600.0);
                assert_eq!(*spacing_y, Some(1200.0));
                assert!(radius.is_finite());
                assert!(offset[0].is_finite() && offset[1].is_finite());
            }
            _ => panic!("expected dots"),
        }
    }

    #[test]
    fn schema_preserves_over_100_percent_stops_and_back_compat_defaults() {
        let old_json = r##"{
            "schema": 1,
            "id": "user:legacy",
            "name": "Legacy",
            "mode": "dark",
            "dark": {
                "background": {
                    "kind": "layered",
                    "value": {
                        "base": "#000000",
                        "layers": [
                            { "kind": "radial", "center": [0.5, 0.5], "radius": [0.6, 0.6], "stops": [[0.0, "#FF0000"], [1.1, "#0000FF"]] },
                            { "kind": "dots", "spacing": 200.0, "radius": 1.0, "color": "#FFFFFF" }
                        ]
                    }
                }
            }
        }"##;
        let parsed = NativeTheme::from_json_str(old_json).unwrap();
        let dark = parsed.dark.as_ref().unwrap();
        assert!(dark.now_playing_bg.is_none());
        assert_eq!(dark.regions.titlebar, RegionGlassSpec::default());
        assert_eq!(dark.regions.menu, RegionGlassSpec::default());
        let BackgroundSpec::Layered { layers, .. } = &dark.background else {
            panic!("expected layered");
        };
        match &layers[0] {
            BackgroundLayer::Radial {
                stops, is_circle, ..
            } => {
                assert!(!is_circle);
                assert!((stops[1].0 - 1.1).abs() < 1e-4);
            }
            _ => panic!("expected radial"),
        }
        match &layers[1] {
            BackgroundLayer::Dots { spacing_y, .. } => assert_eq!(*spacing_y, None),
            _ => panic!("expected dots"),
        }
    }

    #[test]
    fn importer_rev_and_local_font_family_sanitization_behave_safely() {
        let mut stale = NativeTheme {
            id: "luna:old-theme".into(),
            importer_rev: 0,
            ..NativeTheme::default()
        };
        assert!(stale.needs_recompile());
        stale.importer_rev = IMPORTER_REV;
        assert!(!stale.needs_recompile());

        let user = NativeTheme {
            id: "user:handcrafted".into(),
            importer_rev: 0,
            ..NativeTheme::default()
        };
        assert!(!user.needs_recompile());

        assert_eq!(
            sanitize_font_family("  \"Inter\"  ").as_deref(),
            Some("Inter")
        );
        assert_eq!(sanitize_font_family("../evil.ttf"), None);
        assert_eq!(sanitize_font_family(r"C:\Windows\Fonts\arial.ttf"), None);

        let mut v = ThemeVariant {
            font: FontStyle::Custom,
            font_family: Some("..\\bad".into()),
            ..ThemeVariant::default()
        };
        v.sanitize();
        assert_eq!(v.font, FontStyle::Default);
        assert_eq!(v.font_family, None);
    }

    #[test]
    fn wallpaper_url_rejects_loopback_private_ipv6_and_credentials() {
        for bad in [
            "http://cdn.example/bg.png",
            "https://127.0.0.1/bg.png",
            "https://localhost/bg.png",
            "https://localhost./bg.png",
            "https://sub.localhost/bg.png",
            "https://10.0.0.5/bg.png",
            "https://192.168.1.10/bg.png",
            "https://100.64.0.1/bg.png",
            "https://169.254.169.254/latest/meta-data",
            "https://[::1]/bg.png",
            "https://[::ffff:127.0.0.1]/bg.png",
            "https://[fc00::1]/bg.png",
            "https://[fe80::1]/bg.png",
            "https://user:pass@cdn.example/bg.png",
        ] {
            assert!(
                !WallpaperSource::Url(bad.into()).is_safe(),
                "expected unsafe wallpaper URL: {bad}"
            );
        }
        assert!(WallpaperSource::Url("https://cdn.example/bg.webp".into()).is_safe());

        let mut v = ThemeVariant {
            background: BackgroundSpec::Wallpaper {
                source: WallpaperSource::Url("https://127.0.0.1/secret.png".into()),
                dim: 0.2,
                tint: None,
                blur_px: 0.0,
            },
            ..ThemeVariant::default()
        };
        v.sanitize();
        assert_eq!(v.background, BackgroundSpec::Solid(Color32::TRANSPARENT));
    }
}
