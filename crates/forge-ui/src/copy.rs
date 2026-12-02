//! Every piece of UI copy shipped so far, in one place.
//!
//! Inter is the only text font (egui's default fonts are off), so the copy may only use glyphs
//! Inter has. The test `ui_copy_has_no_glyphs_missing_from_inter` checks [`ALL`].

pub const APP_CODE: &str = "Code";
pub const APP_SEO: &str = "SEO";
pub const APP_AUTOMATIONS: &str = "Automations";

pub const PROJECT_NONE: &str = "No project";
pub const PROJECT_NONE_HINT: &str = "plain chats";
pub const MENU_HEADER: &str = "SWITCH PROJECT";
pub const MENU_OPEN_FOLDER: &str = "Open folder\u{2026}";
pub const MENU_CLONE: &str = "Clone repository\u{2026}";
pub const MENU_NEW_PROJECT: &str = "New project\u{2026}";
pub const MENU_NEW_PROJECT_HINT: &str = "website \u{b7} app \u{b7} game";
pub const MENU_LINK_SEO: &str = "Link an SEO site to this project\u{2026}";

pub const EMPTY_CODE: &str = "Open a project to start";
pub const EMPTY_SEO: &str = "Add a site to start";
pub const EMPTY_AUTOMATIONS: &str = "No workflows yet";

/// All strings above, for the glyph-coverage test.
pub const ALL: &[&str] = &[
    APP_CODE,
    APP_SEO,
    APP_AUTOMATIONS,
    PROJECT_NONE,
    PROJECT_NONE_HINT,
    MENU_HEADER,
    MENU_OPEN_FOLDER,
    MENU_CLONE,
    MENU_NEW_PROJECT,
    MENU_NEW_PROJECT_HINT,
    MENU_LINK_SEO,
    EMPTY_CODE,
    EMPTY_SEO,
    EMPTY_AUTOMATIONS,
];
