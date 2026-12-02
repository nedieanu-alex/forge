//! Operating-system glue for console handling and background spawning.
//!
//! This is the only module in the workspace that allows `unsafe`. Reason: `AttachConsole`,
//! `GetStdHandle`, `SetStdHandle`, `SetHandleInformation`, `GetConsoleWindow`, `IsWindowVisible`
//! and `CreateFileW` have no safe `std` equivalent. Every unsafe block is one FFI call with
//! no pointer kept past the call. Each function has a `cfg(not(windows))` twin.
#![allow(unsafe_code)]

use std::io;
use std::process::{Child, Command, Stdio};

/// `CREATE_NO_WINDOW`: the child owns a console with no window; console grandchildren
/// inherit that hidden console.
#[cfg(windows)]
pub const CHILD_CREATION_FLAGS: u32 = 0x0800_0000;
/// Flags for a long-lived background child: no window and its own process group.
#[cfg(windows)]
pub const BACKGROUND_CREATION_FLAGS: u32 = CHILD_CREATION_FLAGS | 0x0000_0200;
/// `CREATE_BREAKAWAY_FROM_JOB`, tried first so the child outlives a parent job.
#[cfg(windows)]
const BREAKAWAY_FLAG: u32 = 0x0100_0000;

/// Whether this process has a console and whether its window is visible.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConsoleState {
    /// No console attached.
    Absent,
    /// A console exists but its window is hidden.
    Hidden,
    /// A console with a visible window.
    Visible,
}

/// The console state of the current process. Non-Windows: always `Absent`.
pub fn console_state() -> ConsoleState {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Console::GetConsoleWindow;
        use windows_sys::Win32::UI::WindowsAndMessaging::IsWindowVisible;
        // SAFETY: both calls take and return plain handles and touch no memory of ours.
        unsafe {
            let hwnd = GetConsoleWindow();
            if hwnd.is_null() {
                ConsoleState::Absent
            } else if IsWindowVisible(hwnd) != 0 {
                ConsoleState::Visible
            } else {
                ConsoleState::Hidden
            }
        }
    }
    #[cfg(not(windows))]
    {
        ConsoleState::Absent
    }
}

/// For CLI subcommands of the GUI-subsystem exe: if stdout is not already valid
/// (redirected or piped), attach to the parent's console and point stdout/stderr at it.
/// Returns whether output can reach the user. Non-Windows: `true`, nothing to do.
/// The UI and the daemon must never call this.
pub fn attach_parent_console_for_cli() -> bool {
    #[cfg(windows)]
    {
        windows_attach()
    }
    #[cfg(not(windows))]
    {
        true
    }
}

#[cfg(windows)]
fn windows_attach() -> bool {
    use windows_sys::Win32::Foundation::{GENERIC_WRITE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows_sys::Win32::System::Console::{
        ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE,
        SetStdHandle,
    };

    fn valid(h: windows_sys::Win32::Foundation::HANDLE) -> bool {
        !h.is_null() && h != INVALID_HANDLE_VALUE
    }

    // SAFETY: GetStdHandle only reads process state.
    let stdout_ok = unsafe { valid(GetStdHandle(STD_OUTPUT_HANDLE)) };
    if stdout_ok {
        return true;
    }
    // SAFETY: AttachConsole takes a plain process id constant.
    if unsafe { AttachConsole(ATTACH_PARENT_PROCESS) } == 0 {
        return false;
    }
    let name: Vec<u16> = "CONOUT$\0".encode_utf16().collect();
    // SAFETY: `name` is a NUL-terminated UTF-16 string alive for the call; the security
    // pointer and template handle are null, which CreateFileW allows.
    let out = unsafe {
        CreateFileW(
            name.as_ptr(),
            GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null(),
            OPEN_EXISTING,
            0,
            std::ptr::null_mut(),
        )
    };
    if !valid(out) {
        return false;
    }
    // SAFETY: `out` is a valid console output handle we just opened; it lives for the process.
    unsafe {
        SetStdHandle(STD_OUTPUT_HANDLE, out);
        if !valid(GetStdHandle(STD_ERROR_HANDLE)) {
            SetStdHandle(STD_ERROR_HANDLE, out);
        }
    }
    true
}

/// Make a child hidden-console on Windows (`CREATE_NO_WINDOW`); no-op elsewhere.
/// `Command::creation_flags` replaces earlier flags, so call this last, or use `ProcessFence`.
pub fn hide_child_console(cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CHILD_CREATION_FLAGS);
    }
    #[cfg(not(windows))]
    {
        let _ = cmd;
    }
}

/// Spawn a long-lived background process that outlives the caller: no window, own process
/// group, stdio null, and the caller's own std handles made non-inheritable first (otherwise a
/// reader of the caller's stdout would wait for the child to exit).
/// Windows tries `CREATE_BREAKAWAY_FROM_JOB` first and retries without it if the job forbids it.
pub fn spawn_background(cmd: &mut Command) -> io::Result<Child> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        make_std_handles_non_inheritable();
        cmd.creation_flags(BACKGROUND_CREATION_FLAGS | BREAKAWAY_FLAG);
        match cmd.spawn() {
            Ok(child) => Ok(child),
            Err(err) if err.kind() == io::ErrorKind::PermissionDenied => {
                cmd.creation_flags(BACKGROUND_CREATION_FLAGS);
                cmd.spawn()
            }
            Err(err) => Err(err),
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
        cmd.spawn()
    }
    #[cfg(not(any(windows, unix)))]
    {
        cmd.spawn()
    }
}

#[cfg(windows)]
fn make_std_handles_non_inheritable() {
    use windows_sys::Win32::Foundation::{
        HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE, SetHandleInformation,
    };
    use windows_sys::Win32::System::Console::{
        GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
    };
    for which in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        // SAFETY: plain handle queries/flag changes; an invalid handle just makes the call fail.
        unsafe {
            let h = GetStdHandle(which);
            if !h.is_null() && h != INVALID_HANDLE_VALUE {
                SetHandleInformation(h, HANDLE_FLAG_INHERIT, 0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn background_flags_never_include_detached_process() {
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        assert_eq!(BACKGROUND_CREATION_FLAGS & DETACHED_PROCESS, 0);
        assert_eq!(CHILD_CREATION_FLAGS & DETACHED_PROCESS, 0);
        assert_eq!(BREAKAWAY_FLAG & DETACHED_PROCESS, 0);
        assert_ne!(CHILD_CREATION_FLAGS & 0x0800_0000, 0);
    }

    #[test]
    fn console_state_does_not_panic() {
        let _ = console_state();
    }
}
