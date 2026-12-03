//! One lazy Chrome host per project. The host owns the contained process and the single CDP
//! link; service policy lives above this module.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use forge_core::browser::BrowserError;
use forge_paths::fence::ProcessFence;
use forge_paths::os::ContainedChild;
use forge_paths::project::ProjectDirs;
use tokio::task::JoinHandle;

use crate::cdp::{CdpLink, WsCdpLink};
use crate::launch::{launch_chrome, profile_dir};

/// One browser host. `child` is absent only for injected test transports.
pub(crate) struct Host {
    pub(crate) cdp: Arc<dyn CdpLink>,
    pub(crate) child: Option<ContainedChild>,
    pub(crate) event_task: Option<JoinHandle<()>>,
}

impl Host {
    /// Host from an injected transport, optionally carrying a real contained process.
    pub(crate) fn injected(cdp: Arc<dyn CdpLink>, child: Option<ContainedChild>) -> Self {
        Host {
            cdp,
            child,
            event_task: None,
        }
    }

    /// Launch real Chrome and connect to its loopback browser endpoint.
    pub(crate) async fn launch(project_root: &Path, binary: &Path) -> Result<Self, BrowserError> {
        let project = ProjectDirs::open(project_root)
            .map_err(|err| BrowserError::Backend(format!("project paths: {err}")))?;
        let fence = ProcessFence::for_project(&project)
            .map_err(|err| BrowserError::Backend(format!("process fence: {err}")))?;
        let mut child = launch_chrome(&fence, binary, project_root)
            .map_err(|err| BrowserError::Backend(format!("launch Chrome: {err}")))?;
        let (port, ws_path) = wait_for_devtools(&profile_dir(project_root), &mut child).await?;
        let url = format!("ws://127.0.0.1:{port}{ws_path}");
        let cdp = WsCdpLink::connect(url)
            .await
            .map_err(|err| BrowserError::Backend(err.to_string()))?;
        Ok(Host::injected(Arc::new(cdp), Some(child)))
    }

    /// Whether the direct Chrome process exited.
    pub(crate) fn child_exited(&mut self) -> bool {
        self.child
            .as_mut()
            .and_then(|child| child.try_wait().ok().flatten())
            .is_some()
    }

    /// Terminate the browser process tree. Repeating it is safe.
    pub(crate) fn terminate(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.terminate_tree(Duration::from_secs(1));
        }
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        if let Some(task) = self.event_task.take() {
            task.abort();
        }
        self.terminate();
    }
}

async fn wait_for_devtools(
    profile: &PathBuf,
    child: &mut ContainedChild,
) -> Result<(u16, String), BrowserError> {
    let path = profile.join("DevToolsActivePort");
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if child
            .try_wait()
            .map_err(|err| BrowserError::Backend(format!("poll Chrome: {err}")))?
            .is_some()
        {
            return Err(BrowserError::Backend(
                "Chrome exited before CDP was ready".into(),
            ));
        }
        if let Ok(text) = std::fs::read_to_string(&path) {
            let mut lines = text.lines();
            if let (Some(port), Some(ws_path)) = (lines.next(), lines.next())
                && let Ok(port) = port.parse::<u16>()
            {
                return Ok((port, ws_path.to_owned()));
            }
        }
        if Instant::now() >= deadline {
            return Err(BrowserError::Backend(
                "timed out waiting for Chrome DevToolsActivePort".into(),
            ));
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}
