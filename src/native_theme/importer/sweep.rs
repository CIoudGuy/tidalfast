//! Importer sweep: compiles every community theme in a folder and writes what
//! came out as JSON, to measure fidelity before and after an importer change.
//!
//! `NATIVE_THEME_SWEEP_DIR=<dir> NATIVE_THEME_SWEEP_OUT=<dir> cargo test --lib
//! native_theme::importer::sweep -- --ignored --nocapture`. Each theme is a
//! folder with `theme.css` and, for a colourway, its `base.css`. Beside
//! `importer.json` the output holds each theme's stylesheet as applied
//! (`css/<theme>.css`) and TIDAL's markup as the app mirrors it (`tree.html`,
//! `tree-now-playing.html`), so a browser can compute the same rules for
//! comparison.

use std::path::PathBuf;
use std::time::Instant;

use serde_json::{Value, json};

use egui::Color32;

use super::import_css;
use super::page::{now_playing_frame, page_frame};
use crate::luna::dom::HostTree;
use crate::luna::dom_anchors;
use crate::native_theme::paint::bake_canvas;
use crate::native_theme::resolve::{RegionKind, ResolvedTheme, resolve, resolve_variant};
use crate::native_theme::schema::{BackgroundSpec, ThemeVariant, format_hex_color};
use crate::ui::theme_layout::Floating;

/// The colours the app paints at the centres of a `cols` x `rows` grid.
fn grid(bg: &BackgroundSpec, fallback: Color32, cols: usize, rows: usize) -> Vec<String> {
    let img = bake_canvas(bg, fallback, 16.0 / 9.0);
    let [w, h] = img.size;
    (0..rows * cols)
        .map(|i| {
            let x = ((i % cols) as f32 + 0.5) / cols as f32 * w as f32;
            let y = ((i / cols) as f32 + 0.5) / rows as f32 * h as f32;
            format_hex_color(img.pixels[y as usize * w + x as usize])
        })
        .collect()
}

fn floating(f: Option<Floating>) -> Value {
    f.map_or(Value::Null, |f| {
        json!({
            "gaps": [f.gaps.left, f.gaps.top, f.gaps.right, f.gaps.bottom],
            "radius": [f.radius.nw, f.radius.ne, f.radius.se, f.radius.sw],
            "shadow": f.shadow != egui::Shadow::NONE,
        })
    })
}

fn borders(r: &ResolvedTheme) -> Value {
    let of = |k| r.border_of(k).map(|b| format_hex_color(b.color));
    json!({
        "sidebar": of(RegionKind::Sidebar),
        "player": of(RegionKind::PlayerBar),
        "queue": of(RegionKind::Queue),
        "menu": of(RegionKind::Menu),
        "card": of(RegionKind::Cards),
    })
}

fn words(r: &ResolvedTheme) -> Value {
    let on = |kind| {
        let ink = r.ink_of(kind);
        let p = ink.palette(&r.palette);
        json!({
            "shown": format_hex_color(ink.shown),
            "text": format_hex_color(p.text),
            "secondary": format_hex_color(p.secondary),
            "dim": format_hex_color(p.dim),
            "accent": format_hex_color(p.accent),
            "surface": format_hex_color(p.surface),
            "surface_hover": format_hex_color(p.surface_hover),
            "surface_active": format_hex_color(p.surface_active),
        })
    };
    json!({
        "sidebar": on(RegionKind::Sidebar),
        "player_bar": on(RegionKind::PlayerBar),
        "topbar": on(RegionKind::Topbar),
        "titlebar": on(RegionKind::Titlebar),
        "queue": on(RegionKind::Queue),
        "cards": on(RegionKind::Cards),
        "menu": on(RegionKind::Menu),
        "dialog": on(RegionKind::Dialog),
    })
}

fn resolved(r: &ResolvedTheme) -> Value {
    let p = &r.palette;
    let region = |k: RegionKind| {
        let g = r.region(k);
        json!({
            "fill": g.has_fill.then(|| format_hex_color(g.fill)),
            "blur": g.backdrop.as_ref().map(|b| b.blur),
            "brightness": g.backdrop.as_ref().map(|b| {
                b.rows
                    .iter()
                    .fold(1.0, |v, m| v * (m[0] + m[1] + m[2]) + m[3])
            }),
        })
    };
    json!({
        "dark": r.dark,
        "window": format_hex_color(p.window),
        "panel": format_hex_color(p.panel),
        "surface": format_hex_color(p.surface),
        "surface_hover": format_hex_color(p.surface_hover),
        "surface_active": format_hex_color(p.surface_active),
        "overlay": format_hex_color(p.overlay),
        "outline": format_hex_color(p.outline),
        "text": format_hex_color(p.text),
        "secondary": format_hex_color(p.secondary),
        "dim": format_hex_color(p.dim),
        "accent": format_hex_color(p.accent),
        "main_fill": format_hex_color(r.main_fill),
        "sidebar": region(RegionKind::Sidebar),
        "player_bar": region(RegionKind::PlayerBar),
        "topbar": region(RegionKind::Topbar),
        "titlebar": region(RegionKind::Titlebar),
        "queue": region(RegionKind::Queue),
        "cards": region(RegionKind::Cards),
        "menu": region(RegionKind::Menu),
        "dialog": region(RegionKind::Dialog),
        "canvas": grid(&r.background, p.window, 8, 5),
        "now_playing": r.override_now_playing_bg.then(|| {
            let bg = r.now_playing_bg.as_ref().unwrap_or(&r.background);
            grid(bg, p.window, 6, 4)
        }),
        "bar_floating": floating(r.player_bar_floating()),
        "sidebar_floating": floating(r.sidebar_floating()),
        "corners": [r.corners.card, r.corners.button, r.corners.panel, r.corners.popup],
        "button": r.button.map(|(f, i)| [format_hex_color(f), format_hex_color(i)]),
        "progress": r.progress.map(format_hex_color),
        "titles": r.titles,
        "borders": borders(r),
        "border": r.border.map(|b| json!([b.width, format_hex_color(b.color)])),
        "scrollbar": serde_json::to_value(r.scrollbar).unwrap(),
        "font": serde_json::to_value(r.font).unwrap(),
        "font_family": r.font_family,
        "on_accent": format_hex_color(p.on_accent),
        "words": words(r),
        "boxes": r.boxes,
    })
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('"', "&quot;")
}

/// The mirrored page as an HTML document: every element carries its anchor
/// key (`data-key`) and is placed at the box the app gives it.
fn tree_html(tree: &HostTree) -> String {
    const VOID: &[&str] = &["img", "input", "br", "hr", "use"];
    fn element(tree: &HostTree, i: usize, out: &mut String) {
        let n = &tree.nodes[i];
        out.push_str(&format!("<{} data-key=\"{}\"", n.tag, escape(&n.key)));
        for (k, v) in &n.attrs {
            out.push_str(&format!(" {k}=\"{}\"", escape(v)));
        }
        out.push('>');
        if VOID.contains(&n.tag.as_ref()) {
            return;
        }
        if let Some(t) = &n.text {
            out.push_str(&escape(t));
        }
        for (j, c) in tree.nodes.iter().enumerate() {
            if c.parent.as_deref() == Some(n.key.as_str()) {
                element(tree, j, out);
            }
        }
        out.push_str(&format!("</{}>", n.tag));
    }
    let mut body = String::new();
    for (i, n) in tree.nodes.iter().enumerate() {
        if n.parent.is_none() {
            element(tree, i, &mut body);
        }
    }
    format!("<div id=\"wimp\">{body}</div>")
}

#[test]
#[ignore]
fn theme_folder() {
    let dir = PathBuf::from(std::env::var_os("NATIVE_THEME_SWEEP_DIR").expect("a theme folder"));
    let out = PathBuf::from(std::env::var_os("NATIVE_THEME_SWEEP_OUT").expect("an output folder"));
    std::fs::create_dir_all(out.join("css")).unwrap();
    for (file, frame) in [
        ("tree.html", page_frame()),
        ("tree-now-playing.html", now_playing_frame()),
    ] {
        std::fs::write(out.join(file), tree_html(&dom_anchors::build(&frame))).unwrap();
    }
    let mut names: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| p.join("theme.css").is_file())
        .collect();
    names.sort();
    let mut report = serde_json::Map::new();
    let stock = |dark| resolve_variant("stock".into(), &ThemeVariant::default(), dark, 1);
    report.insert(
        "(none)".into(),
        json!({ "in_dark": resolved(&stock(true)), "in_light": resolved(&stock(false)) }),
    );
    for folder in names {
        let name = folder.file_name().unwrap().to_string_lossy().into_owned();
        let css = std::fs::read_to_string(folder.join("theme.css")).unwrap();
        let css = match std::fs::read_to_string(folder.join("base.css")) {
            Ok(base) => crate::luna::themes::with_base(&base, &css),
            Err(_) => css,
        };
        std::fs::write(out.join("css").join(format!("{name}.css")), &css).unwrap();
        let start = Instant::now();
        let (theme, import) = import_css(format!("luna:{name}"), String::new(), None, None, &css);
        let ms = start.elapsed().as_secs_f64() * 1000.0;
        report.insert(
            name.clone(),
            json!({
                "bytes": css.len(),
                "ms": ms,
                "warnings": import.warnings,
                "theme": serde_json::to_value(&theme).unwrap(),
                "in_dark": resolve(&theme, true, 1).as_ref().map(resolved),
                "in_light": resolve(&theme, false, 1).as_ref().map(resolved),
            }),
        );
        eprintln!("{ms:>7.1} ms  {:?}  {name}", theme.mode);
    }
    assert!(!report.is_empty(), "no theme folders in {}", dir.display());
    std::fs::write(
        out.join("importer.json"),
        serde_json::to_string_pretty(&report).unwrap(),
    )
    .unwrap();
}
