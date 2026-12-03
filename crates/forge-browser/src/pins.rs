//! Chrome for Testing pins. Google publishes no checksums for these archives, and the user
//! has not yet approved the one-time download needed to compute ours. The URLs and version are
//! pinned, but installation is refused until the sha256 values are filled by that reviewed step.

use std::path::PathBuf;

use forge_install::{ArchiveKind, PinnedArchive};

/// Pinned Chrome for Testing version.
pub const CFT_VERSION: &str = "158.0.8127.107";
/// Chrome for Testing download base URL.
pub const CFT_BASE_URL: &str = "https://storage.googleapis.com/chrome-for-testing-public";
/// Exact install refusal while hashes are unpinned.
pub const UNPINNED_CFT_MESSAGE: &str = "Chrome for Testing checksums are not pinned yet — ask the user to approve a one-time download to pin them";

/// One per-platform Chrome for Testing pin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChromePin {
    /// Platform key used by Chrome for Testing.
    pub platform: &'static str,
    /// Asset file name.
    pub file: &'static str,
    /// Exact compressed size. Zero means unknown until the checksum pinning download.
    pub size: u64,
    /// Reviewed SHA-256. Always `None` until the approved pinning download.
    pub sha256: Option<&'static str>,
    /// Maximum uncompressed payload size.
    pub unpacked_max: u64,
    /// Executable relative to the extraction root.
    pub binary_rel: &'static str,
}

/// Platform pins. Sizes and hashes are deliberately not guessed.
pub const PINS: &[ChromePin] = &[
    ChromePin {
        platform: "win64",
        file: "chrome-win64.zip",
        size: 0,
        sha256: None,
        unpacked_max: 900 * 1024 * 1024,
        binary_rel: "chrome-win64/chrome.exe",
    },
    ChromePin {
        platform: "mac-arm64",
        file: "chrome-mac-arm64.zip",
        size: 0,
        sha256: None,
        unpacked_max: 900 * 1024 * 1024,
        binary_rel: "chrome-mac-arm64/Google Chrome for Testing.app/Contents/MacOS/Google Chrome for Testing",
    },
    ChromePin {
        platform: "mac-x64",
        file: "chrome-mac-x64.zip",
        size: 0,
        sha256: None,
        unpacked_max: 900 * 1024 * 1024,
        binary_rel: "chrome-mac-x64/Google Chrome for Testing.app/Contents/MacOS/Google Chrome for Testing",
    },
];

impl ChromePin {
    /// Download URL for this pin.
    pub fn url(&self) -> String {
        format!(
            "{CFT_BASE_URL}/{CFT_VERSION}/{}/{}",
            self.platform, self.file
        )
    }

    /// Generic installer form.
    pub fn archive(&self) -> PinnedArchive {
        PinnedArchive {
            name: "chrome-for-testing".into(),
            version: CFT_VERSION.into(),
            file: self.file.into(),
            size: self.size,
            sha256: self.sha256.map(str::to_owned),
            unpacked_max: self.unpacked_max,
            kind: ArchiveKind::Zip,
            binary_rel: PathBuf::from(self.binary_rel),
        }
    }
}

/// Pin for the current compilation target.
pub fn current_pin() -> Option<&'static ChromePin> {
    let platform = if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
        "win64"
    } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        "mac-arm64"
    } else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        "mac-x64"
    } else {
        return None;
    };
    PINS.iter().find(|pin| pin.platform == platform)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used)]
    use super::*;

    #[test]
    fn pins_have_version_urls_and_unfilled_hashes() {
        assert_eq!(PINS.len(), 3);
        for pin in PINS {
            assert!(pin.url().contains(CFT_VERSION));
            assert!(pin.url().starts_with("https://storage.googleapis.com/"));
            assert_eq!(pin.sha256, None);
            assert!(!pin.binary_rel.is_empty());
        }
        let current = current_pin().expect("current platform pin");
        assert_eq!(current.sha256, None);
        assert!(!current.archive().is_installable());
    }
}
