# Forge — design system (for agents and workers)

Short entry point. Values live in `design/tokens.css`; Rust lives in `crates/forge-ui/src/theme.rs`; the human table is `docs/DESIGN.md` (do not edit its rows, `tests/ui.rs` parses them). The approved screens are `design/canvases/`.

## The rule
UI code uses **only** these tokens, through the Rust `Theme` (`theme.colors`, `theme.radii`, `theme.space`, `theme.sizes`, `theme.text`). No hex literal, pixel size or font name in a widget. The existing test `no_hardcoded_colours_outside_theme` enforces colours; `tokens_css_matches_theme` (M3 S3) enforces that `tokens.css` and `Theme::forge_dark()` agree. If a screen needs a value that is missing, add it to the theme and to `tokens.css` in the same change, and say so in the slice's report.

## Fonts (D21)
- UI: **Inter** — 400 regular, 500 medium (embedded from M3, D69), 600 semibold. Size comes from the text tokens, never inline.
- Code and terminal: **JetBrains Mono**, 13 px (`--text-mono`).
- Wordmark: Geist 600, only in the logo. Fonts are embedded (OFL); nothing is fetched.
- Italic is egui's synthetic slant; no italic file is shipped.

## Token groups (`design/tokens.css`)
| Group | CSS prefix | Rust | Notes |
|---|---|---|---|
| Colour | `--color-*` | `Theme.colors` | near-monochrome; colour is for state (`ok`, `warn`, `error`, `review`) and brand (`ember*`, `bone`) |
| Syntax | `--syntax-*` | `Theme.syntax` (M3) | code blocks and the editor only |
| Radius | `--radius-*` | `Theme.radii` | 6 chips, 8 inputs and buttons, 10 cards and popups, 12 composer |
| Spacing | `--space-*` | `Theme.space` | 2, 4, 6, 8, 10, 12, 14, 16, 18, 22 |
| Size | `--size-*` | `Theme.sizes` | title bar 40, status bar 24, button 28, side panels 250 and 430 |
| Type | `--text-*` | `Theme.text` | 13 base, 12.5 dense, 12 small, 11.5 meta, 14 session title, 18 page title |
| Font | `--font-*` | `FONT_*`, `font_regular/medium/semibold` | see above |

Tokens marked `NEW` in `tokens.css` are canvas values the Rust theme gained in M3.

## Behaviour of the look
- Dark by default (Forge Dark). Themes (Zed JSON) override tokens at runtime, so a widget must read the theme every frame and never cache a colour.
- Disabled controls use `text_disabled` and a tooltip naming the milestone that enables them.
- Popups: radius 10, `surface_2` fill, `border_strong` stroke, `shadow`.
- Buttons: primary = `primary_bg` on `primary_text`; others `surface_2` with `border_strong`; hover = `hover_strong`.
- Density: Compact (default) and Comfortable; spacing tokens scale, radii and font sizes do not.
- Icons: stroke icons, 1.6 px at 17–18 px.

## When a canvas and the code disagree
Ask the user. Do not pick one silently; the canvas is the approved look, but its one-off values (e.g. `#121213`, `#1C1C1E`) were folded into named tokens on purpose.
