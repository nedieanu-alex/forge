use forge_core::ipc::{IpcError, IpcErrorCode, Reply};
use forge_core::ipc_settings::{
    SettingSet, SettingSource, SettingValue, SettingsError, SettingsLayer, SettingsReply,
    SettingsView,
};
use forge_core::settings::{
    SETTINGS, SettingClass, SettingSpec, check_value, keys, resolve, setting,
};
use forge_core::surface::settings::HUB_CHANGED;
use forge_core::{NewEvent, ProjectId, SessionId, Topic, now_ms};
use forge_store::{SettingRow, StoreError};
use serde_json::{Value, json};

use crate::hub::blocking;
use crate::server::Shared;
use crate::surface_wire::current_actor;

const APP_LAYER: i64 = 0;

fn store_error(err: &StoreError) -> IpcError {
    IpcError {
        code: IpcErrorCode::Store,
        message: err.to_string(),
    }
}

fn refused(err: SettingsError) -> Reply {
    Reply::Settings {
        reply: SettingsReply::Refused(err),
    }
}

fn people_only(key: &str, why: String) -> Reply {
    refused(SettingsError::PeopleOnly {
        key: key.to_owned(),
        why,
    })
}

fn stored(rows: &[SettingRow], layer: i64, key: &str) -> Option<(Value, u64)> {
    rows.iter()
        .find(|(row_layer, row_key, _, _)| *row_layer == layer && row_key == key)
        .and_then(|(_, _, json, rev)| serde_json::from_str(json).ok().map(|value| (value, *rev)))
}

fn resolved(rows: &[SettingRow], project: ProjectId, spec: &SettingSpec) -> SettingValue {
    let app = stored(rows, APP_LAYER, spec.key);
    let own = (project.0 != APP_LAYER)
        .then(|| stored(rows, project.0, spec.key))
        .flatten();
    let (value, source) = resolve(
        spec,
        app.as_ref().map(|(value, _)| value),
        own.as_ref().map(|(value, _)| value),
    );
    let rev = match source {
        SettingSource::Project => own.map_or(0, |(_, rev)| rev),
        SettingSource::App => app.map_or(0, |(_, rev)| rev),
        SettingSource::Default => 0,
    };
    SettingValue {
        key: spec.key.to_owned(),
        value,
        source,
        security: spec.class == SettingClass::Security,
        live: spec.live,
        rev,
    }
}

pub(crate) async fn value(
    shared: &Shared,
    project: ProjectId,
    key: &'static str,
) -> Result<Option<Value>, StoreError> {
    let Some(spec) = setting(key) else {
        return Ok(None);
    };
    let rows = blocking(&shared.store, move |s| s.settings_rows(project)).await?;
    Ok(Some(resolved(&rows, project, spec).value))
}

async fn project_exists(shared: &Shared, project: ProjectId) -> Result<bool, IpcError> {
    let projects = blocking(&shared.store, |s| s.projects())
        .await
        .map_err(|err| store_error(&err))?;
    Ok(projects.iter().any(|p| p.id == project))
}

fn no_project(project: ProjectId) -> IpcError {
    IpcError {
        code: IpcErrorCode::BadInput,
        message: format!("no project {}", project.0),
    }
}

pub(crate) async fn read(shared: &Shared, project: ProjectId) -> Result<Reply, IpcError> {
    if project.0 != APP_LAYER && !project_exists(shared, project).await? {
        return Err(no_project(project));
    }
    let (rows, rev) = blocking(&shared.store, move |s| {
        Ok((s.settings_rows(project)?, s.settings_rev()?))
    })
    .await
    .map_err(|err| store_error(&err))?;
    let rows = SETTINGS
        .iter()
        .map(|spec| resolved(&rows, project, spec))
        .collect();
    Ok(Reply::Settings {
        reply: SettingsReply::View(SettingsView { project, rev, rows }),
    })
}

async fn agent_refusal(
    shared: &Shared,
    actor: SessionId,
    spec: &SettingSpec,
    set: &SettingSet,
) -> Result<Option<Reply>, IpcError> {
    if spec.class == SettingClass::Security {
        return Ok(Some(people_only(
            spec.key,
            format!(
                "{} is a security setting; only people can change it",
                spec.key
            ),
        )));
    }
    if set.layer == SettingsLayer::App {
        return Ok(Some(people_only(
            spec.key,
            "the app layer is people-only; set it for this project (layer project)".to_owned(),
        )));
    }
    let row = blocking(&shared.store, move |s| s.session_row(actor))
        .await
        .map_err(|err| store_error(&err))?;
    if row.session.project != set.project {
        return Ok(Some(people_only(
            spec.key,
            "agents change settings only in their own project".to_owned(),
        )));
    }
    Ok(None)
}

pub(crate) async fn set(shared: &Shared, set: SettingSet) -> Result<Reply, IpcError> {
    let Some(spec) = setting(&set.key) else {
        return Ok(refused(SettingsError::UnknownKey {
            key: set.key,
            known: keys().into_iter().map(str::to_owned).collect(),
        }));
    };
    let actor = current_actor();
    if let Some(actor) = actor
        && let Some(refusal) = agent_refusal(shared, actor, spec, &set).await?
    {
        return Ok(refusal);
    }
    let layer_ok = match set.layer {
        SettingsLayer::App => spec.app_layer,
        SettingsLayer::Project => spec.project_layer,
    };
    if !layer_ok {
        return Ok(refused(SettingsError::LayerNotAllowed {
            key: spec.key.to_owned(),
        }));
    }
    let layer = match set.layer {
        SettingsLayer::App => APP_LAYER,
        SettingsLayer::Project => {
            if set.project.0 == APP_LAYER || !project_exists(shared, set.project).await? {
                return Err(no_project(set.project));
            }
            set.project.0
        }
    };
    if let Some(value) = &set.value
        && let Err(expected) = check_value(spec, value)
    {
        return Ok(refused(SettingsError::WrongKind {
            key: spec.key.to_owned(),
            expected,
        }));
    }
    let json = set.value.as_ref().map(Value::to_string);
    let by = actor.map_or_else(|| "user".to_owned(), |s| format!("session:{}", s.0));
    let key = spec.key;
    let seen = set.rev;
    let project = set.project;
    let written = blocking(&shared.store, move |s| {
        let rows = s.settings_rows(project)?;
        let current = rows
            .iter()
            .find(|(row_layer, row_key, _, _)| *row_layer == layer && row_key == key)
            .map_or(0, |(_, _, _, rev)| *rev);
        if seen.is_some_and(|seen| current > seen) {
            return Ok(Err(s.settings_rev()?));
        }
        let expected = seen.map(|_| current);
        match s.put_setting(layer, key, json.as_deref(), expected, &by, now_ms())? {
            Ok(done) => Ok(Ok(done)),
            Err(_) => Ok(Err(s.settings_rev()?)),
        }
    })
    .await
    .map_err(|err| store_error(&err))?;
    let (old, rev) = match written {
        Ok(done) => done,
        Err(current) => return Ok(refused(SettingsError::Stale { current })),
    };
    let (topic, payload) = match set.layer {
        SettingsLayer::App => (Topic::daemon(), json!({"key": key, "rev": rev})),
        SettingsLayer::Project => (
            Topic::project(project),
            json!({"project": project, "key": key, "rev": rev}),
        ),
    };
    let event = NewEvent {
        topic,
        kind: HUB_CHANGED.into(),
        payload,
    };
    if let Err(err) = shared.hub.publish(event).await {
        tracing::warn!(%err, "settings change event could not be published");
    }
    Ok(Reply::Settings {
        reply: SettingsReply::Set {
            key: key.to_owned(),
            old: old.and_then(|old| serde_json::from_str(&old).ok()),
            new: set.value,
            rev,
        },
    })
}
