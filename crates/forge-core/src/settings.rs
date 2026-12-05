#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingClass {
    Ordinary,
    Security,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingKind {
    Text { max_len: u32 },
    Number { min: i64, max: i64 },
    Flag,
    List { max_items: u32, max_len: u32 },
    Choice(&'static [&'static str]),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingDefault {
    Unset,
    Text(&'static str),
    Number(i64),
    Flag(bool),
    Choice(&'static str),
    EmptyList,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SettingSpec {
    pub key: &'static str,
    pub help: &'static str,
    pub kind: SettingKind,
    pub class: SettingClass,
    pub default: SettingDefault,
    pub app_layer: bool,
    pub project_layer: bool,
    pub live: bool,
}

pub static SETTINGS: [SettingSpec; 0] = [];

pub fn setting(key: &str) -> Option<&'static SettingSpec> {
    SETTINGS.iter().find(|spec| spec.key == key)
}
