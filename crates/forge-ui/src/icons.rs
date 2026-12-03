//! SVG icons (white strokes, tinted at paint time) and the logo.

use egui::{Color32, Image, Rect, Ui};

/// An embedded SVG. The extension in `uri` selects egui_extras' SVG loader.
#[derive(Clone, Copy, Debug)]
pub struct Icon {
    uri: &'static str,
    bytes: &'static [u8],
}

impl Icon {
    /// The embedded bytes (for tests and diagnostics).
    pub fn bytes(&self) -> &'static [u8] {
        self.bytes
    }

    /// The loader URI.
    pub fn uri(&self) -> &'static str {
        self.uri
    }

    /// Paint the icon into `rect`, multiplied by `tint`. Rasterised once per size by resvg.
    pub fn paint(&self, ui: &Ui, rect: Rect, tint: Color32) {
        Image::from_bytes(self.uri, self.bytes)
            .tint(tint)
            .paint_at(ui, rect);
    }
}

/// Code app icon.
pub const CODE: Icon = Icon {
    uri: "bytes://forge/icons/code.svg",
    bytes: include_bytes!("../assets/icons/code.svg"),
};
/// SEO app icon.
pub const SEO: Icon = Icon {
    uri: "bytes://forge/icons/seo.svg",
    bytes: include_bytes!("../assets/icons/seo.svg"),
};
/// Automations app icon.
pub const AUTOMATIONS: Icon = Icon {
    uri: "bytes://forge/icons/automations.svg",
    bytes: include_bytes!("../assets/icons/automations.svg"),
};
/// Small downward chevron.
pub const CHEVRON_DOWN: Icon = Icon {
    uri: "bytes://forge/icons/chevron-down.svg",
    bytes: include_bytes!("../assets/icons/chevron-down.svg"),
};
/// The title-bar logo: the flat ember anvil with two sparks, exactly as drawn in the canvas.
pub const LOGO: Icon = Icon {
    uri: "bytes://forge/logo-titlebar.svg",
    bytes: include_bytes!("../../../design/logo/forge-logo-titlebar.svg"),
};

macro_rules! activity_icon {
    ($(#[$doc:meta] $name:ident => $file:literal),* $(,)?) => {
        $(
            #[$doc]
            pub const $name: Icon = Icon {
                uri: concat!("bytes://forge/icons/", $file, ".svg"),
                bytes: include_bytes!(concat!("../assets/icons/", $file, ".svg")),
            };
        )*
    };
}

activity_icon! {
    /// Activity bar: Sessions (speech bubble).
    SESSIONS => "sessions",
    /// Activity bar: Explorer (file).
    EXPLORER => "explorer",
    /// Activity bar and title bar: Search (magnifier).
    SEARCH => "search",
    /// Activity bar: Source control (branch).
    BRANCH => "branch",
    /// Activity bar: Specs.
    SPECS => "specs",
    /// Activity bar: Planner (board columns).
    PLANNER => "planner",
    /// Activity bar: Artifacts.
    ARTIFACTS => "artifacts",
    /// Activity bar: Tests (flask).
    TESTS => "tests",
    /// Activity bar: Docs (book).
    DOCS => "docs",
    /// Activity bar: Evidence (file with magnifier).
    EVIDENCE => "evidence",
    /// Settings (gear).
    SETTINGS => "settings",
}
