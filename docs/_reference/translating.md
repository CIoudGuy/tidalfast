---
title: Translating Tidalfast
description: Bundled languages, editing .po catalogs, and previewing translations in demo mode.
nav_order: 6
---

Tidalfast follows your system language or lets you pick one under **Settings > Appearance > Language**. All catalogs are bundled `.po` files with zero online translation calls.

## Languages

| Language | Tag | Coverage |
| --- | --- | --- |
| English | `en` | Source |
| Chinese (Simplified & Traditional), Dutch, French, German, Italian, Japanese, Polish, Portuguese (BR & PT), Russian, Spanish, Swedish, Turkish, Ukrainian | `zh-Hans`, `zh-Hant`, `nl`, `fr`, `de-DE`, `it`, `ja`, `pl`, `pt-BR`, `pt-PT`, `ru`, `es`, `sv`, `tr`, `uk` | Complete |

Regional tags fall back to their closest catalog (for example `es-MX` -> `es`, `de-AT` -> `de-DE`, `zh-CN` -> `zh-Hans`).

## Edit and preview

1. Edit `assets/i18n/<tag>.po` (template: `assets/i18n/tidalfast.pot`) in Poedit or any text editor, keeping `msgid`, `msgctxt`, and `{placeholder}` tokens intact.
2. Preview without a TIDAL account in demo mode:

```sh
cargo run --features demo -- --demo --demo-language es
cargo run --features demo -- --demo --demo-language ja --demo-show light
```

## Validate catalogs

Normal Cargo builds need no gettext tools. To refresh the template (requires GNU gettext 1.0+ with Rust support) or check placeholders and completeness:

```sh
.github/scripts/update-translations.sh --check
cargo test --locked --test localization
```

Report wording issues or request new languages via the [translation issue template](https://github.com/CIoudGuy/tidalfast/issues/new?template=translation.yml).
