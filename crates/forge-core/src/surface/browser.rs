use super::exposure::Exposure;
use super::spec::{ActionSpec, EventSpec, ResourceSpec};

pub const FEATURE: &str = "browser";
pub const BROWSER_TABS: &str = "browser.tabs";
pub const BROWSER_TAB_CLOSE: &str = "browser.tab.close";

pub const EXPOSE_TABS: Exposure = Exposure::LaterResource(BROWSER_TABS);
pub const EXPOSE_TAB_CLOSE: Exposure = Exposure::LaterAction(BROWSER_TAB_CLOSE);

pub const LATER: &[&str] = &[BROWSER_TABS, BROWSER_TAB_CLOSE];

pub static ACTIONS: [ActionSpec; 0] = [];
pub static RESOURCES: [ResourceSpec; 0] = [];
pub static EVENTS: [EventSpec; 0] = [];
