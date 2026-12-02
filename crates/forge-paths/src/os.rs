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

/// Make `dir` private to the current user: mode 0700 on Unix; on Windows a protected DACL
/// (no inherited entries) that grants full control to the current user's SID only, inherited by
/// files and folders created inside.
pub fn restrict_to_owner(dir: &std::path::Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        winsec::restrict_to_owner(dir)
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = dir;
        Ok(())
    }
}

/// Whether a process with this id is still running (an inaccessible process counts as running).
pub fn process_alive(pid: u32) -> bool {
    #[cfg(windows)]
    {
        winsec::process_alive(pid)
    }
    #[cfg(not(windows))]
    {
        let mut cmd = Command::new("kill");
        cmd.arg("-0")
            .arg(pid.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        cmd.status().map(|s| s.success()).unwrap_or(false)
    }
}

#[cfg(windows)]
pub use winsec::{
    check_pipe_server_owner, create_owner_only_pipe, current_user_sid, dacl_sids,
    pipe_server_process_id,
};

/// Win32 security helpers: owner-only pipes and folders, and "who owns the pipe server".
#[cfg(windows)]
mod winsec {
    use std::ffi::c_void;
    use std::io;
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::RawHandle;
    use std::path::Path;

    use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_ACCESS_DENIED, GetLastError, HANDLE, LocalFree, WAIT_TIMEOUT,
    };
    use windows_sys::Win32::Security::Authorization::{
        ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
        GetNamedSecurityInfoW, SDDL_REVISION_1, SE_FILE_OBJECT, SetNamedSecurityInfoW,
    };
    use windows_sys::Win32::Security::{
        ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, ACL_SIZE_INFORMATION, AclSizeInformation,
        DACL_SECURITY_INFORMATION, GetAce, GetAclInformation, GetSecurityDescriptorDacl,
        GetTokenInformation, PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
        SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER, TokenUser,
    };
    use windows_sys::Win32::System::Pipes::GetNamedPipeServerProcessId;
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
        PROCESS_SYNCHRONIZE, WaitForSingleObject,
    };

    fn last_error() -> io::Error {
        io::Error::last_os_error()
    }

    fn wide(path: &Path) -> Vec<u16> {
        path.as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    /// A security descriptor allocated by Windows, freed on drop.
    struct Descriptor(PSECURITY_DESCRIPTOR);

    impl Drop for Descriptor {
        fn drop(&mut self) {
            // SAFETY: the pointer came from ConvertStringSecurityDescriptor... (LocalAlloc).
            unsafe {
                LocalFree(self.0);
            }
        }
    }

    fn descriptor_from_sddl(sddl: &str) -> io::Result<Descriptor> {
        let text: Vec<u16> = sddl.encode_utf16().chain(std::iter::once(0)).collect();
        let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        // SAFETY: `text` is NUL-terminated and alive for the call; `sd` receives a LocalAlloc'd
        // pointer that `Descriptor` frees; the size out-pointer may be null.
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                text.as_ptr(),
                SDDL_REVISION_1,
                &mut sd,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(last_error());
        }
        Ok(Descriptor(sd))
    }

    fn sid_to_string(sid: PSID) -> io::Result<String> {
        let mut text: *mut u16 = std::ptr::null_mut();
        // SAFETY: `sid` is a valid SID owned by the caller for the call; `text` receives a
        // LocalAlloc'd NUL-terminated string that is freed below.
        if unsafe { ConvertSidToStringSidW(sid, &mut text) } == 0 {
            return Err(last_error());
        }
        // SAFETY: `text` is a valid NUL-terminated UTF-16 string until LocalFree.
        let out = unsafe {
            let mut len = 0usize;
            while *text.add(len) != 0 {
                len += 1;
            }
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
            LocalFree(text.cast());
            s
        };
        Ok(out)
    }

    fn process_user_sid(process: HANDLE) -> io::Result<String> {
        let mut token: HANDLE = std::ptr::null_mut();
        // SAFETY: `process` is a valid process handle; `token` receives a handle closed below.
        if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) } == 0 {
            return Err(last_error());
        }
        let result = (|| {
            let mut needed = 0u32;
            // SAFETY: a size probe with a null buffer; fails with "insufficient buffer".
            unsafe {
                GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut needed);
            }
            if needed == 0 {
                return Err(last_error());
            }
            // u64 words keep the buffer aligned for TOKEN_USER.
            let mut buf = vec![0u64; (needed as usize).div_ceil(8)];
            // SAFETY: `buf` is at least `needed` bytes and aligned.
            let ok = unsafe {
                GetTokenInformation(
                    token,
                    TokenUser,
                    buf.as_mut_ptr().cast::<c_void>(),
                    (buf.len() * 8) as u32,
                    &mut needed,
                )
            };
            if ok == 0 {
                return Err(last_error());
            }
            // SAFETY: the call filled `buf` with a TOKEN_USER whose SID points into `buf`.
            let sid = unsafe { (*buf.as_ptr().cast::<TOKEN_USER>()).User.Sid };
            sid_to_string(sid)
        })();
        // SAFETY: `token` was opened above and is closed once.
        unsafe {
            CloseHandle(token);
        }
        result
    }

    /// The current user's SID as text (`S-1-5-21-...`).
    pub fn current_user_sid() -> io::Result<String> {
        // SAFETY: GetCurrentProcess returns a pseudo handle and cannot fail.
        process_user_sid(unsafe { GetCurrentProcess() })
    }

    pub fn restrict_to_owner(dir: &Path) -> io::Result<()> {
        let sid = current_user_sid()?;
        let sd = descriptor_from_sddl(&format!("D:P(A;OICI;FA;;;{sid})"))?;
        let mut present = 0;
        let mut defaulted = 0;
        let mut dacl: *mut ACL = std::ptr::null_mut();
        // SAFETY: `sd` is a valid descriptor; the out-pointers are valid; `dacl` points into `sd`.
        if unsafe { GetSecurityDescriptorDacl(sd.0, &mut present, &mut dacl, &mut defaulted) } == 0
        {
            return Err(last_error());
        }
        let path = wide(dir);
        // SAFETY: `path` is NUL-terminated and alive; `dacl` is valid while `sd` lives.
        let rc = unsafe {
            SetNamedSecurityInfoW(
                path.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                dacl,
                std::ptr::null(),
            )
        };
        if rc != 0 {
            return Err(io::Error::from_raw_os_error(rc as i32));
        }
        Ok(())
    }

    /// The SIDs granted access by `path`'s DACL (for tests and diagnostics). A missing DACL
    /// (everyone) is reported as `"<null dacl>"`, a non-allow entry as `"<non-allow ace>"`.
    pub fn dacl_sids(path: &Path) -> io::Result<Vec<String>> {
        let name = wide(path);
        let mut dacl: *mut ACL = std::ptr::null_mut();
        let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        // SAFETY: `name` is NUL-terminated; out-pointers are valid; `sd` is freed below.
        let rc = unsafe {
            GetNamedSecurityInfoW(
                name.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut dacl,
                std::ptr::null_mut(),
                &mut sd,
            )
        };
        if rc != 0 {
            return Err(io::Error::from_raw_os_error(rc as i32));
        }
        let guard = Descriptor(sd);
        if dacl.is_null() {
            return Ok(vec!["<null dacl>".to_owned()]);
        }
        let mut info = ACL_SIZE_INFORMATION {
            AceCount: 0,
            AclBytesInUse: 0,
            AclBytesFree: 0,
        };
        // SAFETY: `dacl` is valid while `guard` lives; `info` has the size we pass.
        let ok = unsafe {
            GetAclInformation(
                dacl,
                (&mut info as *mut ACL_SIZE_INFORMATION).cast::<c_void>(),
                std::mem::size_of::<ACL_SIZE_INFORMATION>() as u32,
                AclSizeInformation,
            )
        };
        if ok == 0 {
            return Err(last_error());
        }
        let mut sids = Vec::new();
        for index in 0..info.AceCount {
            let mut ace: *mut c_void = std::ptr::null_mut();
            // SAFETY: `index` is below AceCount; `ace` points into the ACL.
            if unsafe { GetAce(dacl, index, &mut ace) } == 0 {
                return Err(last_error());
            }
            // SAFETY: every ACE starts with an ACE_HEADER; an allow ACE is ACCESS_ALLOWED_ACE
            // whose SidStart is the first word of the trailing SID.
            let entry = unsafe {
                if (*ace.cast::<ACE_HEADER>()).AceType == 0 {
                    let sid = std::ptr::addr_of_mut!((*ace.cast::<ACCESS_ALLOWED_ACE>()).SidStart);
                    sid_to_string(sid.cast())?
                } else {
                    "<non-allow ace>".to_owned()
                }
            };
            sids.push(entry);
        }
        drop(guard);
        Ok(sids)
    }

    /// Create one instance of a byte-mode named pipe whose DACL grants only the current user.
    /// Remote clients are refused. `first` also requires that no other server already owns the name.
    pub fn create_owner_only_pipe(name: &str, first: bool) -> io::Result<NamedPipeServer> {
        let sid = current_user_sid()?;
        let sd = descriptor_from_sddl(&format!("D:P(A;;GA;;;{sid})"))?;
        let mut attrs = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd.0,
            bInheritHandle: 0,
        };
        let mut options = ServerOptions::new();
        options
            .first_pipe_instance(first)
            .reject_remote_clients(true);
        // SAFETY: `attrs` is a valid SECURITY_ATTRIBUTES and `sd` outlives the call; the pipe
        // keeps its own copy of the descriptor.
        unsafe {
            options.create_with_security_attributes_raw(
                name,
                (&mut attrs as *mut SECURITY_ATTRIBUTES).cast(),
            )
        }
    }

    /// The process id of the server end of a pipe client handle.
    pub fn pipe_server_process_id(handle: RawHandle) -> io::Result<u32> {
        let mut pid = 0u32;
        // SAFETY: `handle` is a live pipe handle owned by the caller; `pid` is a valid out-pointer.
        if unsafe { GetNamedPipeServerProcessId(handle as HANDLE, &mut pid) } == 0 {
            return Err(last_error());
        }
        Ok(pid)
    }

    /// Refuse unless the process serving this pipe client handle runs as `expected` (the SID
    /// text) or, when `None`, as the current user. Fails closed when the owner cannot be read.
    pub fn check_pipe_server_owner(handle: RawHandle, expected: Option<&str>) -> io::Result<()> {
        let pid = pipe_server_process_id(handle)?;
        // SAFETY: a plain OpenProcess call; the handle is closed below.
        let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if process.is_null() {
            return Err(last_error());
        }
        let owner = process_user_sid(process);
        // SAFETY: `process` was opened above and is closed once.
        unsafe {
            CloseHandle(process);
        }
        let owner = owner?;
        let wanted = match expected {
            Some(sid) => sid.to_owned(),
            None => current_user_sid()?,
        };
        if owner == wanted {
            Ok(())
        } else {
            Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "the pipe is served by a process of another user",
            ))
        }
    }

    pub fn process_alive(pid: u32) -> bool {
        // SAFETY: a plain OpenProcess call; the handle is closed below.
        let process = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
        if process.is_null() {
            // SAFETY: reads the calling thread's last error.
            return unsafe { GetLastError() } == ERROR_ACCESS_DENIED;
        }
        // SAFETY: `process` is a valid handle with SYNCHRONIZE access; closed once.
        unsafe {
            let waited = WaitForSingleObject(process, 0);
            CloseHandle(process);
            waited == WAIT_TIMEOUT
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn restrict_to_owner_leaves_only_the_current_user() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/unit-tmp/os-restrict");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        restrict_to_owner(&dir).unwrap();
        let me = current_user_sid().unwrap();
        assert_eq!(dacl_sids(&dir).unwrap(), vec![me.clone()]);
        // A file made inside inherits the owner-only list.
        let file = dir.join("f");
        std::fs::write(&file, b"x").unwrap();
        assert_eq!(dacl_sids(&file).unwrap(), vec![me]);
    }

    #[cfg(unix)]
    #[test]
    fn restrict_to_owner_sets_mode_0700() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/unit-tmp/os-restrict");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        restrict_to_owner(&dir).unwrap();
        let mode = std::fs::metadata(&dir).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
    }

    #[test]
    fn process_alive_sees_this_process_and_not_a_dead_one() {
        assert!(process_alive(std::process::id()));
        let mut cmd = Command::new(std::env::current_exe().unwrap());
        cmd.arg("--list")
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        hide_child_console(&mut cmd);
        let mut child = cmd.spawn().unwrap();
        let pid = child.id();
        child.wait().unwrap();
        assert!(!process_alive(pid));
    }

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
