//! Chrome for Testing pins. Google publishes no checksums for these archives, so these
//! sha256 values were computed from the one-time reviewed download recorded in
//! `docs/evidence/M7/pins.txt`.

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
    /// Exact compressed size.
    pub size: u64,
    /// Reviewed SHA-256. `None` is only for a test pin and is never installable.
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
        size: 215_816_316,
        sha256: Some("d0a7815ae8a34213d3ebf1a212f012b19465d85d2d1518158e3fe27126214337"),
        unpacked_max: 900 * 1024 * 1024,
        binary_rel: "chrome-win64/chrome.exe",
    },
    ChromePin {
        platform: "mac-arm64",
        file: "chrome-mac-arm64.zip",
        size: 200_359_156,
        sha256: Some("e4d6b2ed13ff288fc7500bb6e7398a20c173e74457f8514c0fb930811952f300"),
        unpacked_max: 900 * 1024 * 1024,
        binary_rel: "chrome-mac-arm64/Google Chrome for Testing.app/Contents/MacOS/Google Chrome for Testing",
    },
    ChromePin {
        platform: "mac-x64",
        file: "chrome-mac-x64.zip",
        size: 213_038_890,
        sha256: Some("49db2fdd120d18f9ca856ddffd1c99e4308ae839e52898c44e1652b0b65a686e"),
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
    fn pins_have_version_urls_and_binary_paths() {
        assert_eq!(PINS.len(), 3);
        for pin in PINS {
            assert!(pin.url().contains(CFT_VERSION));
            assert!(pin.url().starts_with("https://storage.googleapis.com/"));
            assert!(!pin.binary_rel.is_empty());
        }
    }

    #[test]
    fn pinned_targets_all_have_sha256_and_size() {
        for pin in PINS {
            assert!(pin.size > 0, "{} has no pinned size", pin.platform);
            let hash = pin
                .sha256
                .unwrap_or_else(|| panic!("{} has no pinned sha256", pin.platform));
            assert_eq!(hash.len(), 64, "{} sha256 length", pin.platform);
            assert!(
                hash.bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)),
                "{} sha256 is not lowercase hex",
                pin.platform
            );
            assert!(pin.archive().is_installable());
        }
        assert!(
            current_pin()
                .expect("current platform pin")
                .archive()
                .is_installable()
        );
    }
}
