//! Finding the Forge data folder for the window: `--data-dir`, else the pointer file, else the
//! per-user application-data default. There is no first-run folder picker.
//!
//! The only remaining question is the explicit system-drive confirmation for an existing pointer.
//! It goes through [`Chooser`], so tests answer it without any dialog. The real chooser
//! ([`NativeChooser`]) is only built in a real GUI run.

use std::path::Path;

use anyhow::Context as _;
use forge_paths::DataDir;
use forge_paths::resolve::{self, exe_dir};

/// The one question the user can still be asked.
pub trait Chooser {
    /// "This is on C:, are you sure?" `true` means yes.
    fn confirm_system_drive(&self, folder: &Path) -> bool;
}

/// Resolve the folder, asking through `chooser` only when an existing pointer points at an
/// unconfirmed folder on the system drive. A declined pointer is forgotten and resolution falls
/// back to `default_dir`; nothing is ever written for the default.
pub fn resolve_with(
    flag: Option<&Path>,
    exe: &Path,
    default_dir: &Path,
    chooser: &dyn Chooser,
) -> anyhow::Result<DataDir> {
    loop {
        let found = resolve::resolve_or_default(flag, exe, default_dir)
            .context("cannot resolve the data folder")?;
        if !found.needs_c_confirmation {
            return Ok(found.dir);
        }
        if chooser.confirm_system_drive(found.dir.root()) {
            resolve::confirm_c_folder(exe, &found.dir).context("cannot save the confirmation")?;
            return Ok(found.dir);
        }
        resolve::clear_pointer(exe).context("cannot forget the declined folder")?;
    }
}

/// Resolve for a real GUI run. There is no cancel answer: the default always exists.
pub fn resolve_for_ui(flag: Option<&Path>) -> anyhow::Result<DataDir> {
    let exe = exe_dir().context("cannot find the folder of forge.exe")?;
    let default = resolve::default_data_dir().context("cannot find the default data folder")?;
    resolve_with(flag, &exe, &default, &NativeChooser)
}

/// The OS message box (`rfd`). Platforms without one decline a C: pointer, which then falls back
/// to the per-user default.
struct NativeChooser;

impl Chooser for NativeChooser {
    #[cfg(any(windows, target_os = "macos"))]
    fn confirm_system_drive(&self, folder: &Path) -> bool {
        let answer = rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Warning)
            .set_title("Forge")
            .set_description(format!(
                "This is on C:, are you sure?\n\n{}",
                folder.display()
            ))
            .set_buttons(rfd::MessageButtons::YesNo)
            .show();
        answer == rfd::MessageDialogResult::Yes
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    fn confirm_system_drive(&self, _folder: &Path) -> bool {
        false
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::collections::VecDeque;
    use std::path::PathBuf;

    use super::*;

    /// Scripted answers to the C: confirmation; counts the questions.
    struct Fake {
        yes: RefCell<VecDeque<bool>>,
        confirms: Cell<u32>,
    }

    impl Fake {
        fn new(yes: Vec<bool>) -> Self {
            Self {
                yes: RefCell::new(yes.into()),
                confirms: Cell::new(0),
            }
        }
    }

    impl Chooser for Fake {
        fn confirm_system_drive(&self, _folder: &Path) -> bool {
            self.confirms.set(self.confirms.get() + 1);
            self.yes.borrow_mut().pop_front().unwrap_or(false)
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let exe = std::env::current_exe().expect("test exe path");
        let base = exe
            .parent()
            .expect("deps dir")
            .join("forge-app-scratch")
            .join("data_folder")
            .join(name);
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).expect("scratch");
        base
    }

    fn default_under(root: &Path) -> PathBuf {
        let platform = if cfg!(windows) {
            root.join("AppData").join("Local")
        } else {
            root.join("Library").join("Application Support")
        };
        platform.join("Forge")
    }

    fn exe_under(root: &Path) -> PathBuf {
        let exe = root.join("exe");
        std::fs::create_dir_all(&exe).expect("exe dir");
        exe
    }

    #[test]
    fn default_data_dir_is_local_app_data_and_opens_without_picker() {
        let root = scratch("default_no_picker");
        let exe = exe_under(&root);
        let default = default_under(&root);
        let chooser = Fake::new(vec![]);
        let got = resolve_with(None, &exe, &default, &chooser).expect("resolves directly");
        assert_eq!(got.root(), default);
        assert_eq!(chooser.confirms.get(), 0);
        assert!(!exe.join(resolve::POINTER_FILE_NAME).exists());
    }

    #[test]
    fn flag_wins_and_asks_nothing() {
        let root = scratch("flag");
        let exe = exe_under(&root);
        let default = default_under(&root);
        let chooser = Fake::new(vec![]);
        let got = resolve_with(Some(&root.join("d")), &exe, &default, &chooser).expect("ok");
        assert_eq!(got.root(), root.join("d"));
        assert_eq!(chooser.confirms.get(), 0);
        assert!(
            !exe.join(resolve::POINTER_FILE_NAME).exists(),
            "flag never writes"
        );
    }

    #[test]
    fn pointer_is_used_without_writing_or_asking() {
        let root = scratch("pointer");
        let exe = exe_under(&root);
        let chosen = root.join("chosen");
        let default = default_under(&root);
        resolve::write_pointer(&exe, &DataDir::from_flag(&chosen).expect("dir")).expect("write");
        let chooser = Fake::new(vec![]);
        let got = resolve_with(None, &exe, &default, &chooser).expect("ok");
        assert_eq!(got.root(), chosen);
        assert_eq!(chooser.confirms.get(), 0);
    }

    #[test]
    fn vanished_or_garbage_pointer_uses_the_default() {
        for (name, garbage) in [("vanished", false), ("garbage", true)] {
            let root = scratch(name);
            let exe = exe_under(&root);
            let default = default_under(&root);
            let text = if garbage {
                "not/absolute\n".to_string()
            } else {
                format!("{}\n", root.join("gone").display())
            };
            std::fs::write(exe.join(resolve::POINTER_FILE_NAME), text).expect("pointer");
            let chooser = Fake::new(vec![]);
            let got = resolve_with(None, &exe, &default, &chooser).expect("ok");
            assert_eq!(got.root(), default);
            assert_eq!(chooser.confirms.get(), 0);
        }
    }

    /// Point the pointer file at a folder that already exists on C: (`%SystemRoot%`), so the
    /// tests never create anything on the system drive.
    #[cfg(windows)]
    fn pointer_to_system_root(exe: &Path) -> PathBuf {
        let system_root = PathBuf::from(std::env::var_os("SystemRoot").expect("SystemRoot"));
        std::fs::write(
            exe.join(resolve::POINTER_FILE_NAME),
            format!("{}\n", system_root.display()),
        )
        .expect("pointer");
        system_root
    }

    /// A folder on C: asks once; `no` clears the pointer and falls back to the default.
    #[cfg(windows)]
    #[test]
    fn system_drive_no_clears_the_pointer_and_uses_the_default() {
        let root = scratch("cdrive_no");
        let exe = exe_under(&root);
        pointer_to_system_root(&exe);
        let default = default_under(&root);
        let chooser = Fake::new(vec![false]);
        let got = resolve_with(None, &exe, &default, &chooser).expect("ok");
        assert_eq!(got.root(), default);
        assert_eq!(chooser.confirms.get(), 1);
        assert_eq!(resolve::read_pointer(&exe).expect("read"), None);
    }

    #[cfg(windows)]
    #[test]
    fn system_drive_yes_is_remembered() {
        let root = scratch("cdrive_yes");
        let exe = exe_under(&root);
        let system_root = pointer_to_system_root(&exe);
        let default = default_under(&root);
        let chooser = Fake::new(vec![true]);
        let got = resolve_with(None, &exe, &default, &chooser).expect("ok");
        assert_eq!(got.root(), system_root);
        assert_eq!(chooser.confirms.get(), 1);
        let again = Fake::new(vec![]);
        resolve_with(None, &exe, &default, &again).expect("ok");
        assert_eq!(again.confirms.get(), 0, "confirmed once, not asked again");
    }
}
