use serde::{Deserialize, Serialize};

use super::schema::{Schema, SchemaViolation};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SurfaceErrorCode {
    UnknownAction,
    UnknownResource,
    UnknownTopic,
    BadInput,
    NotAllowed,
    NeedsGrant,
    NeedsApproval,
    NotFound,
    Stale,
    Busy,
    NoWindow,
    Unavailable,
    Internal,
}

impl SurfaceErrorCode {
    pub fn as_str(self) -> &'static str {
        match self {
            SurfaceErrorCode::UnknownAction => "unknown_action",
            SurfaceErrorCode::UnknownResource => "unknown_resource",
            SurfaceErrorCode::UnknownTopic => "unknown_topic",
            SurfaceErrorCode::BadInput => "bad_input",
            SurfaceErrorCode::NotAllowed => "not_allowed",
            SurfaceErrorCode::NeedsGrant => "needs_grant",
            SurfaceErrorCode::NeedsApproval => "needs_approval",
            SurfaceErrorCode::NotFound => "not_found",
            SurfaceErrorCode::Stale => "stale",
            SurfaceErrorCode::Busy => "busy",
            SurfaceErrorCode::NoWindow => "no_window",
            SurfaceErrorCode::Unavailable => "unavailable",
            SurfaceErrorCode::Internal => "internal",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[error("{}: {message}", .code.as_str())]
pub struct SurfaceError {
    pub code: SurfaceErrorCode,
    pub message: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub valid: Vec<String>,
    pub example: Option<String>,
    pub next: Option<String>,
}

impl SurfaceError {
    pub fn to_text(&self) -> String {
        let mut text = self.to_string();
        if !self.valid.is_empty() {
            text.push_str("\nvalid: ");
            text.push_str(&self.valid.join(", "));
        }
        if let Some(example) = &self.example {
            text.push_str("\nexample: ");
            text.push_str(example);
        }
        if let Some(next) = &self.next {
            text.push_str("\nnext: ");
            text.push_str(next);
        }
        text
    }

    pub fn bad_input(
        id: &str,
        violation: &SchemaViolation,
        schema: &Schema,
        example: &str,
    ) -> Self {
        let names: Vec<&str> = schema.props.iter().map(|p| p.name).collect();
        let (valid, next) = match violation {
            SchemaViolation::Unknown { field } => {
                let hint = nearest(field, &names, 1)
                    .first()
                    .map(|best| format!("did you mean `{best}`?"));
                (names.iter().map(|n| (*n).to_owned()).collect(), hint)
            }
            SchemaViolation::NotInEnum { allowed, .. } => (allowed.clone(), None),
            SchemaViolation::NotObject
            | SchemaViolation::Missing { .. }
            | SchemaViolation::WrongType { .. }
            | SchemaViolation::OutOfRange { .. }
            | SchemaViolation::TooLong { .. }
            | SchemaViolation::TooMany { .. } => (Vec::new(), None),
        };
        let signature = schema.signature();
        SurfaceError {
            code: SurfaceErrorCode::BadInput,
            message: format!("`{id}`: {violation}"),
            valid,
            example: Some(example.to_owned()),
            next: next.or_else(|| (!signature.is_empty()).then(|| format!("input: {signature}"))),
        }
    }

    pub fn unknown(code: SurfaceErrorCode, asked: &str, known: &[&str]) -> Self {
        let kind = match code {
            SurfaceErrorCode::UnknownAction => "action",
            SurfaceErrorCode::UnknownResource => "resource",
            SurfaceErrorCode::UnknownTopic => "topic",
            _ => "name",
        };
        SurfaceError {
            code,
            message: format!("no {kind} `{asked}`"),
            valid: nearest(asked, known, 3)
                .into_iter()
                .map(str::to_owned)
                .collect(),
            example: None,
            next: Some("call forge_find to list ids".to_owned()),
        }
    }
}

pub fn nearest<'a>(asked: &str, known: &[&'a str], n: usize) -> Vec<&'a str> {
    let mut scored: Vec<(usize, &'a str)> = known
        .iter()
        .map(|&candidate| (levenshtein(asked, candidate), candidate))
        .collect();
    scored.sort_by_key(|&(distance, _)| distance);
    scored
        .into_iter()
        .take(n)
        .map(|(_, candidate)| candidate)
        .collect()
}

fn levenshtein(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, &cb) in b.iter().enumerate() {
            let above = row[j + 1];
            row[j + 1] = (above + 1)
                .min(row[j] + 1)
                .min(diagonal + usize::from(ca != cb));
            diagonal = above;
        }
    }
    row[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::surface::schema::{Prop, Ty};

    const SCHEMA: Schema = Schema {
        props: &[
            Prop {
                name: "title",
                ty: Ty::Str { max_len: 80 },
                required: true,
                help: "",
            },
            Prop {
                name: "mode",
                ty: Ty::Enum(&["build", "plan", "ask"]),
                required: false,
                help: "",
            },
        ],
    };

    const ALL_CODES: [SurfaceErrorCode; 13] = [
        SurfaceErrorCode::UnknownAction,
        SurfaceErrorCode::UnknownResource,
        SurfaceErrorCode::UnknownTopic,
        SurfaceErrorCode::BadInput,
        SurfaceErrorCode::NotAllowed,
        SurfaceErrorCode::NeedsGrant,
        SurfaceErrorCode::NeedsApproval,
        SurfaceErrorCode::NotFound,
        SurfaceErrorCode::Stale,
        SurfaceErrorCode::Busy,
        SurfaceErrorCode::NoWindow,
        SurfaceErrorCode::Unavailable,
        SurfaceErrorCode::Internal,
    ];

    fn plain(code: SurfaceErrorCode) -> SurfaceError {
        SurfaceError {
            code,
            message: "one line".to_owned(),
            valid: Vec::new(),
            example: None,
            next: None,
        }
    }

    #[test]
    fn surface_errors_render_as_teaching_text() {
        let mut rendered = Vec::new();
        for code in ALL_CODES {
            let err = match code {
                SurfaceErrorCode::UnknownAction => SurfaceError::unknown(
                    code,
                    "sessions.create",
                    &[
                        "session.create",
                        "session.close",
                        "project.open",
                        "browser.open",
                    ],
                ),
                SurfaceErrorCode::UnknownResource => {
                    SurfaceError::unknown(code, "session", &["sessions", "projects"])
                }
                SurfaceErrorCode::UnknownTopic => {
                    SurfaceError::unknown(code, "turn.ended", &["session.turn.ended"])
                }
                SurfaceErrorCode::BadInput => SurfaceError::bad_input(
                    "session.create",
                    &SchemaViolation::Unknown {
                        field: "titel".to_owned(),
                    },
                    &SCHEMA,
                    r#"{"title":"Fix focus"}"#,
                ),
                other => SurfaceError {
                    valid: vec!["a".to_owned(), "b".to_owned()],
                    example: Some(r#"{"x":1}"#.to_owned()),
                    next: Some("try again".to_owned()),
                    ..plain(other)
                },
            };
            rendered.push(err.to_text());
        }
        insta::assert_snapshot!(rendered.join("\n---\n"));
    }

    #[test]
    fn bad_input_lists_enum_values_and_signature() {
        let violation = SCHEMA
            .validate(&serde_json::json!({"title": "t", "mode": "fly"}))
            .unwrap_err();
        let err = SurfaceError::bad_input("session.create", &violation, &SCHEMA, "{}");
        assert_eq!(err.valid, ["build", "plan", "ask"]);
        assert_eq!(
            err.next.as_deref(),
            Some("input: title: str, mode?: build|plan|ask")
        );
    }

    #[test]
    fn surface_error_crosses_the_wire() {
        for code in ALL_CODES {
            let err = SurfaceError {
                valid: vec!["a".to_owned()],
                example: Some("{}".to_owned()),
                next: Some("go".to_owned()),
                ..plain(code)
            };
            let text = serde_json::to_string(&err).unwrap();
            assert_eq!(serde_json::from_str::<SurfaceError>(&text).unwrap(), err);
            assert!(text.contains(&format!("\"{}\"", code.as_str())), "{text}");
        }
        let bare = serde_json::to_value(plain(SurfaceErrorCode::Busy)).unwrap();
        assert!(bare.get("valid").is_none());
        let back: SurfaceError = serde_json::from_value(bare).unwrap();
        assert_eq!(back, plain(SurfaceErrorCode::Busy));
    }

    #[test]
    fn nearest_suggests_close_ids() {
        let known = [
            "session.create",
            "session.close",
            "project.open",
            "browser.open",
        ];
        assert_eq!(
            nearest("sessions.create", &known, 2),
            ["session.create", "session.close"]
        );
        assert_eq!(nearest("project.opne", &known, 1), ["project.open"]);
        assert_eq!(nearest("x", &known, 0), Vec::<&str>::new());
        assert_eq!(nearest("x", &[], 3), Vec::<&str>::new());
        assert_eq!(levenshtein("kitten", "sitting"), 3);
        assert_eq!(levenshtein("", "abc"), 3);
    }
}
