//! Chrome for Testing install orchestration. Construction and planning perform no network IO;
//! only an explicit install call reaches the pinned URL.

use std::path::PathBuf;

use forge_core::browser::BrowserError;
use forge_core::ipc_browser::BrowserAdminReply;
use forge_install::{
    InstallOptions, InstallSource, PinnedArchive, install_archive, install_plan as generic_plan,
};
use forge_paths::DataDir;
use forge_paths::install_map::InstalledBy;

use crate::pins::{CFT_BASE_URL, CFT_VERSION, UNPINNED_CFT_MESSAGE, current_pin};

fn map_install_error(err: forge_install::InstallError) -> BrowserError {
    match err {
        forge_install::InstallError::Refused(message) => BrowserError::Refused(message),
        forge_install::InstallError::Backend(message) => BrowserError::Backend(message),
        forge_install::InstallError::Io { path, message } => {
            BrowserError::Backend(format!("{}: {message}", path.display()))
        }
    }
}

fn source_for_pin(pin: &crate::pins::ChromePin) -> Result<InstallSource, BrowserError> {
    InstallSource::new(format!("{CFT_BASE_URL}/{CFT_VERSION}/{}", pin.platform))
        .map_err(map_install_error)
}

/// Build the user-visible install plan for the current platform. Pure: no network or disk IO.
pub fn install_plan(dest: impl Into<PathBuf>) -> Result<BrowserAdminReply, BrowserError> {
    let pin = current_pin().ok_or_else(|| {
        BrowserError::Refused("Chrome for Testing has no pinned build for this platform".into())
    })?;
    let source = source_for_pin(pin)?;
    let archive = pin.archive();
    let plan = generic_plan(&source, &archive, dest).map_err(map_install_error)?;
    Ok(BrowserAdminReply::Plan {
        version: plan.version,
        url: plan.url,
        size: plan.size,
        dest: plan.dest,
        sha256: plan.sha256,
    })
}

/// Install the pinned browser. The download runs only inside this call, after the pin and
/// destination are validated.
pub async fn install_chrome(
    data: &DataDir,
    dest: impl Into<PathBuf>,
    c_confirmed: bool,
    installed_by: InstalledBy,
) -> Result<BrowserAdminReply, BrowserError> {
    let pin = current_pin().ok_or_else(|| {
        BrowserError::Refused("Chrome for Testing has no pinned build for this platform".into())
    })?;
    if pin.sha256.is_none() {
        return Err(BrowserError::Refused(UNPINNED_CFT_MESSAGE.into()));
    }
    let source = source_for_pin(pin)?;
    install_chrome_archive(
        data,
        &source,
        &pin.archive(),
        InstallOptions {
            dest: dest.into(),
            version: CFT_VERSION.into(),
            c_confirmed,
            installed_by,
        },
    )
    .await
}

/// Install one explicit pinned archive. This is the testable seam used with a loopback server
/// and a test-only hash; production callers use [`install_chrome`].
pub async fn install_chrome_archive(
    data: &DataDir,
    source: &InstallSource,
    archive: &PinnedArchive,
    options: InstallOptions,
) -> Result<BrowserAdminReply, BrowserError> {
    let outcome = install_archive(data, source, archive, options, None)
        .await
        .map_err(map_install_error)?;
    Ok(BrowserAdminReply::Installed {
        version: outcome.record.version.unwrap_or_default(),
        binary: outcome.binary,
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used)]
    use super::*;

    #[test]
    fn install_refuses_unpinned_hash() {
        let temp = tempfile::tempdir().expect("temp");
        let data = DataDir::from_flag(&temp.path().join("data")).expect("data");
        let pin = current_pin().expect("current platform pin");
        let mut archive = pin.archive();
        archive.sha256 = None;
        let source = InstallSource::new("http://127.0.0.1:9").expect("loopback source");
        let err = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime")
            .block_on(install_chrome_archive(
                &data,
                &source,
                &archive,
                InstallOptions {
                    dest: temp.path().join("chosen"),
                    version: CFT_VERSION.into(),
                    c_confirmed: false,
                    installed_by: InstalledBy::User,
                },
            ))
            .expect_err("unpinned chrome must refuse");
        assert!(
            err.to_string().contains("checksums are not pinned yet"),
            "{err}"
        );
    }
}
