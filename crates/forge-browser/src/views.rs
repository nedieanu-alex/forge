use std::collections::HashSet;
use std::path::{Path, PathBuf};

use forge_core::SessionId;
use forge_core::browser::{BrowserError, TabId, TabOwner};
use serde_json::Value;

pub trait ViewHost: Send + Sync + std::fmt::Debug {
    fn attached(&self) -> bool;

    fn open_view(
        &self,
        tab: TabId,
        owner: TabOwner,
        profile: PathBuf,
        url: String,
    ) -> Result<(), BrowserError>;

    fn close_view(&self, tab: TabId);
}

fn browser_dir(project_root: &Path) -> PathBuf {
    project_root.join(".forge").join("browser")
}

pub fn profile_dir(project_root: &Path) -> PathBuf {
    browser_dir(project_root).join("profile")
}

pub fn agent_profile_dir(project_root: &Path, session: SessionId) -> PathBuf {
    browser_dir(project_root)
        .join("agents")
        .join(session.0.to_string())
}

pub fn remove_agent_profile(project_root: &Path, session: SessionId) -> std::io::Result<bool> {
    let agents = browser_dir(project_root).join("agents");
    let dir = agent_profile_dir(project_root, session);
    match std::fs::symlink_metadata(&dir) {
        Ok(meta) if meta.is_dir() && dir.parent() == Some(agents.as_path()) => {
            std::fs::remove_dir_all(&dir)?;
            Ok(true)
        }
        Ok(_) => Ok(false),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(err),
    }
}

pub fn view_profile(project_root: &Path, owner: TabOwner) -> PathBuf {
    match owner {
        TabOwner::User => profile_dir(project_root),
        TabOwner::Agent { session } => agent_profile_dir(project_root, session),
    }
}

pub fn marker_url(tab: TabId) -> String {
    format!("about:blank#forge-tab-{}", tab.0)
}

pub fn page_target_ids(targets: &Value) -> HashSet<String> {
    pages(targets)
        .map(|(id, _)| id.to_owned())
        .collect::<HashSet<_>>()
}

pub fn find_view_target(targets: &Value, marker: &str, known: &HashSet<String>) -> Option<String> {
    let fresh = pages(targets)
        .filter(|(id, _)| !known.contains(*id))
        .collect::<Vec<_>>();
    if let Some((id, _)) = fresh.iter().find(|(_, url)| *url == marker) {
        return Some((*id).to_owned());
    }
    match fresh.as_slice() {
        [(id, url)] if url.starts_with("about:blank") => Some((*id).to_owned()),
        _ => None,
    }
}

fn pages(targets: &Value) -> impl Iterator<Item = (&str, &str)> {
    targets
        .get("targetInfos")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|info| info.get("type").and_then(Value::as_str) == Some("page"))
        .filter_map(|info| {
            Some((
                info.get("targetId")?.as_str()?,
                info.get("url").and_then(Value::as_str).unwrap_or(""),
            ))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn agent_sessions_get_their_own_profile_beside_the_user_profile() {
        let root = Path::new("project");
        assert_eq!(
            view_profile(root, TabOwner::User),
            Path::new("project/.forge/browser/profile")
        );
        assert_eq!(
            view_profile(
                root,
                TabOwner::Agent {
                    session: SessionId(12)
                }
            ),
            Path::new("project/.forge/browser/agents/12")
        );
    }

    #[test]
    fn the_new_view_is_found_by_its_marker_and_never_by_a_claimed_target() {
        let marker = marker_url(TabId(9));
        assert_eq!(marker, "about:blank#forge-tab-9");
        let targets = json!({ "targetInfos": [
            { "targetId": "old", "type": "page", "url": "about:blank" },
            { "targetId": "sw", "type": "service_worker", "url": marker },
            { "targetId": "other", "type": "page", "url": "https://example.com" },
            { "targetId": "mine", "type": "page", "url": marker },
        ]});
        let known = HashSet::from(["old".to_owned()]);
        assert_eq!(
            find_view_target(&targets, &marker, &known),
            Some("mine".to_owned())
        );

        let before_commit = json!({ "targetInfos": [
            { "targetId": "old", "type": "page", "url": "about:blank#forge-tab-3" },
            { "targetId": "fresh", "type": "page", "url": "about:blank" },
        ]});
        assert_eq!(
            find_view_target(&before_commit, &marker, &known),
            Some("fresh".to_owned())
        );

        let ambiguous = json!({ "targetInfos": [
            { "targetId": "a", "type": "page", "url": "about:blank" },
            { "targetId": "b", "type": "page", "url": "about:blank" },
        ]});
        assert_eq!(find_view_target(&ambiguous, &marker, &known), None);
        assert_eq!(find_view_target(&json!({}), &marker, &known), None);
        assert_eq!(
            page_target_ids(&targets),
            HashSet::from(["old".to_owned(), "other".to_owned(), "mine".to_owned()])
        );
    }
}
