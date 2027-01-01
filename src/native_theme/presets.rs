//! Twelve curated, zero-network, contrast-verified built-in native themes.

use std::sync::OnceLock;

use egui::Color32;

use super::schema::{
    BackgroundLayer, BackgroundSpec, BorderStyle, CompatBadge, CornerStyle, FontStyle, NativeTheme,
    PaletteSpec, PlayerBarStyle, RegionGlassSpec, RegionsSpec, SCHEMA_VERSION, ScrollbarSpec,
    SidebarStyle, ThemeMode, ThemeVariant,
};

pub const DEFAULT_ID: &str = "builtin:default";

static BUILTINS: OnceLock<Vec<NativeTheme>> = OnceLock::new();

pub fn all() -> &'static [NativeTheme] {
    BUILTINS.get_or_init(build_presets).as_slice()
}

pub fn by_id(id: &str) -> Option<&'static NativeTheme> {
    all().iter().find(|t| t.id == id)
}

const fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

fn builtin(
    id: &str,
    name: &str,
    mode: ThemeMode,
    dark: Option<ThemeVariant>,
    light: Option<ThemeVariant>,
) -> NativeTheme {
    NativeTheme {
        schema: SCHEMA_VERSION,
        importer_rev: 0,
        id: id.into(),
        name: name.into(),
        author: Some("Tidalfast".into()),
        source_url: None,
        mode,
        dark,
        light,
        compat: CompatBadge::Native,
        builtin: true,
        hand_edited: false,
    }
}

fn glass(fill: Color32, opacity: f32, blur_px: f32, saturate: f32) -> RegionGlassSpec {
    RegionGlassSpec {
        fill: Some(fill),
        opacity,
        blur_px,
        saturate,
        brightness: 1.0,
    }
}

fn build_presets() -> Vec<NativeTheme> {
    vec![
        default_preset(),
        amoled_midnight(),
        frosted_glass(),
        cotton_candy(),
        starlight(),
        catppuccin(),
        rose_pine(),
        nord(),
        tokyo_night(),
        dracula(),
        everforest(),
        monospace_terminal(),
    ]
}

fn default_preset() -> NativeTheme {
    builtin(
        DEFAULT_ID,
        "Default",
        ThemeMode::Adaptive,
        Some(ThemeVariant::default()),
        Some(ThemeVariant::default()),
    )
}

fn amoled_midnight() -> NativeTheme {
    let v = ThemeVariant {
        palette: PaletteSpec {
            window: Some(rgb(0x00, 0x00, 0x00)),
            sidebar: Some(rgb(0x00, 0x00, 0x00)),
            main: Some(rgb(0x00, 0x00, 0x00)),
            panel: Some(rgb(0x04, 0x04, 0x06)),
            surface: Some(rgb(0x0B, 0x0B, 0x0E)),
            surface_hover: Some(rgb(0x14, 0x14, 0x18)),
            surface_active: Some(rgb(0x1D, 0x1D, 0x24)),
            card: Some(rgb(0x09, 0x09, 0x0C)),
            player_bar: Some(rgb(0x06, 0x06, 0x08)),
            overlay: Some(rgb(0x10, 0x10, 0x14)),
            text: Some(rgb(0xFF, 0xFF, 0xFF)),
            secondary: Some(rgb(0x9A, 0x9A, 0xA4)),
            dim: Some(rgb(0x6E, 0x6E, 0x78)),
            hairline: Some(rgb(0x1A, 0x1A, 0x20)),
            accent: Some(rgb(0x33, 0xFF, 0xEE)),
            ..PaletteSpec::default()
        },
        background: BackgroundSpec::Solid(rgb(0x00, 0x00, 0x00)),
        border: BorderStyle::Subtle,
        ..ThemeVariant::default()
    };
    builtin(
        "builtin:amoled-midnight",
        "AMOLED Midnight",
        ThemeMode::Dark,
        Some(v),
        None,
    )
}

fn frosted_glass() -> NativeTheme {
    let dark = ThemeVariant {
        palette: PaletteSpec {
            window: Some(rgb(0x0B, 0x11, 0x20)),
            sidebar: Some(rgb(0x11, 0x18, 0x27)),
            panel: Some(rgb(0x11, 0x18, 0x27)),
            surface: Some(rgb(0x1B, 0x25, 0x3A)),
            card: Some(rgb(0x16, 0x1F, 0x31)),
            player_bar: Some(rgb(0x13, 0x1B, 0x2C)),
            overlay: Some(rgb(0x1A, 0x23, 0x38)),
            text: Some(rgb(0xF4, 0xF7, 0xFC)),
            secondary: Some(rgb(0xA6, 0xB2, 0xC8)),
            hairline: Some(rgb(0x2B, 0x36, 0x4D)),
            accent: Some(rgb(0x2D, 0xD4, 0xBF)),
            ..PaletteSpec::default()
        },
        background: BackgroundSpec::Layered {
            base: rgb(0x0B, 0x11, 0x20),
            layers: vec![
                BackgroundLayer::Linear {
                    angle_deg: 145.0,
                    stops: vec![
                        (0.0, rgb(0x0F, 0x17, 0x2A)),
                        (0.52, rgb(0x0B, 0x11, 0x20)),
                        (1.0, rgb(0x16, 0x10, 0x26)),
                    ],
                    oklab: true,
                },
                BackgroundLayer::Radial {
                    center: [0.18, 0.22],
                    radius: [0.62, 0.62],
                    stops: vec![
                        (0.0, Color32::from_rgba_unmultiplied(0x2D, 0xD4, 0xBF, 62)),
                        (1.0, Color32::TRANSPARENT),
                    ],
                    is_circle: true,
                },
                BackgroundLayer::Radial {
                    center: [0.84, 0.78],
                    radius: [0.66, 0.66],
                    stops: vec![
                        (0.0, Color32::from_rgba_unmultiplied(0x63, 0x66, 0xF1, 68)),
                        (1.0, Color32::TRANSPARENT),
                    ],
                    is_circle: true,
                },
            ],
        },
        regions: RegionsSpec {
            sidebar: glass(rgb(0x11, 0x18, 0x27), 0.56, 18.0, 1.25),
            player_bar: glass(rgb(0x13, 0x1B, 0x2C), 0.60, 20.0, 1.3),
            topbar: glass(rgb(0x0F, 0x16, 0x26), 0.54, 16.0, 1.2),
            queue: glass(rgb(0x12, 0x1A, 0x2B), 0.64, 18.0, 1.25),
            cards: glass(rgb(0x18, 0x22, 0x36), 0.58, 12.0, 1.1),
            titlebar: glass(rgb(0x0F, 0x16, 0x26), 0.54, 16.0, 1.2),
            menu: glass(rgb(0x16, 0x20, 0x33), 0.64, 16.0, 1.2),
            ..RegionsSpec::default()
        },
        corners: CornerStyle::Rounded,
        border: BorderStyle::Subtle,
        ..ThemeVariant::default()
    };
    let light = ThemeVariant {
        palette: PaletteSpec {
            window: Some(rgb(0xEE, 0xF2, 0xF8)),
            sidebar: Some(rgb(0xF6, 0xF8, 0xFC)),
            panel: Some(rgb(0xF6, 0xF8, 0xFC)),
            surface: Some(rgb(0xE6, 0xEB, 0xF4)),
            card: Some(rgb(0xFF, 0xFF, 0xFF)),
            player_bar: Some(rgb(0xFA, 0xFB, 0xFE)),
            overlay: Some(rgb(0xFF, 0xFF, 0xFF)),
            text: Some(rgb(0x12, 0x15, 0x1E)),
            secondary: Some(rgb(0x52, 0x59, 0x6A)),
            hairline: Some(rgb(0xD3, 0xDA, 0xE7)),
            accent: Some(rgb(0x00, 0x7A, 0x72)),
            ..PaletteSpec::default()
        },
        background: BackgroundSpec::Layered {
            base: rgb(0xF2, 0xF5, 0xFA),
            layers: vec![
                BackgroundLayer::Linear {
                    angle_deg: 145.0,
                    stops: vec![
                        (0.0, rgb(0xDD, 0xEB, 0xFB)),
                        (0.52, rgb(0xF2, 0xF5, 0xFA)),
                        (1.0, rgb(0xEA, 0xE2, 0xFA)),
                    ],
                    oklab: true,
                },
                BackgroundLayer::Radial {
                    center: [0.16, 0.18],
                    radius: [0.60, 0.60],
                    stops: vec![
                        (0.0, Color32::from_rgba_unmultiplied(0x38, 0xBD, 0xF8, 48)),
                        (1.0, Color32::TRANSPARENT),
                    ],
                    is_circle: true,
                },
                BackgroundLayer::Radial {
                    center: [0.84, 0.82],
                    radius: [0.64, 0.64],
                    stops: vec![
                        (0.0, Color32::from_rgba_unmultiplied(0xA7, 0x8B, 0xFA, 48)),
                        (1.0, Color32::TRANSPARENT),
                    ],
                    is_circle: true,
                },
            ],
        },
        regions: RegionsSpec {
            sidebar: glass(rgb(0xFF, 0xFF, 0xFF), 0.56, 18.0, 1.2),
            player_bar: glass(rgb(0xFF, 0xFF, 0xFF), 0.62, 20.0, 1.25),
            topbar: glass(rgb(0xFF, 0xFF, 0xFF), 0.54, 16.0, 1.15),
            queue: glass(rgb(0xFF, 0xFF, 0xFF), 0.64, 18.0, 1.2),
            cards: glass(rgb(0xFF, 0xFF, 0xFF), 0.60, 12.0, 1.1),
            titlebar: glass(rgb(0xFF, 0xFF, 0xFF), 0.54, 16.0, 1.15),
            menu: glass(rgb(0xFF, 0xFF, 0xFF), 0.64, 16.0, 1.2),
            ..RegionsSpec::default()
        },
        corners: CornerStyle::Rounded,
        border: BorderStyle::Subtle,
        ..ThemeVariant::default()
    };
    builtin(
        "builtin:frosted-glass",
        "Frosted Glass",
        ThemeMode::Adaptive,
        Some(dark),
        Some(light),
    )
}

fn cotton_candy() -> NativeTheme {
    let dark = ThemeVariant {
        palette: PaletteSpec {
            window: Some(rgb(0x1A, 0x13, 0x2F)),
            sidebar: Some(rgb(0x23, 0x18, 0x35)),
            panel: Some(rgb(0x23, 0x18, 0x35)),
            surface: Some(rgb(0x2E, 0x20, 0x42)),
            card: Some(rgb(0x27, 0x1B, 0x39)),
            player_bar: Some(rgb(0x26, 0x19, 0x38)),
            overlay: Some(rgb(0x2C, 0x1E, 0x3F)),
            text: Some(rgb(0xFC, 0xF2, 0xFA)),
            secondary: Some(rgb(0xCE, 0xB6, 0xD8)),
            hairline: Some(rgb(0x4A, 0x34, 0x62)),
            accent: Some(rgb(0xF9, 0xA8, 0xD4)),
            ..PaletteSpec::default()
        },
        background: BackgroundSpec::Layered {
            base: rgb(0x1A, 0x13, 0x2F),
            layers: vec![
                BackgroundLayer::Linear {
                    angle_deg: 135.0,
                    stops: vec![
                        (0.0, rgb(0x2D, 0x14, 0x38)),
                        (0.5, rgb(0x1A, 0x13, 0x2F)),
                        (1.0, rgb(0x10, 0x24, 0x3C)),
                    ],
                    oklab: true,
                },
                BackgroundLayer::Radial {
                    center: [0.18, 0.2],
                    radius: [0.65, 0.65],
                    stops: vec![
                        (0.0, Color32::from_rgba_unmultiplied(0xEC, 0x48, 0x99, 90)),
                        (1.0, Color32::TRANSPARENT),
                    ],
                    is_circle: true,
                },
                BackgroundLayer::Radial {
                    center: [0.85, 0.82],
                    radius: [0.65, 0.65],
                    stops: vec![
                        (0.0, Color32::from_rgba_unmultiplied(0x38, 0xBD, 0xF8, 80)),
                        (1.0, Color32::TRANSPARENT),
                    ],
                    is_circle: true,
                },
            ],
        },
        regions: RegionsSpec {
            sidebar: glass(rgb(0x24, 0x18, 0x38), 0.54, 18.0, 1.25),
            player_bar: glass(rgb(0x28, 0x1A, 0x3E), 0.60, 20.0, 1.3),
            topbar: glass(rgb(0x20, 0x15, 0x32), 0.52, 14.0, 1.15),
            queue: glass(rgb(0x24, 0x18, 0x38), 0.62, 18.0, 1.25),
            cards: glass(rgb(0x2C, 0x1E, 0x42), 0.58, 10.0, 1.1),
            titlebar: glass(rgb(0x20, 0x15, 0x32), 0.52, 14.0, 1.15),
            menu: glass(rgb(0x28, 0x1A, 0x3E), 0.62, 16.0, 1.2),
            ..RegionsSpec::default()
        },
        player_bar: PlayerBarStyle::Floating {
            margin_x: 16.0,
            margin_bottom: 12.0,
            radius: 18,
            shadow: true,
        },
        sidebar: SidebarStyle::Floating {
            margin: 10.0,
            radius: 16,
            shadow: true,
        },
        corners: CornerStyle::Rounded,
        border: BorderStyle::Subtle,
        ..ThemeVariant::default()
    };
    let light = ThemeVariant {
        palette: PaletteSpec {
            window: Some(rgb(0xFA, 0xEC, 0xF6)),
            sidebar: Some(rgb(0xFF, 0xF5, 0xFB)),
            panel: Some(rgb(0xFF, 0xF5, 0xFB)),
            surface: Some(rgb(0xF4, 0xE3, 0xF1)),
            card: Some(rgb(0xFF, 0xFA, 0xFD)),
            player_bar: Some(rgb(0xFF, 0xF7, 0xFC)),
            overlay: Some(rgb(0xFF, 0xF8, 0xFC)),
            text: Some(rgb(0x1E, 0x1B, 0x2E)),
            secondary: Some(rgb(0x57, 0x4E, 0x6B)),
            hairline: Some(rgb(0xE2, 0xCC, 0xE3)),
            accent: Some(rgb(0xB8, 0x32, 0x80)),
            ..PaletteSpec::default()
        },
        background: BackgroundSpec::LinearGradient {
            angle_deg: 135.0,
            stops: vec![
                (0.0, rgb(0xFD, 0xE2, 0xF1)),
                (0.5, rgb(0xF2, 0xE8, 0xFB)),
                (1.0, rgb(0xDE, 0xEE, 0xFC)),
            ],
            oklab: true,
        },
        regions: RegionsSpec {
            sidebar: glass(rgb(0xFF, 0xFF, 0xFF), 0.55, 16.0, 1.15),
            player_bar: glass(rgb(0xFF, 0xFF, 0xFF), 0.64, 18.0, 1.2),
            topbar: glass(rgb(0xFF, 0xFF, 0xFF), 0.48, 12.0, 1.1),
            queue: glass(rgb(0xFF, 0xFF, 0xFF), 0.68, 16.0, 1.15),
            cards: glass(rgb(0xFF, 0xFF, 0xFF), 0.64, 10.0, 1.1),
            titlebar: glass(rgb(0xFF, 0xFF, 0xFF), 0.48, 12.0, 1.1),
            menu: glass(rgb(0xFF, 0xFF, 0xFF), 0.68, 16.0, 1.15),
            ..RegionsSpec::default()
        },
        player_bar: PlayerBarStyle::Floating {
            margin_x: 16.0,
            margin_bottom: 12.0,
            radius: 18,
            shadow: true,
        },
        sidebar: SidebarStyle::Floating {
            margin: 10.0,
            radius: 16,
            shadow: true,
        },
        corners: CornerStyle::Rounded,
        border: BorderStyle::Subtle,
        ..ThemeVariant::default()
    };
    builtin(
        "builtin:cotton-candy",
        "Cotton Candy",
        ThemeMode::Adaptive,
        Some(dark),
        Some(light),
    )
}

fn starlight() -> NativeTheme {
    let v = ThemeVariant {
        palette: PaletteSpec {
            window: Some(rgb(0x07, 0x09, 0x14)),
            sidebar: Some(rgb(0x10, 0x14, 0x26)),
            panel: Some(rgb(0x10, 0x14, 0x26)),
            surface: Some(rgb(0x18, 0x1F, 0x38)),
            surface_hover: Some(rgb(0x20, 0x29, 0x47)),
            surface_active: Some(rgb(0x28, 0x33, 0x57)),
            card: Some(rgb(0x14, 0x1A, 0x30)),
            player_bar: Some(rgb(0x11, 0x16, 0x2A)),
            overlay: Some(rgb(0x16, 0x1C, 0x34)),
            text: Some(rgb(0xEE, 0xF2, 0xFF)),
            secondary: Some(rgb(0xA5, 0xB0, 0xD0)),
            dim: Some(rgb(0x73, 0x7F, 0xA4)),
            hairline: Some(rgb(0x28, 0x32, 0x54)),
            accent: Some(rgb(0xA5, 0xB4, 0xFC)),
            playing_lossless: Some(rgb(0x67, 0xE8, 0xF9)),
            playing_max: Some(rgb(0xFD, 0xE6, 0x8A)),
            danger: Some(rgb(0xFB, 0x71, 0x85)),
            ..PaletteSpec::default()
        },
        background: BackgroundSpec::Layered {
            base: rgb(0x07, 0x09, 0x14),
            layers: vec![
                BackgroundLayer::Linear {
                    angle_deg: 155.0,
                    stops: vec![
                        (0.0, rgb(0x07, 0x09, 0x14)),
                        (0.55, rgb(0x0B, 0x10, 0x24)),
                        (1.0, rgb(0x14, 0x10, 0x2C)),
                    ],
                    oklab: true,
                },
                BackgroundLayer::Radial {
                    center: [0.22, 0.24],
                    radius: [0.58, 0.58],
                    stops: vec![
                        (0.0, Color32::from_rgba_unmultiplied(0x63, 0x66, 0xF1, 58)),
                        (1.0, Color32::TRANSPARENT),
                    ],
                    is_circle: true,
                },
                BackgroundLayer::Radial {
                    center: [0.82, 0.76],
                    radius: [0.56, 0.56],
                    stops: vec![
                        (0.0, Color32::from_rgba_unmultiplied(0x38, 0xBD, 0xF8, 46)),
                        (1.0, Color32::TRANSPARENT),
                    ],
                    is_circle: true,
                },
                BackgroundLayer::Dots {
                    spacing: 210.0,
                    spacing_y: Some(170.0),
                    radius: 1.2,
                    color: Color32::from_rgba_unmultiplied(0xEE, 0xF2, 0xFF, 210),
                    offset: [37.0, 29.0],
                },
                BackgroundLayer::Dots {
                    spacing: 310.0,
                    spacing_y: Some(250.0),
                    radius: 1.5,
                    color: Color32::from_rgba_unmultiplied(0xC7, 0xD2, 0xFE, 235),
                    offset: [142.0, 113.0],
                },
                BackgroundLayer::Dots {
                    spacing: 155.0,
                    spacing_y: Some(195.0),
                    radius: 0.9,
                    color: Color32::from_rgba_unmultiplied(0xBA, 0xE6, 0xFD, 165),
                    offset: [88.0, 161.0],
                },
            ],
        },
        regions: RegionsSpec {
            sidebar: glass(rgb(0x10, 0x14, 0x26), 0.56, 18.0, 1.2),
            player_bar: glass(rgb(0x11, 0x16, 0x2A), 0.60, 20.0, 1.25),
            topbar: glass(rgb(0x0D, 0x11, 0x22), 0.54, 14.0, 1.15),
            queue: glass(rgb(0x10, 0x15, 0x28), 0.62, 18.0, 1.2),
            cards: glass(rgb(0x14, 0x1A, 0x30), 0.58, 12.0, 1.15),
            titlebar: glass(rgb(0x0D, 0x11, 0x22), 0.54, 14.0, 1.15),
            menu: glass(rgb(0x14, 0x1B, 0x33), 0.64, 16.0, 1.2),
            ..RegionsSpec::default()
        },
        player_bar: PlayerBarStyle::Floating {
            margin_x: 16.0,
            margin_bottom: 12.0,
            radius: 18,
            shadow: true,
        },
        sidebar: SidebarStyle::Floating {
            margin: 10.0,
            radius: 16,
            shadow: true,
        },
        corners: CornerStyle::Rounded,
        border: BorderStyle::Subtle,
        ..ThemeVariant::default()
    };
    builtin(
        "builtin:starlight",
        "Starlight",
        ThemeMode::Dark,
        Some(v),
        None,
    )
}

fn catppuccin() -> NativeTheme {
    let dark = ThemeVariant {
        palette: PaletteSpec {
            window: Some(rgb(0x1E, 0x1E, 0x2E)),
            sidebar: Some(rgb(0x18, 0x18, 0x25)),
            panel: Some(rgb(0x18, 0x18, 0x25)),
            surface: Some(rgb(0x31, 0x32, 0x44)),
            surface_hover: Some(rgb(0x3B, 0x3D, 0x52)),
            surface_active: Some(rgb(0x45, 0x47, 0x5A)),
            card: Some(rgb(0x26, 0x27, 0x38)),
            player_bar: Some(rgb(0x18, 0x18, 0x25)),
            overlay: Some(rgb(0x2B, 0x2C, 0x3F)),
            text: Some(rgb(0xCD, 0xD6, 0xF4)),
            secondary: Some(rgb(0xA6, 0xAD, 0xC8)),
            dim: Some(rgb(0x7F, 0x84, 0x9C)),
            hairline: Some(rgb(0x31, 0x32, 0x44)),
            accent: Some(rgb(0x89, 0xB4, 0xFA)),
            playing_lossless: Some(rgb(0x94, 0xE2, 0xD5)),
            playing_max: Some(rgb(0xF9, 0xE2, 0xAF)),
            danger: Some(rgb(0xF3, 0x8B, 0xA8)),
            ..PaletteSpec::default()
        },
        background: BackgroundSpec::Solid(rgb(0x1E, 0x1E, 0x2E)),
        ..ThemeVariant::default()
    };
    let light = ThemeVariant {
        palette: PaletteSpec {
            window: Some(rgb(0xEF, 0xF1, 0xF5)),
            sidebar: Some(rgb(0xE6, 0xE9, 0xEF)),
            panel: Some(rgb(0xE6, 0xE9, 0xEF)),
            surface: Some(rgb(0xDC, 0xE0, 0xE8)),
            surface_hover: Some(rgb(0xCC, 0xD0, 0xDA)),
            surface_active: Some(rgb(0xBC, 0xC0, 0xCC)),
            card: Some(rgb(0xF7, 0xF8, 0xFB)),
            player_bar: Some(rgb(0xE6, 0xE9, 0xEF)),
            overlay: Some(rgb(0xFA, 0xFB, 0xFD)),
            text: Some(rgb(0x4C, 0x4F, 0x69)),
            secondary: Some(rgb(0x5C, 0x5F, 0x77)),
            dim: Some(rgb(0x6C, 0x6F, 0x85)),
            hairline: Some(rgb(0xCC, 0xD0, 0xDA)),
            accent: Some(rgb(0x1E, 0x66, 0xF5)),
            playing_lossless: Some(rgb(0x17, 0x92, 0x99)),
            playing_max: Some(rgb(0xDF, 0x8E, 0x1D)),
            danger: Some(rgb(0xD2, 0x0F, 0x39)),
            ..PaletteSpec::default()
        },
        background: BackgroundSpec::Solid(rgb(0xEF, 0xF1, 0xF5)),
        ..ThemeVariant::default()
    };
    builtin(
        "builtin:catppuccin",
        "Catppuccin",
        ThemeMode::Adaptive,
        Some(dark),
        Some(light),
    )
}

fn rose_pine() -> NativeTheme {
    let dark = ThemeVariant {
        palette: PaletteSpec {
            window: Some(rgb(0x19, 0x17, 0x24)),
            sidebar: Some(rgb(0x1F, 0x1D, 0x2E)),
            panel: Some(rgb(0x1F, 0x1D, 0x2E)),
            surface: Some(rgb(0x26, 0x23, 0x3A)),
            card: Some(rgb(0x21, 0x1F, 0x32)),
            player_bar: Some(rgb(0x1F, 0x1D, 0x2E)),
            overlay: Some(rgb(0x26, 0x23, 0x3A)),
            text: Some(rgb(0xE0, 0xDE, 0xF4)),
            secondary: Some(rgb(0x90, 0x8C, 0xAA)),
            dim: Some(rgb(0x6E, 0x6A, 0x86)),
            hairline: Some(rgb(0x31, 0x2E, 0x47)),
            accent: Some(rgb(0xEB, 0xBC, 0xBA)),
            playing_lossless: Some(rgb(0x9C, 0xCF, 0xD8)),
            playing_max: Some(rgb(0xF6, 0xC1, 0x77)),
            danger: Some(rgb(0xEB, 0x6F, 0x92)),
            ..PaletteSpec::default()
        },
        background: BackgroundSpec::Solid(rgb(0x19, 0x17, 0x24)),
        ..ThemeVariant::default()
    };
    let light = ThemeVariant {
        palette: PaletteSpec {
            window: Some(rgb(0xFA, 0xF4, 0xED)),
            sidebar: Some(rgb(0xFF, 0xFA, 0xF3)),
            panel: Some(rgb(0xFF, 0xFA, 0xF3)),
            surface: Some(rgb(0xF2, 0xE9, 0xE1)),
            card: Some(rgb(0xFF, 0xFD, 0xF9)),
            player_bar: Some(rgb(0xF4, 0xED, 0xE8)),
            overlay: Some(rgb(0xFF, 0xFA, 0xF3)),
            text: Some(rgb(0x57, 0x52, 0x79)),
            secondary: Some(rgb(0x79, 0x75, 0x93)),
            dim: Some(rgb(0x98, 0x93, 0xA5)),
            hairline: Some(rgb(0xDF, 0xDA, 0xD9)),
            accent: Some(rgb(0xB4, 0x63, 0x7A)),
            playing_lossless: Some(rgb(0x28, 0x69, 0x83)),
            playing_max: Some(rgb(0xEA, 0x9D, 0x34)),
            danger: Some(rgb(0xB4, 0x63, 0x7A)),
            ..PaletteSpec::default()
        },
        background: BackgroundSpec::Solid(rgb(0xFA, 0xF4, 0xED)),
        ..ThemeVariant::default()
    };
    builtin(
        "builtin:rose-pine",
        "Rosé Pine",
        ThemeMode::Adaptive,
        Some(dark),
        Some(light),
    )
}

fn nord() -> NativeTheme {
    let dark = ThemeVariant {
        palette: PaletteSpec {
            window: Some(rgb(0x2E, 0x34, 0x40)),
            sidebar: Some(rgb(0x24, 0x29, 0x33)),
            panel: Some(rgb(0x24, 0x29, 0x33)),
            surface: Some(rgb(0x3B, 0x42, 0x52)),
            surface_hover: Some(rgb(0x43, 0x4C, 0x5E)),
            surface_active: Some(rgb(0x4C, 0x56, 0x6A)),
            card: Some(rgb(0x35, 0x3C, 0x4A)),
            player_bar: Some(rgb(0x24, 0x29, 0x33)),
            overlay: Some(rgb(0x3B, 0x42, 0x52)),
            text: Some(rgb(0xEC, 0xEF, 0xF4)),
            secondary: Some(rgb(0xD8, 0xDE, 0xE9)),
            dim: Some(rgb(0xA5, 0xB1, 0xC4)),
            hairline: Some(rgb(0x43, 0x4C, 0x5E)),
            accent: Some(rgb(0x88, 0xC0, 0xD0)),
            playing_lossless: Some(rgb(0x8F, 0xBC, 0xBB)),
            playing_max: Some(rgb(0xEB, 0xCB, 0x8B)),
            danger: Some(rgb(0xBF, 0x61, 0x6A)),
            ..PaletteSpec::default()
        },
        background: BackgroundSpec::Solid(rgb(0x2E, 0x34, 0x40)),
        ..ThemeVariant::default()
    };
    let light = ThemeVariant {
        palette: PaletteSpec {
            window: Some(rgb(0xEC, 0xEF, 0xF4)),
            sidebar: Some(rgb(0xE5, 0xE9, 0xF0)),
            panel: Some(rgb(0xE5, 0xE9, 0xF0)),
            surface: Some(rgb(0xD8, 0xDE, 0xE9)),
            surface_hover: Some(rgb(0xCB, 0xD3, 0xE1)),
            surface_active: Some(rgb(0xBE, 0xC8, 0xDA)),
            card: Some(rgb(0xF5, 0xF7, 0xFA)),
            player_bar: Some(rgb(0xE5, 0xE9, 0xF0)),
            overlay: Some(rgb(0xF8, 0xFA, 0xFC)),
            text: Some(rgb(0x2E, 0x34, 0x40)),
            secondary: Some(rgb(0x4C, 0x56, 0x6A)),
            dim: Some(rgb(0x61, 0x6E, 0x88)),
            hairline: Some(rgb(0xD0, 0xD7, 0xE3)),
            accent: Some(rgb(0x5E, 0x81, 0xAC)),
            playing_lossless: Some(rgb(0x4C, 0x7A, 0x82)),
            playing_max: Some(rgb(0xB4, 0x84, 0x3D)),
            danger: Some(rgb(0xBF, 0x61, 0x6A)),
            ..PaletteSpec::default()
        },
        background: BackgroundSpec::Solid(rgb(0xEC, 0xEF, 0xF4)),
        ..ThemeVariant::default()
    };
    builtin(
        "builtin:nord",
        "Nord",
        ThemeMode::Adaptive,
        Some(dark),
        Some(light),
    )
}

fn tokyo_night() -> NativeTheme {
    let v = ThemeVariant {
        palette: PaletteSpec {
            window: Some(rgb(0x1A, 0x1B, 0x26)),
            sidebar: Some(rgb(0x16, 0x16, 0x1E)),
            panel: Some(rgb(0x16, 0x16, 0x1E)),
            surface: Some(rgb(0x24, 0x28, 0x3B)),
            surface_hover: Some(rgb(0x2D, 0x33, 0x4A)),
            surface_active: Some(rgb(0x36, 0x3E, 0x59)),
            card: Some(rgb(0x1F, 0x23, 0x35)),
            player_bar: Some(rgb(0x16, 0x16, 0x1E)),
            overlay: Some(rgb(0x24, 0x28, 0x3B)),
            text: Some(rgb(0xC0, 0xCA, 0xF5)),
            secondary: Some(rgb(0x9A, 0xA5, 0xCE)),
            dim: Some(rgb(0x73, 0x7A, 0xA2)),
            hairline: Some(rgb(0x29, 0x2E, 0x42)),
            accent: Some(rgb(0x7A, 0xA2, 0xF7)),
            playing_lossless: Some(rgb(0x73, 0xDA, 0xCA)),
            playing_max: Some(rgb(0xE0, 0xAF, 0x68)),
            danger: Some(rgb(0xF7, 0x76, 0x8E)),
            ..PaletteSpec::default()
        },
        background: BackgroundSpec::Solid(rgb(0x1A, 0x1B, 0x26)),
        ..ThemeVariant::default()
    };
    builtin(
        "builtin:tokyo-night",
        "Tokyo Night",
        ThemeMode::Dark,
        Some(v),
        None,
    )
}

fn dracula() -> NativeTheme {
    let v = ThemeVariant {
        palette: PaletteSpec {
            window: Some(rgb(0x28, 0x2A, 0x36)),
            sidebar: Some(rgb(0x21, 0x22, 0x2C)),
            panel: Some(rgb(0x21, 0x22, 0x2C)),
            surface: Some(rgb(0x34, 0x37, 0x46)),
            surface_hover: Some(rgb(0x3E, 0x42, 0x54)),
            surface_active: Some(rgb(0x44, 0x47, 0x5A)),
            card: Some(rgb(0x2D, 0x30, 0x3E)),
            player_bar: Some(rgb(0x21, 0x22, 0x2C)),
            overlay: Some(rgb(0x34, 0x37, 0x46)),
            text: Some(rgb(0xF8, 0xF8, 0xF2)),
            secondary: Some(rgb(0xBF, 0xBF, 0xCE)),
            dim: Some(rgb(0x8C, 0x97, 0xBD)),
            hairline: Some(rgb(0x44, 0x47, 0x5A)),
            accent: Some(rgb(0xBD, 0x93, 0xF9)),
            playing_lossless: Some(rgb(0x8B, 0xE9, 0xFD)),
            playing_max: Some(rgb(0xF1, 0xFA, 0x8C)),
            danger: Some(rgb(0xFF, 0x55, 0x55)),
            ..PaletteSpec::default()
        },
        background: BackgroundSpec::Solid(rgb(0x28, 0x2A, 0x36)),
        ..ThemeVariant::default()
    };
    builtin("builtin:dracula", "Dracula", ThemeMode::Dark, Some(v), None)
}

fn everforest() -> NativeTheme {
    let dark = ThemeVariant {
        palette: PaletteSpec {
            window: Some(rgb(0x2D, 0x35, 0x3B)),
            sidebar: Some(rgb(0x23, 0x2A, 0x2E)),
            panel: Some(rgb(0x23, 0x2A, 0x2E)),
            surface: Some(rgb(0x34, 0x3F, 0x44)),
            surface_hover: Some(rgb(0x3D, 0x48, 0x4D)),
            surface_active: Some(rgb(0x47, 0x52, 0x58)),
            card: Some(rgb(0x32, 0x3C, 0x41)),
            player_bar: Some(rgb(0x23, 0x2A, 0x2E)),
            overlay: Some(rgb(0x37, 0x41, 0x45)),
            text: Some(rgb(0xD3, 0xC6, 0xAA)),
            secondary: Some(rgb(0x9D, 0xA9, 0xA0)),
            dim: Some(rgb(0x85, 0x92, 0x89)),
            hairline: Some(rgb(0x47, 0x52, 0x58)),
            accent: Some(rgb(0xA7, 0xC0, 0x80)),
            playing_lossless: Some(rgb(0x83, 0xC0, 0x92)),
            playing_max: Some(rgb(0xDB, 0xBC, 0x7F)),
            danger: Some(rgb(0xE6, 0x7E, 0x80)),
            ..PaletteSpec::default()
        },
        background: BackgroundSpec::Solid(rgb(0x2D, 0x35, 0x3B)),
        ..ThemeVariant::default()
    };
    let light = ThemeVariant {
        palette: PaletteSpec {
            window: Some(rgb(0xFD, 0xF6, 0xE3)),
            sidebar: Some(rgb(0xF4, 0xF0, 0xD9)),
            panel: Some(rgb(0xF4, 0xF0, 0xD9)),
            surface: Some(rgb(0xEF, 0xEA, 0xD2)),
            surface_hover: Some(rgb(0xE5, 0xDF, 0xC5)),
            surface_active: Some(rgb(0xDB, 0xD5, 0xBB)),
            card: Some(rgb(0xFA, 0xF3, 0xDF)),
            player_bar: Some(rgb(0xF4, 0xF0, 0xD9)),
            overlay: Some(rgb(0xFF, 0xFB, 0xEF)),
            text: Some(rgb(0x5C, 0x6A, 0x72)),
            secondary: Some(rgb(0x70, 0x80, 0x89)),
            dim: Some(rgb(0x82, 0x91, 0x81)),
            hairline: Some(rgb(0xDD, 0xD7, 0xBD)),
            accent: Some(rgb(0x5E, 0x8B, 0x3D)),
            playing_lossless: Some(rgb(0x35, 0xA7, 0x7C)),
            playing_max: Some(rgb(0xDF, 0xA0, 0x00)),
            danger: Some(rgb(0xF8, 0x55, 0x52)),
            ..PaletteSpec::default()
        },
        background: BackgroundSpec::Solid(rgb(0xFD, 0xF6, 0xE3)),
        ..ThemeVariant::default()
    };
    builtin(
        "builtin:everforest",
        "Everforest",
        ThemeMode::Adaptive,
        Some(dark),
        Some(light),
    )
}

fn monospace_terminal() -> NativeTheme {
    let v = ThemeVariant {
        palette: PaletteSpec {
            window: Some(rgb(0x08, 0x0A, 0x0C)),
            sidebar: Some(rgb(0x08, 0x0A, 0x0C)),
            main: Some(rgb(0x08, 0x0A, 0x0C)),
            panel: Some(rgb(0x0A, 0x0D, 0x10)),
            surface: Some(rgb(0x10, 0x15, 0x1A)),
            surface_hover: Some(rgb(0x16, 0x1E, 0x24)),
            surface_active: Some(rgb(0x1D, 0x28, 0x30)),
            card: Some(rgb(0x0B, 0x0E, 0x12)),
            player_bar: Some(rgb(0x09, 0x0C, 0x0F)),
            overlay: Some(rgb(0x0E, 0x13, 0x18)),
            text: Some(rgb(0xE2, 0xF2, 0xEF)),
            secondary: Some(rgb(0x88, 0xA6, 0xA2)),
            dim: Some(rgb(0x5E, 0x7A, 0x77)),
            hairline: Some(rgb(0x29, 0x48, 0x4D)),
            accent: Some(rgb(0x15, 0xCF, 0xA0)),
            playing_lossless: Some(rgb(0x15, 0xCF, 0xA0)),
            playing_max: Some(rgb(0xF2, 0xC9, 0x4C)),
            danger: Some(rgb(0xFF, 0x5C, 0x6C)),
        },
        background: BackgroundSpec::Solid(rgb(0x08, 0x0A, 0x0C)),
        corners: CornerStyle::Sharp,
        border: BorderStyle::Crisp,
        scrollbar: ScrollbarSpec {
            thumb: Some(rgb(0x26, 0x46, 0x4A)),
            thumb_hover: Some(rgb(0x15, 0xCF, 0xA0)),
            track: Some(rgb(0x0C, 0x10, 0x14)),
            width: Some(10.0),
            radius: Some(0),
            always_visible: true,
        },
        font: FontStyle::Monospace,
        ..ThemeVariant::default()
    };
    builtin(
        "builtin:monospace-terminal",
        "Monospace Terminal",
        ThemeMode::Dark,
        Some(v),
        None,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native_theme::resolve::{contrast_ratio, resolve};

    #[test]
    fn all_builtin_presets_pass_wcag_contrast_in_dark_and_light() {
        assert_eq!(all().len(), 12);
        assert!(resolve(by_id(DEFAULT_ID).unwrap(), true, 1).is_none());
        assert!(resolve(by_id(DEFAULT_ID).unwrap(), false, 1).is_none());
        for preset in all().iter().skip(1) {
            for dark in [true, false] {
                if let Some(resolved) = resolve(preset, dark, 1) {
                    let p = resolved.palette;
                    assert!(
                        contrast_ratio(p.text, p.window) >= 4.5,
                        "{} (dark={dark}) text/window contrast too low",
                        preset.id
                    );
                    assert!(
                        contrast_ratio(p.text, p.panel) >= 4.5,
                        "{} (dark={dark}) text/panel contrast too low",
                        preset.id
                    );
                    assert!(
                        contrast_ratio(p.text, p.surface) >= 4.5,
                        "{} (dark={dark}) text/surface contrast too low",
                        preset.id
                    );
                    assert!(
                        contrast_ratio(p.text, p.overlay) >= 4.5,
                        "{} (dark={dark}) text/overlay contrast too low",
                        preset.id
                    );
                    assert!(
                        contrast_ratio(p.secondary, p.window) >= 3.0,
                        "{} (dark={dark}) secondary/window contrast too low",
                        preset.id
                    );
                    assert!(
                        contrast_ratio(p.accent, p.window) >= 3.0,
                        "{} (dark={dark}) accent/window contrast too low",
                        preset.id
                    );
                }
            }
        }
        for id in [
            "builtin:frosted-glass",
            "builtin:cotton-candy",
            "builtin:starlight",
        ] {
            let t = by_id(id).expect("glass preset");
            for v in [&t.dark, &t.light].into_iter().flatten() {
                assert!(
                    v.regions.cards.blur_px >= 10.0,
                    "{id} cards should frost over canvas"
                );
                assert!(v.regions.cards.saturate >= 1.1);
            }
        }
    }
}
