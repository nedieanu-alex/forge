# Forge — design tokens (Forge Dark, the default theme)

Source of truth for the look is `design/canvases/`. These tokens are what those screens use. Themes (Zed JSON) override them at runtime; keep every colour going through the theme, never hard-coded in a widget.

## Colour
| Token | Value | Use |
|---|---|---|
| `bg` | `#0B0B0C` | window, editor |
| `panel` | `#0F0F10` | title bar, side panels, status bar |
| `surface` | `#141415` | inputs, cards |
| `surface-2` | `#151516` | buttons, card headers |
| `hover` | `#1A1A1C` | hover rows |
| `selected` | `#222224` | selected rows, active tabs |
| `border` | `#222224` | dividers |
| `border-strong` | `#2A2A2D` | inputs, cards, chips |
| `border-focus` | `#333336` | composer box |
| `text` | `#EDEDED` | primary text |
| `text-2` | `#C8C8CC` | secondary text |
| `text-muted` | `#9A9AA0` | labels, meta |
| `ok` | `#4ADE80` | running, passed |
| `warn` | `#FBBF24` | needs you, testing |
| `error` | `#F87171` | failed, deletions |
| `review` | `#A78BFA` | in review |
| `primary-btn` | bg `#EDEDED`, text `#0B0B0C` | main actions (Send, Apply, New session) |
| **brand** `ember` | `#FF5A1F` | logo, brand moments only (not general UI accents) |
| brand `ember-light` | `#FF8A3D` | logo gradient |
| brand `bone` | `#F5F2EC` | light-background brand surfaces |

The UI itself is near-monochrome; colour is reserved for state and the brand.

Extra tokens defined in `theme.rs` (M0), beyond the table above. They are a list, not a table, because `tests/ui.rs` reads every table row:
- `seg_bg` `#121213`: segmented-control background (approximate: one-off canvas value).
- `text_strong` `#FFFFFF`: active segment, hovered menu rows.
- `hover_strong` `#1C1C1E`: hover fill of buttons and menu rows (one-off canvas value).
- `text_disabled` `#6B6B72`: controls not built yet (not in the canvas; chosen for M0).
- `shadow` black at 50% alpha: popup drop shadow.

## Type
- UI: **Inter**, 13 px base (12–12.5 for dense lists, 11–11.5 for meta, 14 for session titles, 18 for page titles), weights 400/500/600. All three are embedded (500 since M3, D69). JetBrains Mono is also the fallback for the ▸/▾ glyphs Inter lacks.
- Code/terminal: **JetBrains Mono** 12.5–13 px, ligatures on.
- Wordmark: **Geist 600**, letter-spacing −4.5%.
- Ship fonts embedded (OFL), no network fetch.

## Shape and spacing
- Radii: 6 (chips, small buttons), 7–8 (inputs, buttons), 9–10 (cards), 12 (composer, big cards).
- Spacing scale: 2, 4, 6, 8, 10, 12, 14, 16, 18, 22.
- Title bar 40 px, activity bar 46 px wide, status bar 24 px, buttons 28 px, icon buttons 30 px.
- Density: Compact (default) and Comfortable.

## Icons
Stroke icons, 1.6 px at 17–18 px. File icons from the selected icon theme (built-in monochrome by default; Zed icon themes importable).

## Logo
`design/logo/`:
- `forge-logo.svg` — full colour (molten gradient, three sparks), 48 px and up.
- `forge-logo-small.svg` — two sparks, for 32 px and below.
- `forge-logo-mono.svg` — one colour (`currentColor`): title bar, light/coloured backgrounds.
- `forge.ico` (16–256) for Windows; `forge-*.png` 16–1024 for macOS `.icns` and the phone UI.
No outer glow, no tile behind it.
