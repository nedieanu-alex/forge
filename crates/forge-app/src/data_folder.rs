//! Finding the Forge data folder for the window: `--data-dir`, else the pointer file, else ask.
//!
//! The questions go through [`Chooser`], so tests answer them without any dialog. The real
//! chooser ([`NativeChooser`]) is only built in a real GUI run.

use std::path::{Path, PathBuf};

use anyhow::Context as _;
use forge_paths::DataDir;
use forge_paths::resolve::{self, exe_dir};

/// The two questions the user can be asked.
pub trait Chooser {
    /// Pick the data folder. `start` is the old pointer target when it vanished.
    /// `None` means the user cancelled.
    fn pick_folder(&self, start: Option<&Path>) -> Option<PathBuf>;
    /// "This is on C:, are you sure?" `true` means yes.
    fn confirm_system_drive(&self, folder: &Path) -> bool;
}

/// Resolve the folder for the window, asking through `chooser` when needed.
/// `Ok(None)` means the user cancelled (nothing was written).
pub fn resolve_with(
    flag: Option<&Path>,
    exe: &Path,
    chooser: &dyn Chooser,
) -> anyhow::Result<Option<DataDir>> {
    loop {
        let found = resolve::resolve_or_ask(flag, exe, |old| chooser.pick_folder(old))
            .context("cannot resolve the data folder")?;
        let Some(found) = found else {
            return Ok(None);
        };
        if !found.needs_c_confirmation {
            return Ok(Some(found.dir));
        }
        if chooser.confirm_system_drive(found.dir.root()) {
            resolve::confirm_c_folder(exe, &found.dir).context("cannot save the confirmation")?;
            return Ok(Some(found.dir));
        }
        resolve::clear_pointer(exe).context("cannot forget the declined folder")?;
    }
}

/// Resolve for a real GUI run: native folder picker and message box.
pub fn resolve_for_ui(flag: Option<&Path>) -> anyhow::Result<Option<DataDir>> {
    let exe = exe_dir().context("cannot find the folder of forge.exe")?;
    resolve_with(flag, &exe, &NativeChooser)
}

/// The OS folder picker and message box (`rfd`). Platforms without one cancel.
struct NativeChooser;

#[cfg(any(windows, target_os = "macos"))]
impl Chooser for NativeChooser {
    fn pick_folder(&self, start: Option<&Path>) -> Option<PathBuf> {
        let mut dialog = rfd::FileDialog::new()
            .set_title("Choose Forge's data folder (settings, database, logs)");
        if let Some(start) = start {
            dialog = dialog.set_directory(start);
        }
        dialog.pick_folder()
    }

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
}

#[cfg(not(any(windows, target_os = "macos")))]
impl Chooser for NativeChooser {
    fn pick_folder(&self, _start: Option<&Path>) -> Option<PathBuf> {
        None
    }

    fn confirm_system_drive(&self, _folder: &Path) -> bool {
        false
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::collections::VecDeque;

    use super::*;

    /// Answers from a script; counts the questions.
    struct Fake {
        picks: RefCell<VecDeque<Option<PathBuf>>>,
        yes: RefCell<VecDeque<bool>>,
        asked: Cell<u32>,
        confirms: Cell<u32>,
        starts: RefCell<Vec<Option<PathBuf>>>,
    }

    impl Fake {
        fn new(picks: Vec<Option<PathBuf>>, yes: Vec<bool>) -> Self {
            Self {
                picks: RefCell::new(picks.into()),
                yes: RefCell::new(yes.into()),
                asked: Cell::new(0),
                confirms: Cell::new(0),
                starts: RefCell::new(Vec::new()),
            }
        }
    }

    impl Chooser for Fake {
        fn pick_folder(&self, start: Option<&Path>) -> Option<PathBuf> {
            self.asked.set(self.asked.get() + 1);
            self.starts.borrow_mut().push(start.map(Path::to_path_buf));
            self.picks.borrow_mut().pop_front().flatten()
        }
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

    #[test]
    fn flag_wins_and_asks_nothing() {
        let root = scratch("flag");
        let exe = root.join("exe");
        std::fs::create_dir_all(&exe).expect("exe dir");
        let chooser = Fake::new(vec![], vec![]);
        let got = resolve_with(Some(&root.join("d")), &exe, &chooser)
            .expect("ok")
            .expect("some");
        assert_eq!(got.root(), root.join("d"));
        assert_eq!(chooser.asked.get(), 0);
        assert!(
            !exe.join(resolve::POINTER_FILE_NAME).exists(),
            "flag never writes"
        );
    }

    #[test]
    fn no_flag_no_pointer_asks_and_remembers() {
        let root = scratch("pick");
        let exe = root.join("exe");
        std::fs::create_dir_all(&exe).expect("exe dir");
        let chosen = root.join("chosen");
        let chooser = Fake::new(vec![Some(chosen.clone())], vec![true]);
        let got = resolve_with(None, &exe, &chooser)
            .expect("ok")
            .expect("some");
        assert_eq!(got.root(), chosen);
        assert_eq!(chooser.asked.get(), 1);
        assert_eq!(
            resolve::read_pointer(&exe).expect("read"),
            Some(chosen.clone())
        );
        // A second run uses the pointer and asks nothing.
        let again = Fake::new(vec![], vec![]);
        let got = resolve_with(None, &exe, &again).expect("ok").expect("some");
        assert_eq!(got.root(), chosen);
        assert_eq!(again.asked.get(), 0);
    }

    #[test]
    fn cancel_gives_none_and_writes_nothing() {
        let root = scratch("cancel");
        let exe = root.join("exe");
        std::fs::create_dir_all(&exe).expect("exe dir");
        let chooser = Fake::new(vec![None], vec![]);
        assert!(resolve_with(None, &exe, &chooser).expect("ok").is_none());
        assert!(!exe.join(resolve::POINTER_FILE_NAME).exists());
    }

    #[test]
    fn vanished_pointer_starts_the_picker_at_the_old_folder() {
        let root = scratch("vanished");
        let exe = root.join("exe");
        std::fs::create_dir_all(&exe).expect("exe dir");
        let old = root.join("gone");
        std::fs::write(
            exe.join(resolve::POINTER_FILE_NAME),
            format!("{}\n", old.display()),
        )
        .expect("pointer");
        let chooser = Fake::new(vec![None], vec![]);
        assert!(resolve_with(None, &exe, &chooser).expect("ok").is_none());
        assert_eq!(chooser.starts.borrow().as_slice(), [Some(old)]);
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

    /// A folder on C: asks once; `no` clears the pointer and asks for another folder.
    #[cfg(windows)]
    #[test]
    fn system_drive_no_clears_the_pointer_and_asks_again() {
        let root = scratch("cdrive_no");
        let exe = root.join("exe");
        std::fs::create_dir_all(&exe).expect("exe dir");
        pointer_to_system_root(&exe);
        let good = root.join("good");
        let chooser = Fake::new(vec![Some(good.clone())], vec![false, true]);
        let got = resolve_with(None, &exe, &chooser)
            .expect("ok")
            .expect("some");
        assert_eq!(got.root(), good);
        let confirms = 1 + u32::from(resolve::is_on_system_drive(&good));
        assert_eq!(chooser.confirms.get(), confirms);
        assert_eq!(chooser.asked.get(), 1, "asked again after the no");
        assert_eq!(resolve::read_pointer(&exe).expect("read"), Some(good));
    }

    #[cfg(windows)]
    #[test]
    fn system_drive_yes_is_remembered() {
        let root = scratch("cdrive_yes");
        let exe = root.join("exe");
        std::fs::create_dir_all(&exe).expect("exe dir");
        let system_root = pointer_to_system_root(&exe);
        let chooser = Fake::new(vec![], vec![true]);
        let got = resolve_with(None, &exe, &chooser)
            .expect("ok")
            .expect("some");
        assert_eq!(got.root(), system_root);
        assert_eq!(chooser.confirms.get(), 1);
        let again = Fake::new(vec![], vec![]);
        resolve_with(None, &exe, &again).expect("ok").expect("some");
        assert_eq!(again.confirms.get(), 0, "confirmed once, not asked again");
    }
}
