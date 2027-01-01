use std::sync::Arc;
use std::time::{Duration, Instant};

use super::super::fonts_tick;
use crate::native_theme::{self, FontStyle, ThemeVariant, WebFont, resolve_variant};

/// The names of the app's own text faces once the theme's font is in place:
/// the first of the proportional family's.
fn first_face(ctx: &egui::Context) -> String {
    ctx.fonts(|f| f.definitions().families[&egui::FontFamily::Proportional][0].clone())
}

/// Runs passes until the app's text is drawn in `wanted`, or gives up.
fn drawn_in(ctx: &egui::Context, wanted: impl Fn(&str) -> bool) -> String {
    let until = Instant::now() + Duration::from_secs(20);
    loop {
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            fonts_tick(ui.ctx());
            ui.label("text");
        });
        out.textures_delta.clear();
        let face = first_face(ctx);
        if wanted(&face) || Instant::now() > until {
            return face;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn wear(font: FontStyle, family: Option<&str>, web_fonts: Vec<WebFont>) {
    let variant = ThemeVariant {
        font,
        font_family: family.map(Into::into),
        web_fonts,
        ..ThemeVariant::default()
    };
    let theme = resolve_variant("user:face".into(), &variant, true, 1);
    native_theme::clear();
    native_theme::set(Some(Arc::new(theme)));
}

/// A theme's font draws the app's text while the theme is on, and the app's
/// own face is back once it is not.
#[test]
fn a_themes_font_draws_the_apps_text() {
    use base64::Engine;
    let ctx = egui::Context::default();
    crate::theme::install(&ctx);
    let own = drawn_in(&ctx, |_| true);
    let font = include_bytes!("../../assets/fonts/HankenGrotesk.ttf");
    let face = |family: &str| WebFont {
        family: family.into(),
        src: format!(
            "data:font/ttf;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(font)
        ),
        weight: Some("100 900".into()),
    };
    let mine = |name: &str| name.starts_with("luna:themeface:");
    wear(
        FontStyle::Custom,
        Some("NoSuchFamily, themeface, monospace"),
        vec![face("ThemeFace"), face("Unused")],
    );
    let worn = drawn_in(&ctx, mine);
    let families = crate::theme::plugin_families(&ctx);
    native_theme::clear();
    let back = drawn_in(&ctx, |name| name == own);
    assert!(mine(&worn), "{worn}");
    // Plugin settings drawn earlier in this process bring MUI's font too.
    let has = |name: &str| families.iter().any(|f| f.eq_ignore_ascii_case(name));
    assert!(has("themeface"), "{families:?}");
    assert!(!has("unused"), "only the face the list names: {families:?}");
    assert_eq!(back, own);
}

/// The system's face, and an installed one by its name, wherever this
/// computer has them.
#[test]
fn a_theme_can_name_an_installed_font() {
    use super::css::{Family, Generic};
    let ctx = egui::Context::default();
    crate::theme::install(&ctx);
    let installed = |name: &str| crate::fonts::installed_faces(name).is_some();
    let list = [Family::Generic(Generic::SystemUi)];
    let system = super::pick_family(&list, &mut |name| installed(name));
    let has = |list: &str| super::list_installed(list, &[]);
    assert_eq!(has("system-ui"), Some(system.is_some()));
    assert_eq!(has("NoSuchFamily"), Some(false));
    let own = WebFont {
        family: "nosuchfamily".into(),
        ..WebFont::default()
    };
    let brought = super::list_installed("NoSuchFamily, monospace", &[own]);
    assert_eq!(brought, None, "the theme's own face is not looked for");
    let Some(system) = system else {
        return;
    };
    let wanted = |name: &str| {
        let lower = name.to_lowercase();
        lower.starts_with(&format!("luna:{}:", system.to_lowercase()))
    };
    wear(FontStyle::System, None, Vec::new());
    let by_kind = drawn_in(&ctx, wanted);
    native_theme::clear();
    drawn_in(&ctx, |name| !wanted(name));
    wear(FontStyle::Custom, Some(&system.to_lowercase()), Vec::new());
    let by_name = drawn_in(&ctx, wanted);
    native_theme::clear();
    assert!(wanted(&by_kind), "{by_kind}");
    assert!(wanted(&by_name), "{by_name}");
}
