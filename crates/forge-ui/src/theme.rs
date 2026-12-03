//! Forge Dark design tokens (`docs/DESIGN.md`) and their mapping onto egui.
//!
//! This is the only file allowed to build a `Color32` from numbers.

use egui::{
    Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke, TextStyle,
};

const fn hex(rgb: u32) -> Color32 {
    Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

/// Colour tokens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Colors {
    pub bg: Color32,
    pub panel: Color32,
    pub surface: Color32,
    pub surface_2: Color32,
    pub hover: Color32,
    pub selected: Color32,
    pub border: Color32,
    pub border_strong: Color32,
    pub border_focus: Color32,
    pub text: Color32,
    pub text_2: Color32,
    pub text_muted: Color32,
    pub ok: Color32,
    pub warn: Color32,
    pub error: Color32,
    pub review: Color32,
    pub primary_bg: Color32,
    pub primary_text: Color32,
    pub ember: Color32,
    pub ember_light: Color32,
    pub bone: Color32,
    /// Segmented-control background; a one-off canvas value (approximate).
    pub seg_bg: Color32,
    /// Pure white, used by the canvas for the active segment and hovered menu rows.
    pub text_strong: Color32,
    /// Hover fill of buttons and menu rows (canvas one-off, a step above `hover`).
    pub hover_strong: Color32,
    /// Text of controls that are not built yet (approximate; not in the canvas).
    pub text_disabled: Color32,
    /// Drop shadow colour of popups.
    pub shadow: Color32,
    /// Dot of an idle session in the Earlier list.
    pub dot_idle: Color32,
    /// Claude's engine dot in the composer engine chip.
    pub engine_claude: Color32,
    /// Collapsed thinking lines in a transcript.
    pub thinking: Color32,
    /// Current editor line fill (white at 5% alpha).
    pub line_highlight: Color32,
    /// Editor line-number colour.
    pub line_number: Color32,
    /// LIVE badge background in the agent browser.
    pub live_bg: Color32,
    /// LIVE badge text in the agent browser.
    pub live_text: Color32,
    /// Blue-grey informational step dot in the agent browser.
    pub step_info: Color32,
}

impl Colors {
    /// User-message bubble fill. The canvas uses the strong hover token for it.
    pub fn user_bubble(&self) -> Color32 {
        self.hover_strong
    }

    /// Transcript card fill. The canvas uses the segmented-control token for it.
    pub fn card_bg(&self) -> Color32 {
        self.seg_bg
    }
}

/// ANSI terminal palette. The terminal renderer uses these instead of literal colours.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AnsiColors {
    pub black: Color32,
    pub red: Color32,
    pub green: Color32,
    pub yellow: Color32,
    pub blue: Color32,
    pub magenta: Color32,
    pub cyan: Color32,
    pub white: Color32,
    pub bright_black: Color32,
    pub bright_red: Color32,
    pub bright_green: Color32,
    pub bright_yellow: Color32,
    pub bright_blue: Color32,
    pub bright_magenta: Color32,
    pub bright_cyan: Color32,
    pub bright_white: Color32,
}

/// Syntax highlighting colours (code blocks and, later, the editor).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SyntaxColors {
    pub keyword: Color32,
    pub string: Color32,
    pub function: Color32,
    pub text: Color32,
    pub comment: Color32,
    pub number: Color32,
}

/// Corner radii in points.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Radii {
    pub r6: u8,
    pub r7: u8,
    pub r8: u8,
    pub r9: u8,
    pub r10: u8,
    pub r12: u8,
}

/// Spacing scale in points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spacing {
    pub s2: f32,
    pub s4: f32,
    pub s6: f32,
    pub s8: f32,
    pub s10: f32,
    pub s12: f32,
    pub s14: f32,
    pub s16: f32,
    pub s18: f32,
    pub s22: f32,
}

/// Fixed component sizes in points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sizes {
    pub title_bar: f32,
    pub activity_bar: f32,
    pub status_bar: f32,
    pub button: f32,
    pub icon_button: f32,
    /// Small painted glyph-sized icon inside sidebar controls.
    pub icon_small: f32,
    /// Click target for one sidebar row action.
    pub sidebar_action: f32,
    /// Expansion triangle in the Explorer tree.
    pub tree_expander: f32,
    pub sidebar: f32,
    pub right_panel: f32,
    pub composer_max_width: f32,
    /// Transcript centre column.
    pub transcript_max_width: f32,
    /// User-message bubble maximum width.
    pub bubble_max_width: f32,
    pub title_btn_w: f32,
    pub ring: f32,
    pub send_btn: f32,
    pub small_btn: f32,
    /// Agents-running chip dot.
    pub chip_dot_small: f32,
    /// Session status dot.
    pub chip_dot: f32,
    /// Engine dot in composer chips.
    pub chip_dot_large: f32,
    /// IDE Explorer width.
    pub explorer: f32,
    /// IDE right panel width.
    pub ide_right_panel: f32,
    /// Editor tab bar height.
    pub tab_bar: f32,
    /// Editor breadcrumb strip height.
    pub breadcrumb: f32,
    /// IDE bottom panel height.
    pub bottom_panel: f32,
    /// Editor change-gutter lane width.
    pub gutter: f32,
    /// Editor line-number column width.
    pub line_number_col: f32,
    /// Agent-browser right panel width.
    pub browser_panel: f32,
    /// Agent-browser bottom developer panel height.
    pub browser_devtools: f32,
    /// Agent-browser steer/sign-in panel height.
    pub browser_steer: f32,
    /// Agent-browser LIVE badge height.
    pub browser_badge: f32,
    /// Agent-browser address field height.
    pub browser_address: f32,
}

/// Type sizes in points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextSizes {
    pub base: f32,
    pub dense: f32,
    pub small: f32,
    pub meta: f32,
    pub session_title: f32,
    pub page_title: f32,
    pub mono: f32,
    /// Smallest UI text (menu headers and hints).
    pub micro: f32,
    /// Line height as a multiple of the font size (canvas: 1.45).
    pub line: f32,
    /// Chip text (same size as metadata, named for the component).
    pub chip: f32,
    /// Small chip text, for role chips in the Heads panel.
    pub chip_small: f32,
    /// Editor text size.
    pub editor: f32,
    /// Editor line height in points.
    pub editor_line: f32,
    /// Terminal text size.
    pub terminal: f32,
    /// Terminal line height in points.
    pub terminal_line: f32,
}

/// All tokens of one theme.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Theme {
    pub colors: Colors,
    pub syntax: SyntaxColors,
    pub ansi: AnsiColors,
    pub radii: Radii,
    pub space: Spacing,
    pub sizes: Sizes,
    pub text: TextSizes,
}

/// Font family name for Inter Medium (500).
pub const FONT_MEDIUM: &str = "Inter-Medium";
/// Font family name for Inter SemiBold (600).
pub const FONT_SEMIBOLD: &str = "Inter-SemiBold";

/// Inter Regular (400) at `size` points.
pub fn font_regular(size: f32) -> FontId {
    FontId::proportional(size)
}

/// Inter Medium (500) at `size` points.
pub fn font_medium(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(FONT_MEDIUM.into()))
}

/// Inter SemiBold (600) at `size` points.
pub fn font_semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(FONT_SEMIBOLD.into()))
}

impl Theme {
    /// Resolve a terminal cell colour. Indexed and true-colour escape sequences are dynamic
    /// terminal data, so their numeric conversion belongs with the theme's colour constructors.
    pub fn terminal_color(
        &self,
        color: Option<forge_term::TermColor>,
        foreground: bool,
        dim: bool,
    ) -> Color32 {
        let color = match color.unwrap_or(if foreground {
            forge_term::TermColor::DefaultForeground
        } else {
            forge_term::TermColor::DefaultBackground
        }) {
            forge_term::TermColor::DefaultForeground => self.colors.text_2,
            forge_term::TermColor::DefaultBackground => self.colors.bg,
            forge_term::TermColor::Ansi(index) => self.terminal_ansi(index),
            forge_term::TermColor::Indexed(index) => self.terminal_indexed(index),
            forge_term::TermColor::Rgb([r, g, b]) => Color32::from_rgb(r, g, b),
        };
        if dim {
            Color32::from_rgb(
                (f32::from(color.r()) * 0.65) as u8,
                (f32::from(color.g()) * 0.65) as u8,
                (f32::from(color.b()) * 0.65) as u8,
            )
        } else {
            color
        }
    }

    /// One fixed ANSI palette entry.
    pub fn terminal_ansi(&self, index: u8) -> Color32 {
        let ansi = self.ansi;
        match index {
            0 => ansi.black,
            1 => ansi.red,
            2 => ansi.green,
            3 => ansi.yellow,
            4 => ansi.blue,
            5 => ansi.magenta,
            6 => ansi.cyan,
            7 => ansi.white,
            8 => ansi.bright_black,
            9 => ansi.bright_red,
            10 => ansi.bright_green,
            11 => ansi.bright_yellow,
            12 => ansi.bright_blue,
            13 => ansi.bright_magenta,
            14 => ansi.bright_cyan,
            _ => ansi.bright_white,
        }
    }

    /// The xterm 256-colour cube and greyscale ramp. Entries below sixteen use the theme palette.
    pub fn terminal_indexed(&self, index: u8) -> Color32 {
        if index < 16 {
            return self.terminal_ansi(index);
        }
        if index >= 232 {
            let level = 8u8.saturating_add((index - 232).saturating_mul(10));
            return Color32::from_rgb(level, level, level);
        }
        let index = index - 16;
        let levels = [0, 95, 135, 175, 215, 255];
        let r = levels[(index / 36) as usize % 6];
        let g = levels[((index / 6) % 6) as usize];
        let b = levels[(index % 6) as usize];
        Color32::from_rgb(r, g, b)
    }

    /// The default theme, Forge Dark.
    pub fn forge_dark() -> Self {
        Self {
            colors: Colors {
                bg: hex(0x0B0B0C),
                panel: hex(0x0F0F10),
                surface: hex(0x141415),
                surface_2: hex(0x151516),
                hover: hex(0x1A1A1C),
                selected: hex(0x222224),
                border: hex(0x222224),
                border_strong: hex(0x2A2A2D),
                border_focus: hex(0x333336),
                text: hex(0xEDEDED),
                text_2: hex(0xC8C8CC),
                text_muted: hex(0x9A9AA0),
                ok: hex(0x4ADE80),
                warn: hex(0xFBBF24),
                error: hex(0xF87171),
                review: hex(0xA78BFA),
                primary_bg: hex(0xEDEDED),
                primary_text: hex(0x0B0B0C),
                ember: hex(0xFF5A1F),
                ember_light: hex(0xFF8A3D),
                bone: hex(0xF5F2EC),
                seg_bg: hex(0x121213),
                text_strong: hex(0xFFFFFF),
                hover_strong: hex(0x1C1C1E),
                text_disabled: hex(0x6B6B72),
                shadow: Color32::from_black_alpha(128),
                dot_idle: hex(0x3F3F46),
                engine_claude: hex(0xE8875B),
                thinking: hex(0x8E8E95),
                line_highlight: Color32::from_white_alpha(13),
                line_number: hex(0x55555A),
                live_bg: hex(0x3A1C1C),
                live_text: hex(0xFFB4AC),
                step_info: hex(0xA1A1AA),
            },
            ansi: AnsiColors {
                black: hex(0x0B0B0C),
                red: hex(0xF87171),
                green: hex(0x4ADE80),
                yellow: hex(0xFBBF24),
                blue: hex(0x8CAAE8),
                magenta: hex(0xC4A7E7),
                cyan: hex(0x9CCFD8),
                white: hex(0xC8C8CC),
                bright_black: hex(0x6B6B72),
                bright_red: hex(0xFCA5A5),
                bright_green: hex(0x86EFAC),
                bright_yellow: hex(0xFDE68A),
                bright_blue: hex(0xB4C7F8),
                bright_magenta: hex(0xD8B4FE),
                bright_cyan: hex(0xBAE6FD),
                bright_white: hex(0xEDEDED),
            },
            syntax: SyntaxColors {
                keyword: hex(0xC4A7E7),
                string: hex(0x9CCFD8),
                function: hex(0xEBBCBA),
                text: hex(0xE0DEF4),
                comment: hex(0x6E6A86),
                number: hex(0xF6C177),
            },
            radii: Radii {
                r6: 6,
                r7: 7,
                r8: 8,
                r9: 9,
                r10: 10,
                r12: 12,
            },
            space: Spacing {
                s2: 2.0,
                s4: 4.0,
                s6: 6.0,
                s8: 8.0,
                s10: 10.0,
                s12: 12.0,
                s14: 14.0,
                s16: 16.0,
                s18: 18.0,
                s22: 22.0,
            },
            sizes: Sizes {
                title_bar: 40.0,
                activity_bar: 46.0,
                status_bar: 24.0,
                button: 28.0,
                icon_button: 30.0,
                icon_small: 12.0,
                sidebar_action: 18.0,
                tree_expander: 7.0,
                sidebar: 250.0,
                right_panel: 430.0,
                composer_max_width: 700.0,
                transcript_max_width: 700.0,
                bubble_max_width: 470.0,
                title_btn_w: 46.0,
                ring: 20.0,
                send_btn: 28.0,
                small_btn: 26.0,
                chip_dot_small: 6.0,
                chip_dot: 7.0,
                chip_dot_large: 8.0,
                explorer: 230.0,
                ide_right_panel: 380.0,
                tab_bar: 34.0,
                breadcrumb: 26.0,
                bottom_panel: 190.0,
                gutter: 3.0,
                line_number_col: 48.0,
                browser_panel: 330.0,
                browser_devtools: 120.0,
                browser_steer: 154.0,
                browser_badge: 22.0,
                browser_address: 32.0,
            },
            text: TextSizes {
                base: 13.0,
                dense: 12.5,
                small: 12.0,
                meta: 11.5,
                session_title: 14.0,
                page_title: 18.0,
                mono: 13.0,
                micro: 11.0,
                line: 1.45,
                chip: 11.5,
                chip_small: 10.5,
                editor: 12.5,
                editor_line: 20.0,
                terminal: 12.0,
                terminal_line: 19.0,
            },
        }
    }

    /// Install the embedded fonts (no egui default fonts are compiled in).
    pub fn install_fonts(ctx: &egui::Context) {
        let mut fonts = FontDefinitions::empty();
        let faces: [(&str, &'static [u8]); 4] = [
            ("Inter", include_bytes!("../assets/fonts/Inter-Regular.ttf")),
            (
                FONT_MEDIUM,
                include_bytes!("../assets/fonts/Inter-Medium.ttf"),
            ),
            (
                FONT_SEMIBOLD,
                include_bytes!("../assets/fonts/Inter-SemiBold.ttf"),
            ),
            (
                "JetBrainsMono",
                include_bytes!("../assets/fonts/JetBrainsMono-Regular.ttf"),
            ),
        ];
        for (name, bytes) in faces {
            fonts.font_data.insert(
                name.to_owned(),
                std::sync::Arc::new(FontData::from_static(bytes)),
            );
        }
        fonts.families.insert(
            FontFamily::Proportional,
            vec!["Inter".to_owned(), "JetBrainsMono".to_owned()],
        );
        fonts.families.insert(
            FontFamily::Monospace,
            vec!["JetBrainsMono".to_owned(), "Inter".to_owned()],
        );
        fonts.families.insert(
            FontFamily::Name(FONT_MEDIUM.into()),
            vec![
                FONT_MEDIUM.to_owned(),
                "Inter".to_owned(),
                "JetBrainsMono".to_owned(),
            ],
        );
        fonts.families.insert(
            FontFamily::Name(FONT_SEMIBOLD.into()),
            vec![
                FONT_SEMIBOLD.to_owned(),
                "Inter".to_owned(),
                "JetBrainsMono".to_owned(),
            ],
        );
        ctx.set_fonts(fonts);
    }

    /// Map the tokens onto egui's visuals and text styles.
    pub fn apply(&self, ctx: &egui::Context) {
        let c = &self.colors;
        let mut v = egui::Visuals::dark();
        v.panel_fill = c.bg;
        v.window_fill = c.surface_2;
        v.window_stroke = Stroke::new(1.0, c.border_strong);
        v.window_corner_radius = CornerRadius::same(self.radii.r10);
        v.extreme_bg_color = c.surface;
        v.faint_bg_color = c.surface;
        v.hyperlink_color = c.text;
        v.selection.bg_fill = c.selected;
        v.selection.stroke = Stroke::new(1.0, c.border_focus);
        let r = CornerRadius::same(self.radii.r8);
        v.widgets.noninteractive.bg_fill = c.panel;
        v.widgets.noninteractive.weak_bg_fill = c.panel;
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, c.border);
        v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, c.text);
        v.widgets.inactive.bg_fill = c.surface_2;
        v.widgets.inactive.weak_bg_fill = c.surface_2;
        v.widgets.inactive.bg_stroke = Stroke::new(1.0, c.border_strong);
        v.widgets.inactive.fg_stroke = Stroke::new(1.0, c.text);
        v.widgets.hovered.bg_fill = c.hover;
        v.widgets.hovered.weak_bg_fill = c.hover;
        v.widgets.hovered.bg_stroke = Stroke::new(1.0, c.border_strong);
        v.widgets.hovered.fg_stroke = Stroke::new(1.0, c.text);
        v.widgets.active.bg_fill = c.selected;
        v.widgets.active.weak_bg_fill = c.selected;
        v.widgets.active.bg_stroke = Stroke::new(1.0, c.border_focus);
        v.widgets.active.fg_stroke = Stroke::new(1.0, c.text);
        v.widgets.open = v.widgets.active;
        for w in [
            &mut v.widgets.noninteractive,
            &mut v.widgets.inactive,
            &mut v.widgets.hovered,
            &mut v.widgets.active,
            &mut v.widgets.open,
        ] {
            w.corner_radius = r;
        }
        ctx.set_theme(egui::Theme::Dark);
        ctx.set_visuals_of(egui::Theme::Dark, v);

        let t = self.text;
        ctx.global_style_mut(|s| {
            s.text_styles = [
                (TextStyle::Small, FontId::proportional(t.meta)),
                (TextStyle::Body, FontId::proportional(t.base)),
                (TextStyle::Button, FontId::proportional(t.base)),
                (TextStyle::Heading, FontId::proportional(t.page_title)),
                (TextStyle::Monospace, FontId::monospace(t.mono)),
            ]
            .into();
        });
    }
}
