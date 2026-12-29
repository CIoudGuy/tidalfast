//! Versioned `.tidalfast-theme.json` schema, hex color serde, and bounds clamping.

use std::path::{Component, Path, PathBuf, Prefix};

use egui::Color32;
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};

pub const SCHEMA_VERSION: u32 = 1;
pub const IMPORTER_REV: u32 = 3;
pub const MAX_BLUR_PX: f32 = 28.0;
pub const MAX_BG_LAYERS: usize = 16;
pub const MAX_GRADIENT_STOPS: usize = 32;
pub const MAX_DOTS_SPACING: f32 = 2048.0;
pub const MAX_BORDER_WIDTH: f32 = 2.0;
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

mod color_hex {
    use super::*;
    pub fn serialize<S: Serializer>(c: &Color32, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&format_hex_color(*c))
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Color32, D::Error> {
        let raw = String::deserialize(d)?;
        parse_hex_color(&raw).ok_or_else(|| de::Error::custom(format!("invalid hex: {raw:?}")))
    }
}

mod opt_hex {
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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum WallpaperSource {
    Url(String),
    File(PathBuf),
    DataUri(String),
}

impl WallpaperSource {
    pub fn is_safe(&self) -> bool {
        match self {
            Self::Url(url) => {
                let t = url.trim();
                t.len() <= 2048
                    && t.starts_with("https://")
                    && !t.chars().any(|c| c.is_whitespace() || c.is_control())
            }
            Self::File(path) => is_safe_local_file_path(path),
            Self::DataUri(uri) => {
                uri.len() <= MAX_DATA_URI_CHARS
                    && uri
                        .get(..32)
                        .unwrap_or(uri)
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

/// Searches standard local OS font directories for an installed font matching
/// `family` (case-insensitive normalized stem). Never downloads remote fonts.
pub fn find_local_font_file(family: &str) -> Option<PathBuf> {
    let clean = sanitize_font_family(family)?;
    let needle = normalize_font_key(&clean);
    if needle.is_empty() {
        return None;
    }
    let mut dirs = Vec::new();
    #[cfg(target_os = "windows")]
    {
        dirs.push(PathBuf::from(r"C:\Windows\Fonts"));
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            dirs.push(
                PathBuf::from(local)
                    .join("Microsoft")
                    .join("Windows")
                    .join("Fonts"),
            );
        }
    }
    #[cfg(target_os = "macos")]
    {
        dirs.push(PathBuf::from("/System/Library/Fonts"));
        dirs.push(PathBuf::from("/Library/Fonts"));
        if let Some(home) = std::env::var_os("HOME") {
            dirs.push(PathBuf::from(home).join("Library").join("Fonts"));
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        dirs.push(PathBuf::from("/usr/share/fonts"));
        dirs.push(PathBuf::from("/usr/local/share/fonts"));
        if let Some(home) = std::env::var_os("HOME") {
            dirs.push(
                PathBuf::from(&home)
                    .join(".local")
                    .join("share")
                    .join("fonts"),
            );
            dirs.push(PathBuf::from(home).join(".fonts"));
        }
    }
    for root in dirs {
        if let Some(found) = scan_font_dir(&root, &needle, 2) {
            return Some(found);
        }
    }
    None
}

fn normalize_font_key(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn scan_font_dir(dir: &Path, needle: &str, depth: usize) -> Option<PathBuf> {
    let entries = std::fs::read_dir(dir).ok()?;
    let mut subdirs = Vec::new();
    let mut best: Option<(u8, PathBuf)> = None;
    for entry in entries.flatten().take(4096) {
        let path = entry.path();
        if path.is_dir() {
            if depth > 0 {
                subdirs.push(path);
            }
            continue;
        }
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase);
        if !matches!(ext.as_deref(), Some("ttf" | "otf" | "ttc")) {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let key = normalize_font_key(stem);
        let rank = if key == needle || key == format!("{needle}regular") {
            0
        } else if key.starts_with(needle) {
            1
        } else {
            continue;
        };
        if best.as_ref().is_none_or(|(r, _)| rank < *r) {
            best = Some((rank, path));
            if rank == 0 {
                break;
            }
        }
    }
    if let Some((_, p)) = best {
        return Some(p);
    }
    for sub in subdirs {
        if let Some(found) = scan_font_dir(&sub, needle, depth - 1) {
            return Some(found);
        }
    }
    None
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_family: Option<String>,
    pub override_now_playing_bg: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub now_playing_bg: Option<BackgroundSpec>,
}

impl ThemeVariant {
    pub fn sanitize(&mut self) {
        sanitize_bg(&mut self.background);
        if let Some(bg) = &mut self.now_playing_bg {
            sanitize_bg(bg);
        }
        for reg in [
            &mut self.regions.sidebar,
            &mut self.regions.player_bar,
            &mut self.regions.topbar,
            &mut self.regions.titlebar,
            &mut self.regions.queue,
            &mut self.regions.cards,
            &mut self.regions.menu,
        ] {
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
        if let BorderStyle::Accent { width, .. } = &mut self.border {
            *width = finite_clamp(*width, 1.0, 0.5, MAX_BORDER_WIDTH);
        }
        if let Some(w) = &mut self.scrollbar.width {
            *w = finite_clamp(*w, 8.0, 0.0, 16.0);
        }
        self.font_family = self.font_family.as_deref().and_then(sanitize_font_family);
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

fn clamp_stops(stops: &mut Vec<(f32, Color32)>) {
    stops.truncate(MAX_GRADIENT_STOPS);
    for (p, _) in stops.iter_mut() {
        *p = finite_clamp(*p, 0.0, -2.0, 4.0);
    }
    stops.sort_by(|a, b| a.0.total_cmp(&b.0));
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
        }
    }
}

impl NativeTheme {
    /// Whether this imported CSS theme was compiled with an older importer
    /// revision and should be recompiled from cached CSS when available.
    pub fn needs_recompile(&self) -> bool {
        self.id.starts_with("luna:") && self.importer_rev < IMPORTER_REV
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
        assert_eq!(find_local_font_file("../etc/passwd"), None);

        let mut v = ThemeVariant {
            font: FontStyle::Custom,
            font_family: Some("..\\bad".into()),
            ..ThemeVariant::default()
        };
        v.sanitize();
        assert_eq!(v.font, FontStyle::Default);
        assert_eq!(v.font_family, None);
    }
}
