//! Stylesheets written to break the importer. A theme comes from a stranger, so
//! none may crash the app, hang it or eat its memory, and what is sound in the
//! same file still counts.

use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

use serde_json::Value;

use super::import_css;

/// The compiled theme as saved, made on a stack as small as the window's.
#[track_caller]
fn saved(css: String) -> Value {
    let (done, wait) = mpsc::channel();
    std::thread::Builder::new()
        .stack_size(1 << 20)
        .spawn(move || {
            let (theme, _) = import_css("t".into(), "T".into(), None, None, &css);
            let _ = done.send(serde_json::to_value(&theme).unwrap());
        })
        .unwrap();
    match wait.recv_timeout(Duration::from_secs(30)) {
        Ok(v) => v,
        Err(RecvTimeoutError::Timeout) => panic!("the import hangs"),
        Err(RecvTimeoutError::Disconnected) => panic!("the import crashes"),
    }
}

#[track_caller]
fn sidebar_is(css: &str, want: &str) {
    let t = saved(format!("body, #main {{ background: #101010; }}\n{css}"));
    let fill = &t["dark"]["regions"]["sidebar"]["fill"];
    assert_eq!(fill, want, "{}", &css[..css.len().min(60)]);
}

/// Imports `css` and checks that a plain rule after it is still read.
#[track_caller]
fn keeps_the_rest(css: &str) {
    sidebar_is(
        &format!("{css}\n#sidebar {{ background: #203040; }}"),
        "#203040",
    );
}

/// The same for a rule before `css`, which has more rules than are read.
#[track_caller]
fn keeps_what_went_before(css: &str) {
    sidebar_is(
        &format!("#sidebar {{ background: #203040; }}\n{css}"),
        "#203040",
    );
}

fn many(n: usize, one: impl Fn(usize) -> String) -> String {
    (0..n).map(one).collect()
}

#[test]
fn deeply_nested_selectors_are_refused() {
    for open in [":not(", ":has(", ":is(", ":where("] {
        let (open, close) = (open.repeat(10_000), ")".repeat(10_000));
        keeps_the_rest(&format!("{open}a{close} {{ color: red; }}"));
    }
}

#[test]
fn deeply_nested_conditions_are_refused() {
    for rule in ["@media", "@supports", "@container"] {
        for (open, close) in [("(", ")"), ("not (", ")"), ("not ", "")] {
            let (open, close) = (open.repeat(10_000), close.repeat(10_000));
            keeps_the_rest(&format!(
                "{rule} {open}(min-width: 1px){close} {{ a {{ color: red; }} }}"
            ));
        }
    }
}

#[test]
fn a_container_can_have_a_name_in_any_script() {
    sidebar_is(
        "@container a\u{a0}b (min-width: 1px) { #sidebar { background: #203040; } }",
        "#203040",
    );
}

#[test]
fn nth_child_takes_the_largest_numbers() {
    for n in [
        "-n-2147483647",
        "n-2147483648",
        "2147483647n+2147483647",
        "-1n+2147483647",
    ] {
        keeps_the_rest(&format!(":nth-child({n}) {{ --a: red; }}"));
    }
}

#[test]
fn a_selector_that_fails_does_not_try_every_way_up_the_page() {
    let stars = " *".repeat(9);
    keeps_the_rest(&many(300, |i| {
        format!("nosuch{stars}:not(.c{i}) {{ color: red; }}")
    }));
    let has = "*:has(".repeat(12);
    let close = ")".repeat(12);
    keeps_the_rest(&format!("{has}nosuch{close} {{ color: red; }}"));
    let (open, close) = (":is(".repeat(9), " *)".repeat(9));
    keeps_what_went_before(&many(300, |i| {
        format!("{open}nosuch{close}:not(.c{i}) {{ color: red; }}")
    }));
}

#[test]
fn a_guess_at_an_unknown_selector_does_not_try_every_mix() {
    for n in [12, 2000] {
        let any = ":is(.a, .b, .c, .d, .e)".repeat(n);
        keeps_the_rest(&format!("#nosuch{any} {{ color: red; }}"));
    }
}

#[test]
fn variables_that_ask_for_each_other_have_no_value() {
    sidebar_is(
        ":root {
            --a: var(--b, 1) var(--b, 1) var(--b, 1) var(--b);
            --b: var(--a, 1) var(--a, 1) var(--a, 1) var(--a);
            --c: var(--a, #203040);
        }
        #sidebar { background: var(--c); }",
        "#203040",
    );
}

#[test]
fn a_long_chain_of_variables_reaches_its_end() {
    let chain = many(40, |i| format!("--a{i}: var(--a{});", i + 1));
    sidebar_is(
        &format!(":root {{ {chain} --a40: #203040; }} #sidebar {{ background: var(--a0); }}"),
        "#203040",
    );
    // One without a sane end is left alone, however deep in fallbacks each
    // step of it is.
    let chain = many(5000, |i| {
        format!("--a{i}: var(--a{0}, x) var(--a{0}, x);", i + 1)
    });
    keeps_the_rest(&format!(
        ":root {{ {chain} }} #main {{ color: var(--a0); }}"
    ));
    let (open, close) = ("var(--x, ".repeat(30), ")".repeat(30));
    let chain = many(5000, |i| format!("--a{i}: {open}var(--a{}){close};", i + 1));
    keeps_the_rest(&format!(
        ":root {{ {chain} }} #main {{ color: var(--a0); }}"
    ));
}

#[test]
fn fallbacks_in_fallbacks_end() {
    let (open, close) = ("var(--x, ".repeat(10_000), ")".repeat(10_000));
    keeps_the_rest(&format!(
        "#footerPlayer {{ background: {open}red{close}; }}"
    ));
}

#[test]
fn variables_that_double_do_not_fill_the_memory() {
    let doubling = many(60, |i| format!("--a{i}: var(--a{0}) var(--a{0});", i + 1));
    keeps_the_rest(&format!(
        "* {{ {doubling} --a60: 0123456789; background: var(--a0); color: var(--a50); }}"
    ));
}

#[test]
fn a_long_variable_is_not_read_for_every_name() {
    let long = "a ".repeat(500_000);
    keeps_the_rest(&format!(
        ":root {{ --long: {long}; {} }}",
        many(5000, |i| format!("--accent-{i}: var(--long);"))
    ));
    let uses = "var(--long), ".repeat(20_000);
    keeps_the_rest(&format!(
        ":root {{ --long: {long}; }} #main {{ background-image: {uses} none; }}
         .nosuch_player_ {{ background-image: {uses} none; }}"
    ));
    keeps_the_rest(&format!("* {{ background: {long}; }}"));
}

#[test]
fn a_picture_kept_in_a_variable_shows() {
    let pic = "A".repeat(400_000);
    let t = saved(format!(
        ":root {{ --pic: url(\"data:image/png;base64,{pic}\"); }}
         body {{ background: #101010; }}
         #main {{ background-image: var(--pic); }}"
    ));
    let shown = t["dark"]["background"].to_string();
    assert!(shown.contains(&pic), "{}", &shown[..shown.len().min(120)]);
}

#[test]
fn a_gradient_of_many_stops_keeps_its_ends() {
    let grey = many(60, |i| format!(", rgb({0} {0} {0})", i * 4));
    let oklch = many(9, |i| format!(", oklch({}% 0 0)", 10 + i * 10));
    for stops in [grey, oklch] {
        let t = saved(format!(
            "body, #main {{ background: linear-gradient(90deg{stops}); }}"
        ));
        let bg = [&t["dark"], &t["light"]]
            .map(|v| v["background"]["value"]["stops"].clone())
            .into_iter()
            .find_map(|s| s.as_array().cloned())
            .unwrap_or_default();
        let ends = (bg.first(), bg.last());
        assert!(
            ends.0.is_some_and(|a| a[1] != ends.1.unwrap()[1]),
            "{ends:?} of {t}"
        );
    }
}

#[test]
fn a_gradient_of_endless_stops_is_read_soon() {
    for kind in ["linear", "radial", "conic", "repeating-linear"] {
        let stops = many(200_000, |i| format!(", #{:06x}", i * 7));
        keeps_the_rest(&format!(
            "#main {{ background-image: {kind}-gradient(#000{stops}); }}"
        ));
    }
}

#[test]
fn a_flood_of_rules_is_read_soon() {
    keeps_what_went_before(&"* { color: #aabbcc; }\n".repeat(100_000));
    keeps_what_went_before(&format!("{}* {{ color: red; }}", "*,".repeat(100_000)));
    keeps_what_went_before(&many(20_000, |i| {
        format!("* {{ --a{i}: 1; background: var(--a{i}, red); }}\n")
    }));
}

#[test]
fn a_flood_of_layers_is_read_soon() {
    keeps_the_rest(&many(100_000, |i| {
        format!("@layer l{i} {{ x {{ top: 0; }} }}\n")
    }));
    let names = many(300_000, |i| format!("n{i},"));
    keeps_the_rest(&format!("@layer {names} z;"));
    let long = "a".repeat(100_000);
    keeps_the_rest(&format!(
        "@layer {long} {{ @layer {} z; }}",
        &names[..60_000]
    ));
}

#[test]
fn rules_in_rules_do_not_multiply_their_selectors() {
    let amp = "&".repeat(12);
    let (open, close) = (format!("{amp} {{ ").repeat(8), "}".repeat(8));
    keeps_the_rest(&format!(".aaaaaaaa {{ {open} color: red; {close} }}"));
    let long = "a".repeat(200_000);
    keeps_the_rest(&format!(".{long} {{ {} }}", "b { top: 0; }".repeat(20_000)));
}

#[test]
fn a_flood_of_stray_braces_is_read_once() {
    let braces = "}".repeat(300_000);
    keeps_the_rest(&format!("@layer a,{braces} b {{ top: 0; }}"));
    let (gap, ends) = (" ".repeat(300_000), ";".repeat(300_000));
    keeps_the_rest(&format!("{gap}{ends} b {{ top: 0; }}"));
}

#[test]
fn mixes_of_the_words_colour_do_not_grow_down_the_page() {
    let mix = (0..6).fold("currentcolor".to_string(), |mix, _| {
        format!("color-mix(in srgb, {mix}, currentcolor)")
    });
    keeps_the_rest(&format!("* {{ color: {mix}; border-color: {mix}; }}"));
}

#[test]
fn a_long_condition_is_not_asked_for_every_rule() {
    let cond = " and (min-width: 1px)".repeat(20_000);
    let rules = "b { top: 0; }".repeat(20_000);
    keeps_the_rest(&format!("@container (min-width: 1px){cond} {{ {rules} }}"));
}

#[test]
fn a_flood_of_animations_and_fonts_is_read_soon() {
    let names = many(150_000, |i| format!("--a{i}: 1;"));
    keeps_the_rest(&format!("@keyframes k {{ 0% {{ {names} }} }}"));
    keeps_the_rest(&many(40_000, |i| {
        format!("@keyframes k{i} {{ 0% {{ --a{i}: 1; }} }} .c{i} {{ color: var(--b{i}); }}")
    }));
    keeps_the_rest(&many(40_000, |i| {
        format!(
            "@font-face {{ font-family: zz{i}q; src: url(a.woff2); }} .c{i} {{ font-family: yy{i}; }}"
        )
    }));
}

#[test]
fn deeply_nested_functions_in_a_value_are_refused() {
    for f in [
        "calc(",
        "min(",
        "rgb(from ",
        "color-mix(in srgb, ",
        "light-dark(",
    ] {
        for prop in ["background", "border-radius", "border", "opacity", "color"] {
            let (open, close) = (f.repeat(10_000), ")".repeat(10_000));
            keeps_the_rest(&format!("#footerPlayer {{ {prop}: {open}red{close}; }}"));
        }
    }
}

#[test]
fn a_layer_wins_over_the_layers_inside_it() {
    // TIDAL's own rules are in no layer, so only a variable can tell.
    sidebar_is(
        "@layer a.b {
            :root { --bar: #203040; }
            @layer c { :root { --bar: #400000; } }
        }
        #sidebar { background: var(--bar); }",
        "#203040",
    );
    sidebar_is(
        "@layer a { @layer b { @layer c, d; } }
         @layer a.b.d { :root { --bar: #203040; } }
         @layer a.b.c { :root { --bar: #400000; } }
         #sidebar { background: var(--bar); }",
        "#203040",
    );
}

#[test]
fn quoted_and_escaped_parens_cannot_bypass_selector_depth_limit() {
    let close = ")".repeat(4000);
    let quoted = format!("{}a{close}", ":is([a=\")\"]".repeat(4000));
    keeps_the_rest(&format!("{quoted} {{ color: red; }}"));

    let escaped = format!("{}a{close}", ":is(.a\\)".repeat(4000));
    keeps_the_rest(&format!("{escaped} {{ color: red; }}"));
}

#[test]
fn sequential_is_pseudo_classes_do_not_overflow_stack() {
    let seq = ":is(a)".repeat(1500);
    keeps_the_rest(&format!("#nosuch{seq} {{ color: red; }}"));
}

#[test]
fn escaped_nested_has_is_rejected() {
    assert!(super::selector::parse(r#"*:has(*:h\61s(a))"#).is_none());
    assert!(super::selector::parse(r#"*:has(:not(*:h\61s(a)))"#).is_none());
    assert!(super::selector::parse(r#"*:has(:H\41S(a))"#).is_none());
    keeps_the_rest(r#"*:has(*:h\61s(*:h\61s(a))) { color: red; }"#);
}

#[test]
fn chained_root_var_amplification_is_bounded_by_short_cap_and_pass_budget() {
    let big = "a".repeat(16_000);
    let mid = "var(--s)".repeat(300);
    let accents = many(256, |i| format!("--accent-{i}: var(--m);"));
    keeps_the_rest(&format!(":root {{ --s: {big}; --m: {mid}; {accents} }}"));
}
