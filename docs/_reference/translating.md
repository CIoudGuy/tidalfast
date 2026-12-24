---
title: Translating Tidalfast
description: Available languages, editing .po files, and previewing translations in demo mode.
nav_order: 6
---

Tidalfast follows your system language automatically or lets you choose one under **Settings > Appearance > Language**. Translations are bundled `.po` files with zero online translation calls.

## Languages

| Language | Tag | Coverage |
| --- | --- | --- |
| English | `en` | Source |
| Spanish | `es` | Complete |
| Turkish | `tr` | Complete |
| Ukrainian | `uk` | Complete |
| German, Dutch, French, Italian, Japanese, Polish, Portuguese (BR & PT), Russian, Swedish, Chinese (Simplified & Traditional) | `de-DE`, `nl`, `fr`, `it`, `ja`, `pl`, `pt-BR`, `pt-PT`, `ru`, `sv`, `zh-Hans`, `zh-Hant` | Partial |

Untranslated phrases fall back cleanly to English. Regional tags map to their closest catalog (for example `es-MX` -> `es`, `de-AT` -> `de-DE`, `zh-CN` -> `zh-Hans`).

## Edit and preview

1. Open the language file under `assets/i18n/<tag>.po` (from template `assets/i18n/tidalfast.pot`) in Poedit or any text editor.
2. Edit `msgstr` values while keeping `msgid`, `msgctxt`, and placeholders (`{count}`, `{name}`, `{track}`, `{error}`) intact.
3. Preview without a TIDAL account using demo mode:

```sh
cargo run --features demo -- --demo --demo-language es
cargo run --features demo -- --demo --demo-language ja --demo-show light
```

## Validate catalogs

Normal builds require no gettext tools. To refresh the template or validate placeholders and syntax:

```sh
.github/scripts/update-translations.sh --check
cargo test --locked --test localization
```

To report wording issues or add a new language, open an issue using the [translation template](https://github.com/CIoudGuy/tidalfast/issues/new?template=translation.yml).
