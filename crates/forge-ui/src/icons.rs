//! SVG icons (white strokes, tinted at paint time) and the logo.

use egui::{Color32, Image, Rect, Ui};

/// An embedded SVG. The extension in `uri` selects egui_extras' SVG loader.
#[derive(Clone, Copy, Debug)]
pub struct Icon {
    uri: &'static str,
    bytes: &'static [u8],
}

impl Icon {
    pub fn bytes(&self) -> &'static [u8] {
        self.bytes
    }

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

pub const CODE: Icon = Icon {
    uri: "bytes://forge/icons/code.svg",
    bytes: include_bytes!("../assets/icons/code.svg"),
};
pub const SEO: Icon = Icon {
    uri: "bytes://forge/icons/seo.svg",
    bytes: include_bytes!("../assets/icons/seo.svg"),
};
pub const AUTOMATIONS: Icon = Icon {
    uri: "bytes://forge/icons/automations.svg",
    bytes: include_bytes!("../assets/icons/automations.svg"),
};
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
    ($($name:ident => $file:literal),* $(,)?) => {
        $(
            pub const $name: Icon = Icon {
                uri: concat!("bytes://forge/icons/", $file, ".svg"),
                bytes: include_bytes!(concat!("../assets/icons/", $file, ".svg")),
            };
        )*
    };
}

activity_icon! {
    SESSIONS => "sessions",
    EXPLORER => "explorer",
    SEARCH => "search",
    BRANCH => "branch",
    SPECS => "specs",
    PLANNER => "planner",
    ARTIFACTS => "artifacts",
    TESTS => "tests",
    DOCS => "docs",
    EVIDENCE => "evidence",
    SETTINGS => "settings",
    BACK => "back",
    FORWARD => "forward",
    RELOAD => "reload",
}
