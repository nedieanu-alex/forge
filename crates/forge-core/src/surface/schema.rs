use serde_json::{Map, Value, json};

const MAX_PROPS: usize = 32;
const MAX_NAME_LEN: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Schema {
    pub props: &'static [Prop],
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Prop {
    pub name: &'static str,
    pub ty: Ty,
    pub required: bool,
    pub help: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Ty {
    Str { max_len: u32 },
    Enum(&'static [&'static str]),
    Int { min: i64, max: i64 },
    Num { min: f64, max: f64 },
    Bool,
    StrList { max_items: u32, max_len: u32 },
    IntList { max_items: u32, min: i64, max: i64 },
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SchemaViolation {
    #[error("input must be a JSON object")]
    NotObject,
    #[error("unknown field `{field}`")]
    Unknown { field: String },
    #[error("missing field `{field}`")]
    Missing { field: String },
    #[error("field `{field}` must be {expected}")]
    WrongType {
        field: String,
        expected: &'static str,
    },
    #[error("field `{field}` must be within {min}..{max}")]
    OutOfRange {
        field: String,
        min: String,
        max: String,
    },
    #[error("field `{field}` must be one of {}", allowed.join(", "))]
    NotInEnum { field: String, allowed: Vec<String> },
    #[error("field `{field}` is longer than {max}")]
    TooLong { field: String, max: u32 },
    #[error("field `{field}` has more than {max} items")]
    TooMany { field: String, max: u32 },
}

impl Schema {
    pub const EMPTY: Schema = Schema { props: &[] };

    pub fn check_subset(&self) -> Result<(), &'static str> {
        if self.props.len() > MAX_PROPS {
            return Err("more than 32 props");
        }
        for (i, prop) in self.props.iter().enumerate() {
            let name_ok = !prop.name.is_empty()
                && prop.name.len() <= MAX_NAME_LEN
                && prop
                    .name
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b == b'_');
            if !name_ok {
                return Err("prop name must match [a-z_]{1,32}");
            }
            if self.props[..i].iter().any(|p| p.name == prop.name) {
                return Err("duplicate prop name");
            }
        }
        Ok(())
    }

    pub fn validate(&self, input: &Value) -> Result<(), SchemaViolation> {
        let object = input.as_object().ok_or(SchemaViolation::NotObject)?;
        if let Some(field) = object
            .keys()
            .find(|key| !self.props.iter().any(|p| p.name == key.as_str()))
        {
            return Err(SchemaViolation::Unknown {
                field: field.clone(),
            });
        }
        for prop in self.props {
            match object.get(prop.name) {
                None | Some(Value::Null) if prop.required => {
                    return Err(SchemaViolation::Missing {
                        field: prop.name.to_owned(),
                    });
                }
                None | Some(Value::Null) => {}
                Some(value) => prop.ty.check(prop.name, value)?,
            }
        }
        Ok(())
    }

    pub fn to_json_schema(&self) -> Value {
        let mut properties = Map::new();
        let mut required = Vec::new();
        for prop in self.props {
            let mut node = prop.ty.to_json_schema();
            if let (Some(map), false) = (node.as_object_mut(), prop.help.is_empty()) {
                map.insert("description".to_owned(), json!(prop.help));
            }
            properties.insert(prop.name.to_owned(), node);
            if prop.required {
                required.push(prop.name);
            }
        }
        let mut schema = Map::new();
        schema.insert("type".to_owned(), json!("object"));
        schema.insert("properties".to_owned(), Value::Object(properties));
        if !required.is_empty() {
            schema.insert("required".to_owned(), json!(required));
        }
        schema.insert("additionalProperties".to_owned(), json!(false));
        Value::Object(schema)
    }

    pub fn signature(&self) -> String {
        self.props
            .iter()
            .map(|p| {
                let optional = if p.required { "" } else { "?" };
                format!("{}{optional}: {}", p.name, p.ty.short())
            })
            .collect::<Vec<_>>()
            .join(", ")
    }
}

impl Ty {
    fn short(&self) -> String {
        match *self {
            Ty::Str { .. } => "str".to_owned(),
            Ty::Enum(allowed) => allowed.join("|"),
            Ty::Int { min, max } if min == i64::MIN && max == i64::MAX => "int".to_owned(),
            Ty::Int { min, max } => format!("{min}..{max}"),
            Ty::Num { min, max } if min.is_infinite() && max.is_infinite() => "num".to_owned(),
            Ty::Num { min, max } => format!("{min}..{max}"),
            Ty::Bool => "bool".to_owned(),
            Ty::StrList { .. } => "[str]".to_owned(),
            Ty::IntList { .. } => "[int]".to_owned(),
        }
    }

    fn to_json_schema(self) -> Value {
        match self {
            Ty::Str { max_len } => json!({"type": "string", "maxLength": max_len}),
            Ty::Enum(allowed) => json!({"type": "string", "enum": allowed}),
            Ty::Int { min, max } => json!({"type": "integer", "minimum": min, "maximum": max}),
            Ty::Num { min, max } => {
                let mut node = Map::new();
                node.insert("type".to_owned(), json!("number"));
                if min.is_finite() {
                    node.insert("minimum".to_owned(), json!(min));
                }
                if max.is_finite() {
                    node.insert("maximum".to_owned(), json!(max));
                }
                Value::Object(node)
            }
            Ty::Bool => json!({"type": "boolean"}),
            Ty::StrList { max_items, max_len } => json!({
                "type": "array",
                "maxItems": max_items,
                "items": {"type": "string", "maxLength": max_len},
            }),
            Ty::IntList {
                max_items,
                min,
                max,
            } => json!({
                "type": "array",
                "maxItems": max_items,
                "items": {"type": "integer", "minimum": min, "maximum": max},
            }),
        }
    }

    fn check(&self, field: &str, value: &Value) -> Result<(), SchemaViolation> {
        match *self {
            Ty::Str { max_len } => check_str(field, value, max_len),
            Ty::Enum(allowed) => {
                let text = value.as_str().ok_or_else(|| wrong(field, "a string"))?;
                if allowed.contains(&text) {
                    Ok(())
                } else {
                    Err(SchemaViolation::NotInEnum {
                        field: field.to_owned(),
                        allowed: allowed.iter().map(|s| (*s).to_owned()).collect(),
                    })
                }
            }
            Ty::Int { min, max } => check_int(field, value, min, max),
            Ty::Num { min, max } => {
                let n = value.as_f64().ok_or_else(|| wrong(field, "a number"))?;
                if n < min || n > max {
                    return Err(SchemaViolation::OutOfRange {
                        field: field.to_owned(),
                        min: min.to_string(),
                        max: max.to_string(),
                    });
                }
                Ok(())
            }
            Ty::Bool => match value {
                Value::Bool(_) => Ok(()),
                _ => Err(wrong(field, "a boolean")),
            },
            Ty::StrList { max_items, max_len } => {
                let items = list(field, value, max_items)?;
                items
                    .iter()
                    .enumerate()
                    .try_for_each(|(i, item)| check_str(&format!("{field}[{i}]"), item, max_len))
            }
            Ty::IntList {
                max_items,
                min,
                max,
            } => {
                let items = list(field, value, max_items)?;
                items
                    .iter()
                    .enumerate()
                    .try_for_each(|(i, item)| check_int(&format!("{field}[{i}]"), item, min, max))
            }
        }
    }
}

fn wrong(field: &str, expected: &'static str) -> SchemaViolation {
    SchemaViolation::WrongType {
        field: field.to_owned(),
        expected,
    }
}

fn check_str(field: &str, value: &Value, max_len: u32) -> Result<(), SchemaViolation> {
    let text = value.as_str().ok_or_else(|| wrong(field, "a string"))?;
    if text.chars().count() > max_len as usize {
        return Err(SchemaViolation::TooLong {
            field: field.to_owned(),
            max: max_len,
        });
    }
    Ok(())
}

fn check_int(field: &str, value: &Value, min: i64, max: i64) -> Result<(), SchemaViolation> {
    let n = value.as_i64().ok_or_else(|| wrong(field, "an integer"))?;
    if n < min || n > max {
        return Err(SchemaViolation::OutOfRange {
            field: field.to_owned(),
            min: min.to_string(),
            max: max.to_string(),
        });
    }
    Ok(())
}

fn list<'a>(field: &str, value: &'a Value, max_items: u32) -> Result<&'a [Value], SchemaViolation> {
    let items = value.as_array().ok_or_else(|| wrong(field, "an array"))?;
    if items.len() > max_items as usize {
        return Err(SchemaViolation::TooMany {
            field: field.to_owned(),
            max: max_items,
        });
    }
    Ok(items)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST_SCHEMA: Schema = Schema {
        props: &[
            Prop {
                name: "limit",
                ty: Ty::Int { min: 1, max: 100 },
                required: false,
                help: "rows to return",
            },
            Prop {
                name: "after",
                ty: Ty::Int {
                    min: i64::MIN,
                    max: i64::MAX,
                },
                required: false,
                help: "",
            },
        ],
    };

    const FULL_SCHEMA: Schema = Schema {
        props: &[
            Prop {
                name: "title",
                ty: Ty::Str { max_len: 8 },
                required: true,
                help: "session title",
            },
            Prop {
                name: "mode",
                ty: Ty::Enum(&["build", "plan", "ask"]),
                required: false,
                help: "",
            },
            Prop {
                name: "ratio",
                ty: Ty::Num { min: 0.0, max: 1.0 },
                required: false,
                help: "",
            },
            Prop {
                name: "force",
                ty: Ty::Bool,
                required: false,
                help: "",
            },
            Prop {
                name: "tags",
                ty: Ty::StrList {
                    max_items: 2,
                    max_len: 4,
                },
                required: false,
                help: "",
            },
            Prop {
                name: "ids",
                ty: Ty::IntList {
                    max_items: 2,
                    min: 0,
                    max: 9,
                },
                required: false,
                help: "",
            },
        ],
    };

    fn leak(text: String) -> &'static str {
        Box::leak(text.into_boxed_str())
    }

    fn violation(input: Value) -> SchemaViolation {
        FULL_SCHEMA.validate(&input).unwrap_err()
    }

    #[test]
    fn schema_subset_to_json_schema() {
        insta::assert_json_snapshot!(FULL_SCHEMA.to_json_schema());
    }

    #[test]
    fn validate_rejects_unknown_field_and_lists_valid_ones() {
        let err = LIST_SCHEMA.validate(&json!({"limt": 5})).unwrap_err();
        assert_eq!(
            err,
            SchemaViolation::Unknown {
                field: "limt".to_owned()
            }
        );
        let teaching =
            crate::surface::SurfaceError::bad_input("sessions", &err, &LIST_SCHEMA, "{}");
        assert_eq!(teaching.valid, ["limit", "after"]);
    }

    #[test]
    fn validate_checks_types_ranges_enums_required() {
        assert_eq!(FULL_SCHEMA.validate(&json!({"title": "ok"})), Ok(()));
        assert_eq!(violation(json!([])), SchemaViolation::NotObject);
        assert_eq!(
            violation(json!({})),
            SchemaViolation::Missing {
                field: "title".to_owned()
            }
        );
        assert_eq!(
            violation(json!({"title": null})),
            SchemaViolation::Missing {
                field: "title".to_owned()
            }
        );
        assert_eq!(violation(json!({"title": 3})), wrong("title", "a string"));
        assert_eq!(
            violation(json!({"title": "123456789"})),
            SchemaViolation::TooLong {
                field: "title".to_owned(),
                max: 8
            }
        );
        assert_eq!(
            violation(json!({"title": "a", "mode": "fly"})),
            SchemaViolation::NotInEnum {
                field: "mode".to_owned(),
                allowed: vec!["build".to_owned(), "plan".to_owned(), "ask".to_owned()]
            }
        );
        assert_eq!(
            violation(json!({"title": "a", "ratio": 1.5})),
            SchemaViolation::OutOfRange {
                field: "ratio".to_owned(),
                min: "0".to_owned(),
                max: "1".to_owned()
            }
        );
        assert_eq!(
            violation(json!({"title": "a", "force": "yes"})),
            wrong("force", "a boolean")
        );
        assert_eq!(
            violation(json!({"title": "a", "tags": ["a", "b", "c"]})),
            SchemaViolation::TooMany {
                field: "tags".to_owned(),
                max: 2
            }
        );
        assert_eq!(
            violation(json!({"title": "a", "tags": ["abcde"]})),
            SchemaViolation::TooLong {
                field: "tags[0]".to_owned(),
                max: 4
            }
        );
        assert_eq!(
            violation(json!({"title": "a", "ids": [1, 1.5]})),
            wrong("ids[1]", "an integer")
        );
        assert_eq!(
            violation(json!({"title": "a", "ids": [10]})),
            SchemaViolation::OutOfRange {
                field: "ids[0]".to_owned(),
                min: "0".to_owned(),
                max: "9".to_owned()
            }
        );
        assert_eq!(
            FULL_SCHEMA.validate(&json!({
                "title": "a", "mode": "plan", "ratio": 1, "force": true,
                "tags": ["ab"], "ids": [0, 9]
            })),
            Ok(())
        );
    }

    #[test]
    fn check_subset_rejects_33_props_and_bad_names() {
        const PROP: Prop = Prop {
            name: "a",
            ty: Ty::Bool,
            required: false,
            help: "",
        };
        assert_eq!(FULL_SCHEMA.check_subset(), Ok(()));
        assert_eq!(Schema::EMPTY.check_subset(), Ok(()));

        let props: Vec<Prop> = (0..33u8)
            .map(|i| Prop {
                name: leak(format!(
                    "{}{}",
                    char::from(b'a' + i / 26),
                    char::from(b'a' + i % 26)
                )),
                ..PROP
            })
            .collect();
        let many = Schema {
            props: Box::leak(props.into_boxed_slice()),
        };
        assert_eq!(many.check_subset(), Err("more than 32 props"));
        assert_eq!(
            Schema {
                props: &many.props[..32]
            }
            .check_subset(),
            Ok(())
        );

        for bad in ["", "Upper", "has-dash", "digit1", &"x".repeat(33)] {
            let props: &'static [Prop] = Box::leak(Box::new([Prop {
                name: leak(bad.to_owned()),
                ..PROP
            }]));
            assert!(Schema { props }.check_subset().is_err(), "{bad:?}");
        }

        let dup = Schema {
            props: &[PROP, PROP],
        };
        assert_eq!(dup.check_subset(), Err("duplicate prop name"));
    }

    #[test]
    fn signature_is_compact() {
        assert_eq!(LIST_SCHEMA.signature(), "limit?: 1..100, after?: int");
        assert_eq!(
            FULL_SCHEMA.signature(),
            "title: str, mode?: build|plan|ask, ratio?: 0..1, force?: bool, tags?: [str], ids?: [int]"
        );
        assert_eq!(Schema::EMPTY.signature(), "");
    }
}
