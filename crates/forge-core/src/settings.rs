use crate::ipc_settings::SettingSource;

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

pub const DEV_COMMAND: &str = "dev.command";
pub const VERIFY_COMMANDS: &str = "verify.commands";
pub const PAIR_DEFAULT: &str = "pair.default";
pub const COMPACT_AT: &str = "session.compact_at";
pub const WORKSPACE_GRANT: &str = "workspace.grant";

pub const PAIR_CHOICES: &[&str] = &["none", "opus-codex", "opus-sonnet", "opus-opencode"];
pub const GRANT_CHOICES: &[&str] = &["none", "read", "write"];

pub static SETTINGS: [SettingSpec; 5] = [
    SettingSpec {
        key: DEV_COMMAND,
        help: "the command that starts this project's dev server",
        kind: SettingKind::Text { max_len: 512 },
        class: SettingClass::Ordinary,
        default: SettingDefault::Unset,
        app_layer: true,
        project_layer: true,
        live: false,
    },
    SettingSpec {
        key: VERIFY_COMMANDS,
        help: "commands that check a change, run in order",
        kind: SettingKind::List {
            max_items: 10,
            max_len: 512,
        },
        class: SettingClass::Ordinary,
        default: SettingDefault::EmptyList,
        app_layer: true,
        project_layer: true,
        live: false,
    },
    SettingSpec {
        key: PAIR_DEFAULT,
        help: "the Hydra pair recipe new teams start with",
        kind: SettingKind::Choice(PAIR_CHOICES),
        class: SettingClass::Ordinary,
        default: SettingDefault::Choice("none"),
        app_layer: true,
        project_layer: true,
        live: false,
    },
    SettingSpec {
        key: COMPACT_AT,
        help: "context use in percent at which the primer suggests compacting",
        kind: SettingKind::Number { min: 30, max: 95 },
        class: SettingClass::Ordinary,
        default: SettingDefault::Number(70),
        app_layer: true,
        project_layer: true,
        live: true,
    },
    SettingSpec {
        key: WORKSPACE_GRANT,
        help: "how far agents of this project may reach into other projects",
        kind: SettingKind::Choice(GRANT_CHOICES),
        class: SettingClass::Security,
        default: SettingDefault::Choice("none"),
        app_layer: false,
        project_layer: true,
        live: true,
    },
];

pub fn setting(key: &str) -> Option<&'static SettingSpec> {
    SETTINGS.iter().find(|spec| spec.key == key)
}

pub fn keys() -> Vec<&'static str> {
    SETTINGS.iter().map(|spec| spec.key).collect()
}

pub fn expected(spec: &SettingSpec) -> String {
    match spec.kind {
        SettingKind::Text { max_len } => {
            format!("one line of text up to {max_len} characters (`text`)")
        }
        SettingKind::Number { min, max } => {
            format!("a whole number from {min} to {max} (`number`)")
        }
        SettingKind::Flag => "true or false (`flag`)".to_owned(),
        SettingKind::List { max_items, max_len } => {
            format!("a list of up to {max_items} lines of up to {max_len} characters each (`list`)")
        }
        SettingKind::Choice(choices) => format!("one of {} (`text`)", choices.join(", ")),
    }
}

fn one_line(text: &str, max_len: u32) -> bool {
    !text.trim().is_empty()
        && text.chars().count() <= max_len as usize
        && !text.chars().any(char::is_control)
}

pub fn check_value(spec: &SettingSpec, value: &serde_json::Value) -> Result<(), String> {
    let ok = match spec.kind {
        SettingKind::Text { max_len } => value.as_str().is_some_and(|t| one_line(t, max_len)),
        SettingKind::Number { min, max } => {
            value.as_i64().is_some_and(|n| (min..=max).contains(&n))
        }
        SettingKind::Flag => value.is_boolean(),
        SettingKind::List { max_items, max_len } => value.as_array().is_some_and(|items| {
            items.len() <= max_items as usize
                && items
                    .iter()
                    .all(|item| item.as_str().is_some_and(|t| one_line(t, max_len)))
        }),
        SettingKind::Choice(choices) => value.as_str().is_some_and(|t| choices.contains(&t)),
    };
    if ok { Ok(()) } else { Err(expected(spec)) }
}

pub fn default_value(spec: &SettingSpec) -> serde_json::Value {
    match spec.default {
        SettingDefault::Unset => serde_json::Value::Null,
        SettingDefault::Text(text) | SettingDefault::Choice(text) => text.into(),
        SettingDefault::Number(n) => n.into(),
        SettingDefault::Flag(flag) => flag.into(),
        SettingDefault::EmptyList => serde_json::Value::Array(Vec::new()),
    }
}

pub fn resolve(
    spec: &SettingSpec,
    app: Option<&serde_json::Value>,
    project: Option<&serde_json::Value>,
) -> (serde_json::Value, SettingSource) {
    let usable = |value: Option<&serde_json::Value>, allowed: bool| {
        value
            .filter(|v| allowed && check_value(spec, v).is_ok())
            .cloned()
    };
    if let Some(value) = usable(project, spec.project_layer) {
        return (value, SettingSource::Project);
    }
    if let Some(value) = usable(app, spec.app_layer) {
        return (value, SettingSource::App);
    }
    (default_value(spec), SettingSource::Default)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn spec(key: &str) -> &'static SettingSpec {
        setting(key).expect("registered")
    }

    #[test]
    fn registry_matches_the_plan_table() {
        assert_eq!(
            keys(),
            [
                DEV_COMMAND,
                VERIFY_COMMANDS,
                PAIR_DEFAULT,
                COMPACT_AT,
                WORKSPACE_GRANT
            ]
        );
        let security: Vec<&str> = SETTINGS
            .iter()
            .filter(|s| s.class == SettingClass::Security)
            .map(|s| s.key)
            .collect();
        assert_eq!(security, [WORKSPACE_GRANT]);
        assert!(!spec(WORKSPACE_GRANT).app_layer);
        for s in &SETTINGS {
            assert!(s.project_layer, "{}", s.key);
            assert!(
                check_value(s, &default_value(s)).is_ok() || s.default == SettingDefault::Unset
            );
        }
    }

    #[test]
    fn pair_choices_are_none_and_the_builtin_recipes() {
        let mut ids = vec!["none".to_owned()];
        ids.extend(
            crate::hydra::builtin_recipes()
                .iter()
                .map(|pair| pair.id.as_str().to_owned()),
        );
        assert_eq!(ids, PAIR_CHOICES);
    }

    #[test]
    fn values_are_checked_by_kind() {
        let dev = spec(DEV_COMMAND);
        assert!(check_value(dev, &json!("npm run dev")).is_ok());
        for bad in [
            json!(""),
            json!("  "),
            json!("a\nb"),
            json!("x".repeat(513)),
            json!(3),
            json!(["a"]),
        ] {
            assert!(check_value(dev, &bad).is_err(), "{bad}");
        }
        let at = spec(COMPACT_AT);
        assert!(check_value(at, &json!(30)).is_ok());
        assert!(check_value(at, &json!(95)).is_ok());
        for bad in [json!(29), json!(96), json!(70.5), json!("70"), json!(true)] {
            assert_eq!(
                check_value(at, &bad),
                Err("a whole number from 30 to 95 (`number`)".to_owned()),
                "{bad}"
            );
        }
        let verify = spec(VERIFY_COMMANDS);
        assert!(check_value(verify, &json!([])).is_ok());
        assert!(check_value(verify, &json!(vec!["cargo test"; 10])).is_ok());
        assert!(check_value(verify, &json!(vec!["cargo test"; 11])).is_err());
        assert!(check_value(verify, &json!(["ok", 1])).is_err());
        let grant = spec(WORKSPACE_GRANT);
        assert!(check_value(grant, &json!("read")).is_ok());
        for bad in [json!("READ"), json!("admin"), json!(" write"), json!(true)] {
            assert!(check_value(grant, &bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn project_value_overrides_app_which_overrides_default() {
        let at = spec(COMPACT_AT);
        assert_eq!(resolve(at, None, None), (json!(70), SettingSource::Default));
        assert_eq!(
            resolve(at, Some(&json!(60)), None),
            (json!(60), SettingSource::App)
        );
        assert_eq!(
            resolve(at, Some(&json!(60)), Some(&json!(85))),
            (json!(85), SettingSource::Project)
        );
        assert_eq!(
            resolve(at, Some(&json!(60)), Some(&json!(500))),
            (json!(60), SettingSource::App)
        );
        let grant = spec(WORKSPACE_GRANT);
        assert_eq!(
            resolve(grant, Some(&json!("write")), None),
            (json!("none"), SettingSource::Default)
        );
        assert_eq!(
            resolve(grant, None, Some(&json!("everything"))),
            (json!("none"), SettingSource::Default)
        );
        assert_eq!(
            resolve(spec(DEV_COMMAND), None, None),
            (serde_json::Value::Null, SettingSource::Default)
        );
    }
}
