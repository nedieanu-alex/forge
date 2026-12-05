use std::sync::LazyLock;

use serde::Serialize;
use serde_json::Value;

use super::error::{SurfaceError, SurfaceErrorCode};
use super::schema::{Prop, Schema, SchemaViolation, Ty};
use super::spec::{ActionSpec, Class, EventSpec, ResourceSpec};
use super::{
    browser, compact, editor, engines, handoff, heads, index, ledger, projects, repo, sessions,
    settings, terminal,
};
use crate::{ProjectId, UnixMs};

pub const FORMAT: Prop = Prop {
    name: "format",
    ty: Ty::Enum(&["text", "json"]),
    required: false,
    help: "json returns data instead of text",
};

pub const WAIT_SIGNATURE: &str = "session?: int";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadFormat {
    Text,
    Json,
}

impl ReadFormat {
    pub fn of(params: &Value) -> Self {
        match params.get(FORMAT.name).and_then(Value::as_str) {
            Some("json") => ReadFormat::Json,
            Some(_) | None => ReadFormat::Text,
        }
    }
}

pub struct Catalogue {
    pub actions: Vec<&'static ActionSpec>,
    pub resources: Vec<&'static ResourceSpec>,
    pub events: Vec<&'static EventSpec>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FindKind {
    Read,
    Do,
    Wait,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FindLine {
    pub kind: FindKind,
    pub id: &'static str,
    pub feature: &'static str,
    pub signature: String,
    pub output: &'static str,
    pub class: Option<Class>,
    pub help: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeatureCount {
    pub feature: &'static str,
    pub count: usize,
    pub first: Vec<&'static str>,
}

pub const FEATURE_FIRST_IDS: usize = 4;

static CATALOGUE: LazyLock<Catalogue> = LazyLock::new(|| Catalogue {
    actions: [
        &projects::ACTIONS[..],
        &sessions::ACTIONS,
        &engines::ACTIONS,
        &heads::ACTIONS,
        &repo::ACTIONS,
        &terminal::ACTIONS,
        &index::ACTIONS,
        &browser::ACTIONS,
        &editor::ACTIONS,
        &ledger::ACTIONS,
        &handoff::ACTIONS,
        &compact::ACTIONS,
        &settings::ACTIONS,
    ]
    .into_iter()
    .flatten()
    .collect(),
    resources: [
        &projects::RESOURCES[..],
        &sessions::RESOURCES,
        &engines::RESOURCES,
        &heads::RESOURCES,
        &repo::RESOURCES,
        &terminal::RESOURCES,
        &index::RESOURCES,
        &browser::RESOURCES,
        &editor::RESOURCES,
        &ledger::RESOURCES,
        &handoff::RESOURCES,
        &compact::RESOURCES,
        &settings::RESOURCES,
    ]
    .into_iter()
    .flatten()
    .collect(),
    events: [
        &projects::EVENTS[..],
        &sessions::EVENTS,
        &engines::EVENTS,
        &heads::EVENTS,
        &repo::EVENTS,
        &terminal::EVENTS,
        &index::EVENTS,
        &browser::EVENTS,
        &editor::EVENTS,
        &ledger::EVENTS,
        &handoff::EVENTS,
        &compact::EVENTS,
        &settings::EVENTS,
    ]
    .into_iter()
    .flatten()
    .collect(),
});

pub fn catalogue() -> &'static Catalogue {
    &CATALOGUE
}

impl Catalogue {
    pub fn action(&self, id: &str) -> Result<&'static ActionSpec, SurfaceError> {
        self.actions
            .iter()
            .copied()
            .find(|a| a.id == id)
            .ok_or_else(|| {
                let known: Vec<&str> = self.actions.iter().map(|a| a.id).collect();
                SurfaceError::unknown(SurfaceErrorCode::UnknownAction, id, &known)
            })
    }

    pub fn resource(&self, id: &str) -> Result<&'static ResourceSpec, SurfaceError> {
        self.resources
            .iter()
            .copied()
            .find(|r| r.id == id)
            .ok_or_else(|| {
                let known: Vec<&str> = self.resources.iter().map(|r| r.id).collect();
                SurfaceError::unknown(SurfaceErrorCode::UnknownResource, id, &known)
            })
    }

    pub fn event(&self, topic: &str) -> Result<&'static EventSpec, SurfaceError> {
        self.events
            .iter()
            .copied()
            .find(|e| e.topic == topic)
            .ok_or_else(|| {
                let known: Vec<&str> = self.events.iter().map(|e| e.topic).collect();
                SurfaceError::unknown(SurfaceErrorCode::UnknownTopic, topic, &known)
            })
    }

    pub fn find(&self, query: Option<&str>, feature: Option<&str>) -> Vec<FindLine> {
        let resources = self.resources.iter().map(|r| FindLine {
            kind: FindKind::Read,
            id: r.id,
            feature: r.feature,
            signature: r.params.signature(),
            output: "rows",
            class: None,
            help: r.help,
        });
        let actions = self.actions.iter().map(|a| FindLine {
            kind: FindKind::Do,
            id: a.id,
            feature: a.feature,
            signature: a.input.signature(),
            output: a.output,
            class: Some(a.class),
            help: a.help,
        });
        let events = self.events.iter().map(|e| FindLine {
            kind: FindKind::Wait,
            id: e.topic,
            feature: e.feature,
            signature: WAIT_SIGNATURE.to_owned(),
            output: "",
            class: None,
            help: e.help,
        });
        let query = query.map(str::to_lowercase);
        resources
            .chain(actions)
            .chain(events)
            .filter(|line| feature.is_none_or(|f| line.feature == f))
            .filter(|line| {
                query.as_deref().is_none_or(|q| {
                    line.id.contains(q)
                        || line.feature.contains(q)
                        || line.help.to_lowercase().contains(q)
                })
            })
            .collect()
    }

    pub fn features(&self) -> Vec<FeatureCount> {
        let mut features: Vec<FeatureCount> = Vec::new();
        for line in self.find(None, None) {
            let index = match features.iter().position(|f| f.feature == line.feature) {
                Some(index) => index,
                None => {
                    features.push(FeatureCount {
                        feature: line.feature,
                        count: 0,
                        first: Vec::new(),
                    });
                    features.len() - 1
                }
            };
            let entry = &mut features[index];
            entry.count += 1;
            if entry.first.len() < FEATURE_FIRST_IDS {
                entry.first.push(line.id);
            }
        }
        features.sort_by_key(|f| f.feature);
        features
    }
}

pub fn validate_act(spec: &ActionSpec, input: &Value) -> Result<(), SurfaceError> {
    let empty = Value::Object(serde_json::Map::new());
    let input = if input.is_null() { &empty } else { input };
    spec.input.validate(input).map_err(|violation| {
        let example = format!("forge_do(\"{}\", {})", spec.id, spec.example);
        SurfaceError::bad_input(spec.id, &violation, &spec.input, &example)
    })
}

pub fn validate_read(spec: &ResourceSpec, params: &Value) -> Result<(), SurfaceError> {
    let example = format!("forge_read(\"{}\", {{}})", spec.id);
    let mut own = match params {
        Value::Null => serde_json::Map::new(),
        Value::Object(map) => map.clone(),
        _ => {
            return Err(SurfaceError::bad_input(
                spec.id,
                &SchemaViolation::NotObject,
                &spec.params,
                &example,
            ));
        }
    };
    let format_only = Schema { props: &[FORMAT] };
    if let Some(format) = own.remove(FORMAT.name) {
        let mut map = serde_json::Map::new();
        map.insert(FORMAT.name.to_owned(), format);
        format_only
            .validate(&Value::Object(map))
            .map_err(|v| SurfaceError::bad_input(spec.id, &v, &format_only, &example))?;
    }
    spec.params
        .validate(&Value::Object(own))
        .map_err(|violation| {
            let mut err = SurfaceError::bad_input(spec.id, &violation, &spec.params, &example);
            if matches!(violation, SchemaViolation::Unknown { .. }) {
                err.valid.push(FORMAT.name.to_owned());
            }
            err
        })
}

pub fn input_project(input: &Value) -> Option<ProjectId> {
    int_param(input, "project").map(ProjectId)
}

pub fn unavailable(what: &str) -> SurfaceError {
    SurfaceError {
        code: SurfaceErrorCode::Unavailable,
        message: format!("{what} is not available in this build"),
        valid: Vec::new(),
        example: None,
        next: None,
    }
}

pub(crate) fn int_param(input: &Value, name: &str) -> Option<i64> {
    input.get(name).and_then(Value::as_i64)
}

pub(crate) fn unexpected_reply(id: &str) -> SurfaceError {
    SurfaceError {
        code: SurfaceErrorCode::Internal,
        message: format!("`{id}` got an unexpected reply from the daemon"),
        valid: Vec::new(),
        example: None,
        next: None,
    }
}

pub(crate) fn snake<T: Serialize>(value: &T) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

pub(crate) fn cut(text: &str, max_chars: usize) -> String {
    let clean: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    if clean.chars().count() <= max_chars {
        return clean;
    }
    let mut short: String = clean.chars().take(max_chars.saturating_sub(1)).collect();
    short.push('…');
    short
}

pub(crate) fn echo(input: &Value, name: &str, max_chars: usize) -> Option<String> {
    input
        .get(name)
        .and_then(Value::as_str)
        .map(|text| cut(text.trim(), max_chars))
}

pub(crate) fn age(now_ms: UnixMs, then_ms: UnixMs) -> String {
    let secs = now_ms.saturating_sub(then_ms).max(0) / 1000;
    match secs {
        0..60 => format!("{secs}s"),
        60..3_600 => format!("{}m", secs / 60),
        3_600..86_400 => format!("{}h", secs / 3_600),
        _ => format!("{}d", secs / 86_400),
    }
}

pub(crate) fn tokens(n: u64) -> String {
    let tenths = n / 100;
    if n < 1_000 {
        n.to_string()
    } else if n < 100_000 && !tenths.is_multiple_of(10) {
        format!("{}.{}k", tenths / 10, tenths % 10)
    } else {
        format!("{}k", n / 1_000)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::surface::sessions::{SESSION_CREATE, SESSION_TURN_ENDED, SESSIONS};

    fn is_id(id: &str) -> bool {
        !id.is_empty()
            && id.len() <= 64
            && id
                .split('.')
                .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_lowercase()))
    }

    #[test]
    fn catalogue_ids_unique_and_well_formed() {
        let cat = catalogue();
        let mut ids: Vec<&str> = cat
            .actions
            .iter()
            .map(|a| a.id)
            .chain(cat.resources.iter().map(|r| r.id))
            .chain(cat.events.iter().map(|e| e.topic))
            .collect();
        for id in &ids {
            assert!(is_id(id), "{id}");
        }
        let helps = cat
            .actions
            .iter()
            .map(|a| a.help)
            .chain(cat.resources.iter().map(|r| r.help))
            .chain(cat.events.iter().map(|e| e.help));
        for help in helps {
            assert!(!help.is_empty() && help.len() <= 80, "{help}");
        }
        let count = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), count, "catalogue ids must be unique");
        for id in [SESSIONS, SESSION_CREATE, SESSION_TURN_ENDED, "projects"] {
            assert!(ids.contains(&id), "{id}");
        }
    }

    #[test]
    fn every_action_example_validates_against_its_schema() {
        for action in &catalogue().actions {
            let example: Value = serde_json::from_str(action.example)
                .unwrap_or_else(|err| panic!("{}: {err}", action.id));
            assert_eq!(action.input.validate(&example), Ok(()), "{}", action.id);
            assert_eq!(validate_act(action, &example), Ok(()), "{}", action.id);
        }
    }

    #[test]
    fn every_schema_is_inside_the_subset() {
        let cat = catalogue();
        for action in &cat.actions {
            assert_eq!(action.input.check_subset(), Ok(()), "{}", action.id);
        }
        for resource in &cat.resources {
            assert_eq!(resource.params.check_subset(), Ok(()), "{}", resource.id);
            assert!(
                resource.params.props.iter().all(|p| p.name != FORMAT.name),
                "{} declares format itself",
                resource.id
            );
        }
    }

    #[test]
    fn lookups_teach_the_nearest_ids() {
        let cat = catalogue();
        let err = cat.action("sesion.create").err();
        assert_eq!(
            err.map(|e| e.valid.first().cloned()),
            Some(Some(SESSION_CREATE.into()))
        );
        assert!(cat.resource("sessions").is_ok());
        assert!(cat.event("turn.ended").is_err());
    }

    #[test]
    fn find_matches_id_feature_and_help() {
        let cat = catalogue();
        let session = cat.find(Some("session"), None);
        let ids: Vec<&str> = session.iter().map(|l| l.id).collect();
        for id in [SESSIONS, SESSION_CREATE, SESSION_TURN_ENDED] {
            assert!(ids.contains(&id), "{id} in {ids:?}");
        }
        let mut kinds: Vec<FindKind> = session.iter().map(|l| l.kind).collect();
        kinds.dedup();
        assert_eq!(kinds, [FindKind::Read, FindKind::Do, FindKind::Wait]);
        let all = cat.find(None, None);
        assert_eq!(
            all.len(),
            cat.actions.len() + cat.resources.len() + cat.events.len()
        );
        assert!(cat.find(Some("nothing-like-this"), None).is_empty());
        let projects = cat.find(None, Some("projects"));
        assert!(projects.iter().any(|l| l.id == "projects"));
        assert!(projects.iter().all(|l| l.feature == "projects"));
        let by_help = cat.find(Some("NEWEST FIRST"), None);
        assert!(by_help.iter().any(|l| l.id == SESSIONS), "{by_help:?}");
    }

    #[test]
    fn features_list_every_feature_with_counts() {
        let cat = catalogue();
        let features = cat.features();
        let all = cat.find(None, None);
        assert_eq!(features.iter().map(|f| f.count).sum::<usize>(), all.len());
        let mut names: Vec<&str> = all.iter().map(|l| l.feature).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(
            features.iter().map(|f| f.feature).collect::<Vec<_>>(),
            names,
            "one row per feature, sorted"
        );
        for feature in &features {
            let lines = cat.find(None, Some(feature.feature));
            assert_eq!(feature.count, lines.len(), "{}", feature.feature);
            let first: Vec<&str> = lines.iter().take(FEATURE_FIRST_IDS).map(|l| l.id).collect();
            assert_eq!(feature.first, first, "{}", feature.feature);
        }
        assert!(features.iter().any(|f| f.feature == "sessions"));
    }

    #[test]
    fn read_params_accept_format_and_reject_unknown_fields() {
        let Ok(spec) = catalogue().resource(SESSIONS) else {
            panic!("sessions resource");
        };
        assert_eq!(validate_read(spec, &Value::Null), Ok(()));
        assert_eq!(
            validate_read(spec, &json!({"format": "json", "limit": 5})),
            Ok(())
        );
        let bad_format = validate_read(spec, &json!({"format": "yaml"})).err();
        assert_eq!(
            bad_format.map(|e| e.valid),
            Some(vec!["text".into(), "json".into()])
        );
        let unknown = validate_read(spec, &json!({"limt": 5})).err();
        let valid = unknown.map(|e| e.valid).unwrap_or_default();
        assert!(valid.contains(&"limit".to_owned()) && valid.contains(&"format".to_owned()));
        assert_eq!(ReadFormat::of(&json!({"format": "json"})), ReadFormat::Json);
        assert_eq!(ReadFormat::of(&Value::Null), ReadFormat::Text);
    }

    #[test]
    fn small_text_helpers() {
        assert_eq!(age(10_000, 5_000), "5s");
        assert_eq!(age(200_000, 80_000), "2m");
        assert_eq!(age(0, 1_000), "0s");
        assert_eq!(cut("a\nb", 10), "a b");
        assert_eq!(cut("abcdef", 4), "abc…");
        assert_eq!(tokens(950), "950");
        assert_eq!(tokens(12_340), "12.3k");
        assert_eq!(tokens(41_020), "41k");
        assert_eq!(tokens(410_000), "410k");
    }
}
