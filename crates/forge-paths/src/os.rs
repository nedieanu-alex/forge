//! Operating-system glue for console handling and background spawning.
//!
//! This is the only module in the workspace that allows `unsafe`. Reason: `AttachConsole`,
//! `GetStdHandle`, `SetStdHandle`, `SetHandleInformation`, `GetConsoleWindow`, `IsWindowVisible`
//! and `CreateFileW` have no safe `std` equivalent. Every unsafe block is one FFI call with
//! no pointer kept past the call. Each function has a `cfg(not(windows))` twin.
#![allow(unsafe_code)]

use std::ffi::OsString;
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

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

/// One spawn request for a process whose whole tree Forge owns. `env_removals` hides inherited
/// variables, then `env_overrides` overlays the result; unrelated variables stay inherited.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessSpec {
    /// The executable path or program name.
    pub program: OsString,
    /// Arguments passed without a shell.
    pub args: Vec<OsString>,
    /// Inherited environment variables the child must not see.
    pub env_removals: Vec<OsString>,
    /// Environment variables that replace same-named inherited variables.
    pub env_overrides: Vec<(OsString, OsString)>,
    /// The child's working folder.
    pub cwd: PathBuf,
    /// stdin behavior.
    pub stdin: StdioMode,
    /// stdout behavior.
    pub stdout: StdioMode,
    /// stderr behavior.
    pub stderr: StdioMode,
}

/// How one standard stream is connected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StdioMode {
    /// Connect the stream to the operating system's null device.
    Null,
    /// Give the parent an owned blocking pipe end.
    Pipe,
}

/// A child process exit status in one cross-platform shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProcessExit {
    /// The exit code when the OS reports one.
    pub code: Option<i32>,
    /// The terminating signal on Unix.
    pub signal: Option<i32>,
}

/// A running child whose descendants are contained in one OS-owned tree. Dropping this value
/// kills any tree members that are still running.
pub struct ContainedChild {
    #[cfg(windows)]
    inner: wintree::ContainedChild,
    #[cfg(unix)]
    inner: unixtree::ContainedChild,
}

impl ContainedChild {
    /// The OS process id of the direct child.
    pub fn pid(&self) -> u32 {
        self.inner.pid()
    }

    /// Take the parent-owned stdin pipe end once.
    pub fn take_stdin(&mut self) -> Option<File> {
        self.inner.take_stdin()
    }

    /// Take the parent-owned stdout pipe end once.
    pub fn take_stdout(&mut self) -> Option<File> {
        self.inner.take_stdout()
    }

    /// Take the parent-owned stderr pipe end once.
    pub fn take_stderr(&mut self) -> Option<File> {
        self.inner.take_stderr()
    }

    /// Return the exit status if the direct child has exited.
    pub fn try_wait(&mut self) -> io::Result<Option<ProcessExit>> {
        self.inner.try_wait()
    }

    /// Block until the direct child exits and return its status.
    pub fn wait(&mut self) -> io::Result<ProcessExit> {
        self.inner.wait()
    }

    /// Terminate the whole tree. Windows terminates its job at once. Unix sends SIGTERM to the
    /// process group, waits up to `grace`, then sends SIGKILL. Repeating the call is a no-op.
    pub fn terminate_tree(&mut self, grace: Duration) -> io::Result<()> {
        self.inner.terminate_tree(grace)
    }
}

/// Spawn `spec` inside a new process tree Forge owns. Windows puts the child in a Job Object
/// at creation time. Unix puts it in a new process group. A spawn that cannot be contained is
/// an error and never falls back to an uncontained child.
pub fn spawn_in_process_tree(spec: &ProcessSpec) -> io::Result<ContainedChild> {
    #[cfg(windows)]
    {
        wintree::spawn(spec).map(|inner| ContainedChild { inner })
    }
    #[cfg(unix)]
    {
        unixtree::spawn(spec).map(|inner| ContainedChild { inner })
    }
}

/// A process-tree guard for a process spawned by a PTY library rather than by
/// [`spawn_in_process_tree`]. Dropping it kills the tree it still owns.
pub struct TreeGuard {
    #[cfg(windows)]
    inner: wintree::TreeGuard,
    #[cfg(unix)]
    inner: unixtree::TreeGuard,
}

impl TreeGuard {
    /// Running processes in the tree, including the adopted shell itself.
    pub fn active_processes(&self) -> u32 {
        self.inner.active_processes()
    }

    /// Terminate the adopted tree. Repeating the call is a no-op.
    pub fn terminate_tree(&mut self, grace: Duration) -> io::Result<()> {
        #[cfg(windows)]
        {
            let _ = grace;
            self.inner.terminate_tree()
        }
        #[cfg(unix)]
        {
            self.inner.terminate_tree(grace)
        }
    }
}

/// Adopt an already-started process into an OS-owned kill tree. Windows uses a
/// `KILL_ON_JOB_CLOSE` Job Object. Unix uses the PTY shell's process group.
pub fn adopt_into_job(pid: u32) -> io::Result<TreeGuard> {
    #[cfg(windows)]
    {
        wintree::adopt(pid).map(|inner| TreeGuard { inner })
    }
    #[cfg(unix)]
    {
        unixtree::adopt(pid).map(|inner| TreeGuard { inner })
    }
}

/// Terminal dimensions in character cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerminalPtySize {
    /// Rows.
    pub rows: u16,
    /// Columns.
    pub cols: u16,
}

/// A terminal child exit in the shape the terminal monitor reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalExit {
    /// Process exit code.
    pub code: u32,
    /// Signal name on Unix.
    pub signal: Option<String>,
}

/// The parent-owned master side of a terminal PTY.
pub struct TerminalMaster {
    #[cfg(windows)]
    inner: wintree::TerminalMaster,
    #[cfg(unix)]
    inner: unixtree::TerminalMaster,
}

impl TerminalMaster {
    /// Clone the readable output end for a reader thread.
    pub fn try_clone_reader(&self) -> io::Result<Box<dyn io::Read + Send>> {
        self.inner.try_clone_reader()
    }

    /// Take the single writable input end.
    pub fn take_writer(&mut self) -> io::Result<Box<dyn io::Write + Send>> {
        self.inner.take_writer()
    }

    /// Resize the pseudoterminal.
    pub fn resize(&self, size: TerminalPtySize) -> io::Result<()> {
        self.inner.resize(size)
    }
}

/// The shell process spawned inside a terminal PTY.
pub struct TerminalChild {
    #[cfg(windows)]
    inner: wintree::TerminalChild,
    #[cfg(unix)]
    inner: unixtree::TerminalChild,
}

impl TerminalChild {
    /// The operating-system process id.
    pub fn process_id(&self) -> u32 {
        self.inner.process_id()
    }

    /// Return the exit status when the shell has exited.
    pub fn try_wait(&mut self) -> io::Result<Option<TerminalExit>> {
        self.inner.try_wait()
    }
}

/// A terminal shell, its PTY master side, and the tree guard that contains it.
pub struct SpawnedTerminal {
    master: TerminalMaster,
    child: TerminalChild,
    tree: TreeGuard,
}

impl SpawnedTerminal {
    /// Split into the master, child and tree owned by the terminal service.
    pub fn into_parts(self) -> (TerminalMaster, TerminalChild, TreeGuard) {
        (self.master, self.child, self.tree)
    }
}

/// Spawn a shell inside a terminal PTY and inside its kill tree from process creation.
/// Windows uses one attribute list carrying both the ConPTY pseudoconsole and the
/// kill-on-close job. Unix uses the PTY shell's process group. A spawn that cannot be
/// contained is an error and never falls back to an uncontained child.
pub fn spawn_in_terminal_pty(
    spec: &ProcessSpec,
    size: TerminalPtySize,
) -> io::Result<SpawnedTerminal> {
    if size.rows == 0
        || size.cols == 0
        || size.rows > i16::MAX as u16
        || size.cols > i16::MAX as u16
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "terminal size must fit the operating-system console dimensions",
        ));
    }
    #[cfg(windows)]
    {
        let (master, child, tree) = wintree::spawn_terminal(spec, size)?;
        Ok(SpawnedTerminal {
            master: TerminalMaster { inner: master },
            child: TerminalChild { inner: child },
            tree: TreeGuard { inner: tree },
        })
    }
    #[cfg(unix)]
    {
        let (master, child, tree) = unixtree::spawn_terminal(spec, size)?;
        Ok(SpawnedTerminal {
            master: TerminalMaster { inner: master },
            child: TerminalChild { inner: child },
            tree: TreeGuard { inner: tree },
        })
    }
}

/// Open one folder in the operating system's file manager and return immediately.
/// The path is supplied as one argv item; no shell is involved. Windows uses Explorer,
/// macOS uses `open`, and other Unix systems use `xdg-open`.
pub fn open_in_file_manager(path: &std::path::Path) -> io::Result<()> {
    #[cfg(windows)]
    let mut cmd = {
        let root = std::env::var_os("SystemRoot").unwrap_or_else(|| OsString::from(r"C:\Windows"));
        Command::new(std::path::PathBuf::from(root).join("explorer.exe"))
    };
    #[cfg(target_os = "macos")]
    let mut cmd = Command::new("/usr/bin/open");
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut cmd = Command::new("xdg-open");
    cmd.arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    hide_child_console(&mut cmd);
    cmd.spawn().map(|_| ())
}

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

/// Bytes available to the current user on the filesystem containing `path`.
pub fn available_space(path: &Path) -> io::Result<u64> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;

        use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

        let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
        if wide.contains(&0) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "path must not contain NUL",
            ));
        }
        wide.push(0);
        let mut free = 0u64;
        // SAFETY: `wide` is NUL-terminated and alive for the call; `free` is valid writable
        // memory and the total-size out-pointers may be null.
        let ok = unsafe {
            GetDiskFreeSpaceExW(
                wide.as_ptr(),
                &mut free,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(free)
    }
    #[cfg(unix)]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;

        let c_path = CString::new(path.as_os_str().as_bytes()).map_err(|_| {
            io::Error::new(io::ErrorKind::InvalidInput, "path must not contain NUL")
        })?;
        // SAFETY: statvfs is plain data with no ownership invariants, so zero initialization is
        // valid; the struct remains valid writable memory for the call.
        let mut stats = unsafe { std::mem::zeroed::<libc::statvfs>() };
        // SAFETY: both pointers are valid for the call and no memory is kept afterwards.
        if unsafe { libc::statvfs(c_path.as_ptr(), &mut stats) } != 0 {
            return Err(io::Error::last_os_error());
        }
        let bytes = u128::from(stats.f_bavail) * u128::from(stats.f_frsize);
        Ok(u64::try_from(bytes).unwrap_or(u64::MAX))
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = path;
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "available disk space is not implemented on this platform",
        ))
    }
}

/// The operating system's per-user application-data folder, without Forge's own folder name.
/// Windows asks the shell for `FOLDERID_LocalAppData`. macOS uses the system account database
/// for the user's home and its standard `Library/Application Support` location.
pub fn local_app_data_dir() -> io::Result<PathBuf> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStringExt;

        use windows_sys::Win32::System::Com::CoTaskMemFree;
        use windows_sys::Win32::UI::Shell::{FOLDERID_LocalAppData, SHGetKnownFolderPath};

        let mut raw: windows_sys::core::PWSTR = std::ptr::null_mut();
        // SAFETY: `raw` is valid writable memory for the output pointer. The GUID and the
        // empty token handle are plain input values. On success the returned buffer is owned
        // by us, is NUL-terminated, and is released with CoTaskMemFree below.
        let result = unsafe {
            SHGetKnownFolderPath(&FOLDERID_LocalAppData, 0, std::ptr::null_mut(), &mut raw)
        };
        if result != 0 {
            return Err(io::Error::other(format!(
                "SHGetKnownFolderPath failed: HRESULT {result:#x}"
            )));
        }
        if raw.is_null() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "the shell returned no LocalAppData path",
            ));
        }
        // SAFETY: `raw` is the NUL-terminated buffer documented above; the loop stops at its
        // terminator, so the slice stays inside the allocation.
        let len = unsafe {
            let mut len = 0usize;
            while *raw.add(len) != 0 {
                len += 1;
            }
            len
        };
        if len == 0 {
            // SAFETY: `raw` is a valid COM allocation returned above.
            unsafe { CoTaskMemFree(raw as *const std::ffi::c_void) };
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "the shell returned an empty LocalAppData path",
            ));
        }
        // SAFETY: `len` is the exact number of UTF-16 units before the terminator.
        let wide = unsafe { std::slice::from_raw_parts(raw, len) };
        let path = PathBuf::from(OsString::from_wide(wide));
        // SAFETY: `raw` is a valid COM allocation returned above and is released once.
        unsafe { CoTaskMemFree(raw as *const std::ffi::c_void) };
        Ok(path)
    }
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::ffi::OsStrExt;

        // SAFETY: getpwuid returns a pointer to static password-database storage owned by the
        // C library. We only copy its pw_dir bytes during this call and keep no pointer.
        let passwd = unsafe { libc::getpwuid(libc::getuid()) };
        if passwd.is_null() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "the system has no passwd entry for the current user",
            ));
        }
        // SAFETY: `passwd` is valid as documented above.
        let home = unsafe { (*passwd).pw_dir };
        if home.is_null() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "the current user has no home folder",
            ));
        }
        // SAFETY: pw_dir is documented as a NUL-terminated string owned by the C library.
        let bytes = unsafe { std::ffi::CStr::from_ptr(home) }.to_bytes();
        if bytes.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "the current user's home folder is empty",
            ));
        }
        let mut path = PathBuf::from(std::ffi::OsStr::from_bytes(bytes));
        path.push("Library");
        path.push("Application Support");
        Ok(path)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "per-user application-data lookup is implemented only on Windows and macOS",
        ))
    }
}

/// Whether a process with this id is still running (an inaccessible process counts as running).
pub fn process_alive(pid: u32) -> bool {
    #[cfg(windows)]
    {
        winsec::process_alive(pid)
    }
    #[cfg(unix)]
    {
        // SAFETY: signal 0 performs only the process-existence check; pid is scalar input and
        // no memory is passed or kept.
        let result = unsafe { libc::kill(pid as i32, 0) };
        if result == 0 {
            return true;
        }
        io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = pid;
        false
    }
}

#[cfg(windows)]
mod wintree {
    use std::ffi::{OsStr, OsString, c_void};
    use std::fs::File;
    use std::io;
    use std::mem::size_of;
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::FromRawHandle;
    use std::time::Duration;

    use windows_sys::Win32::Foundation::{
        CloseHandle, DUPLICATE_SAME_ACCESS, DuplicateHandle, GENERIC_READ, GENERIC_WRITE, HANDLE,
        INVALID_HANDLE_VALUE, WAIT_FAILED, WAIT_OBJECT_0, WAIT_TIMEOUT,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows_sys::Win32::System::Console::{
        COORD, ClosePseudoConsole, CreatePseudoConsole, HPCON, PSEUDOCONSOLE_INHERIT_CURSOR,
        ResizePseudoConsole,
    };
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JobObjectBasicAccountingInformation, JobObjectExtendedLimitInformation,
        QueryInformationJobObject, SetInformationJobObject, TerminateJobObject,
    };
    use windows_sys::Win32::System::Pipes::CreatePipe;
    use windows_sys::Win32::System::Threading::{
        CREATE_NO_WINDOW, CREATE_UNICODE_ENVIRONMENT, CreateProcessW,
        DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT, GetCurrentProcess,
        GetExitCodeProcess, INFINITE, InitializeProcThreadAttributeList,
        LPPROC_THREAD_ATTRIBUTE_LIST, OpenProcess, PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
        PROC_THREAD_ATTRIBUTE_JOB_LIST, PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE, PROCESS_INFORMATION,
        PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_QUOTA, PROCESS_TERMINATE,
        STARTF_USESTDHANDLES, STARTUPINFOEXW, UpdateProcThreadAttribute, WaitForSingleObject,
    };

    use super::{ProcessExit, ProcessSpec, StdioMode, TerminalExit, TerminalPtySize};

    fn last_error() -> io::Error {
        io::Error::last_os_error()
    }

    struct OwnedHandle(HANDLE);

    // Windows kernel handles may be used and closed from another thread. Ownership stays
    // exclusive because OwnedHandle is neither Clone nor Sync.
    unsafe impl Send for OwnedHandle {}

    impl OwnedHandle {
        fn from_raw(raw: HANDLE) -> Self {
            OwnedHandle(raw)
        }

        fn raw(&self) -> HANDLE {
            self.0
        }

        fn into_raw(self) -> HANDLE {
            let raw = self.0;
            std::mem::forget(self);
            raw
        }
    }

    impl Drop for OwnedHandle {
        fn drop(&mut self) {
            if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
                // SAFETY: `self.0` is a live handle owned exclusively by this value, and this is
                // its single close.
                unsafe {
                    CloseHandle(self.0);
                }
            }
        }
    }

    pub struct ContainedChild {
        process: OwnedHandle,
        job: OwnedHandle,
        pid: u32,
        stdin: Option<File>,
        stdout: Option<File>,
        stderr: Option<File>,
        terminated: bool,
    }

    impl ContainedChild {
        pub fn pid(&self) -> u32 {
            self.pid
        }

        pub fn take_stdin(&mut self) -> Option<File> {
            self.stdin.take()
        }

        pub fn take_stdout(&mut self) -> Option<File> {
            self.stdout.take()
        }

        pub fn take_stderr(&mut self) -> Option<File> {
            self.stderr.take()
        }

        pub fn try_wait(&mut self) -> io::Result<Option<ProcessExit>> {
            match wait_for_process(self.process.raw(), 0)? {
                WAIT_OBJECT_0 => Ok(Some(exit_status(self.process.raw())?)),
                WAIT_TIMEOUT => Ok(None),
                other => Err(io::Error::other(format!(
                    "WaitForSingleObject returned {other}"
                ))),
            }
        }

        pub fn wait(&mut self) -> io::Result<ProcessExit> {
            match wait_for_process(self.process.raw(), INFINITE)? {
                WAIT_OBJECT_0 => exit_status(self.process.raw()),
                other => Err(io::Error::other(format!(
                    "WaitForSingleObject returned {other}"
                ))),
            }
        }

        pub fn terminate_tree(&mut self, grace: Duration) -> io::Result<()> {
            if self.terminated {
                return Ok(());
            }
            // SAFETY: `job` is a live job handle owned by this child object. Exit code 1 is only
            // the status Windows reports for processes that the job terminates.
            let ok = unsafe { TerminateJobObject(self.job.raw(), 1) };
            if ok == 0 {
                return Err(last_error());
            }
            self.terminated = true;
            let millis = grace.as_millis().min(u128::from(u32::MAX)) as u32;
            let _ = wait_for_process(self.process.raw(), millis)?;
            Ok(())
        }
    }

    impl Drop for ContainedChild {
        fn drop(&mut self) {
            // SAFETY: `job` is still owned by this value. Failure is safe to ignore because the
            // job handle closes right after this, and KILL_ON_JOB_CLOSE performs the same kill.
            unsafe {
                TerminateJobObject(self.job.raw(), 1);
            }
        }
    }

    fn wait_for_process(process: HANDLE, millis: u32) -> io::Result<u32> {
        // SAFETY: `process` is a live process handle owned by the caller; the call only waits.
        let result = unsafe { WaitForSingleObject(process, millis) };
        if result == WAIT_FAILED {
            return Err(last_error());
        }
        Ok(result)
    }

    fn exit_status(process: HANDLE) -> io::Result<ProcessExit> {
        let mut code = 0u32;
        // SAFETY: `process` is a live process handle and `code` is a valid out-pointer.
        let ok = unsafe { GetExitCodeProcess(process, &mut code) };
        if ok == 0 {
            return Err(last_error());
        }
        Ok(ProcessExit {
            code: Some(code as i32),
            signal: None,
        })
    }

    fn create_job() -> io::Result<OwnedHandle> {
        // SAFETY: null attributes and name are allowed; the returned handle is owned by us.
        let raw = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if raw.is_null() {
            return Err(last_error());
        }
        let job = OwnedHandle::from_raw(raw);
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: `job` is live, `info` is a valid extended-limit struct for the duration of the
        // call, and Windows copies it before returning.
        let ok = unsafe {
            SetInformationJobObject(
                job.raw(),
                JobObjectExtendedLimitInformation,
                (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast::<c_void>(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        };
        if ok == 0 {
            return Err(last_error());
        }
        Ok(job)
    }

    struct AttributeList {
        buffer: Vec<u64>,
        ptr: LPPROC_THREAD_ATTRIBUTE_LIST,
    }

    impl AttributeList {
        fn new(count: u32) -> io::Result<Self> {
            let mut size = 0usize;
            // SAFETY: the null list pointer is the documented size probe; `size` is a valid
            // out-pointer. The call is expected to fail after writing the required size.
            unsafe {
                InitializeProcThreadAttributeList(std::ptr::null_mut(), count, 0, &mut size);
            }
            if size == 0 {
                return Err(last_error());
            }
            let words = size.div_ceil(size_of::<u64>());
            let mut buffer = vec![0u64; words];
            let ptr = buffer.as_mut_ptr().cast::<c_void>();
            // SAFETY: `buffer` is u64-aligned and at least `size` bytes long; `size` is a valid
            // in-out size pointer. The initialized list is deleted in Drop.
            let ok = unsafe { InitializeProcThreadAttributeList(ptr, count, 0, &mut size) };
            if ok == 0 {
                return Err(last_error());
            }
            Ok(AttributeList { buffer, ptr })
        }

        fn update(
            &mut self,
            attribute: u32,
            value: *const c_void,
            value_size: usize,
        ) -> io::Result<()> {
            // SAFETY: `ptr` is an initialized list owned by this value. `value` points to data
            // that outlives both this call and the later CreateProcessW call, as documented at
            // the call site. Windows copies neither attribute payload nor handles, so that
            // lifetime is the soundness requirement.
            let ok = unsafe {
                UpdateProcThreadAttribute(
                    self.ptr,
                    0,
                    attribute as usize,
                    value,
                    value_size,
                    std::ptr::null_mut(),
                    std::ptr::null(),
                )
            };
            if ok == 0 {
                return Err(last_error());
            }
            Ok(())
        }

        fn ptr(&self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
            debug_assert!(!self.buffer.is_empty());
            self.ptr
        }
    }

    impl Drop for AttributeList {
        fn drop(&mut self) {
            // SAFETY: `ptr` is an initialized attribute list owned by this value, deleted once.
            unsafe {
                DeleteProcThreadAttributeList(self.ptr);
            }
        }
    }

    fn valid_handle(raw: HANDLE) -> bool {
        !raw.is_null() && raw != INVALID_HANDLE_VALUE
    }

    fn duplicate_inheritable(source: HANDLE) -> io::Result<OwnedHandle> {
        let mut target = std::ptr::null_mut();
        // SAFETY: `source` is a live handle owned by the caller. Both process parameters use the
        // current-process pseudo handle. `target` is a valid out-pointer; the duplicated handle
        // is owned by us. DUPLICATE_SAME_ACCESS keeps the source open.
        let ok = unsafe {
            DuplicateHandle(
                GetCurrentProcess(),
                source,
                GetCurrentProcess(),
                &mut target,
                0,
                1,
                DUPLICATE_SAME_ACCESS,
            )
        };
        if ok == 0 || !valid_handle(target) {
            return Err(last_error());
        }
        Ok(OwnedHandle::from_raw(target))
    }

    fn file_from_handle(handle: OwnedHandle) -> File {
        let raw = handle.into_raw();
        // SAFETY: `raw` is a live pipe or file handle whose ownership was just moved out of
        // OwnedHandle. File becomes the only owner and closes it once.
        unsafe { File::from_raw_handle(raw) }
    }

    fn anonymous_pipe() -> io::Result<(OwnedHandle, OwnedHandle)> {
        let mut read = std::ptr::null_mut();
        let mut write = std::ptr::null_mut();
        // SAFETY: null security attributes are allowed and create non-inheritable handles. The
        // out-pointers are valid. On success the two returned handles are owned by us.
        let ok = unsafe { CreatePipe(&mut read, &mut write, std::ptr::null(), 0) };
        if ok == 0 {
            return Err(last_error());
        }
        Ok((OwnedHandle::from_raw(read), OwnedHandle::from_raw(write)))
    }

    fn pipe_child_input() -> io::Result<(OwnedHandle, Option<File>)> {
        let (read, write) = anonymous_pipe()?;
        let child = duplicate_inheritable(read.raw())?;
        drop(read);
        Ok((child, Some(file_from_handle(write))))
    }

    fn pipe_child_output() -> io::Result<(OwnedHandle, Option<File>)> {
        let (read, write) = anonymous_pipe()?;
        let child = duplicate_inheritable(write.raw())?;
        drop(write);
        Ok((child, Some(file_from_handle(read))))
    }

    fn null_handle(read: bool) -> io::Result<OwnedHandle> {
        let name: Vec<u16> = "NUL\0".encode_utf16().collect();
        let access = if read { GENERIC_READ } else { GENERIC_WRITE };
        // SAFETY: `name` is a NUL-terminated UTF-16 string alive for the call. Null security
        // attributes and template handle are allowed. The returned handle is owned by us.
        let raw = unsafe {
            CreateFileW(
                name.as_ptr(),
                access,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                std::ptr::null(),
                OPEN_EXISTING,
                0,
                std::ptr::null_mut(),
            )
        };
        if !valid_handle(raw) {
            return Err(last_error());
        }
        let owned = OwnedHandle::from_raw(raw);
        duplicate_inheritable(owned.raw())
    }

    struct StdioHandles {
        child_stdin: OwnedHandle,
        child_stdout: OwnedHandle,
        child_stderr: OwnedHandle,
        parent_stdin: Option<File>,
        parent_stdout: Option<File>,
        parent_stderr: Option<File>,
    }

    fn stdio_pair(mode: StdioMode, input: bool) -> io::Result<(OwnedHandle, Option<File>)> {
        match (mode, input) {
            (StdioMode::Pipe, true) => pipe_child_input(),
            (StdioMode::Pipe, false) => pipe_child_output(),
            (StdioMode::Null, input) => null_handle(input).map(|handle| (handle, None)),
        }
    }

    fn prepare_stdio(spec: &ProcessSpec) -> io::Result<StdioHandles> {
        let (child_stdin, parent_stdin) = stdio_pair(spec.stdin, true)?;
        let (child_stdout, parent_stdout) = stdio_pair(spec.stdout, false)?;
        let (child_stderr, parent_stderr) = stdio_pair(spec.stderr, false)?;
        Ok(StdioHandles {
            child_stdin,
            child_stdout,
            child_stderr,
            parent_stdin,
            parent_stdout,
            parent_stderr,
        })
    }

    fn folded_key(key: &OsStr) -> Vec<u16> {
        let mut folded = Vec::new();
        for unit in char::decode_utf16(key.encode_wide()) {
            match unit {
                Ok(ch) => {
                    for upper in ch.to_uppercase() {
                        let mut encoded = [0u16; 2];
                        folded.extend_from_slice(upper.encode_utf16(&mut encoded));
                    }
                }
                Err(err) => folded.push(err.unpaired_surrogate()),
            }
        }
        folded
    }

    fn validate_env(spec: &ProcessSpec) -> io::Result<()> {
        for key in spec
            .env_removals
            .iter()
            .chain(spec.env_overrides.iter().map(|(key, _)| key))
        {
            if key.is_empty()
                || key
                    .encode_wide()
                    .any(|unit| unit == 0 || unit == u16::from(b'='))
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "environment names must not be empty or contain NUL or '='",
                ));
            }
        }
        for (_, value) in &spec.env_overrides {
            if value.encode_wide().any(|unit| unit == 0) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "environment values must not contain NUL",
                ));
            }
        }
        Ok(())
    }

    fn environment_block(spec: &ProcessSpec) -> io::Result<Vec<u16>> {
        validate_env(spec)?;
        let mut entries: Vec<(OsString, OsString)> = Vec::new();
        for (key, value) in std::env::vars_os() {
            let folded = folded_key(&key);
            if entries
                .iter()
                .any(|(existing, _)| folded_key(existing) == folded)
                || spec
                    .env_removals
                    .iter()
                    .any(|removed| folded_key(removed) == folded)
            {
                continue;
            }
            entries.push((key, value));
        }
        for (key, value) in &spec.env_overrides {
            let folded = folded_key(key);
            entries.retain(|(existing, _)| folded_key(existing) != folded);
            entries.push((key.clone(), value.clone()));
        }
        // `PWD`/`OLDPWD` are POSIX shell variables; Forge inherits them when started from
        // Git Bash. A child must not see the parent's folder as its own (opencode works in
        // `PWD` instead of its real working folder), and Windows has no use for them.
        entries.retain(|(key, _)| {
            let folded = folded_key(key);
            folded != folded_key(OsStr::new("PWD")) && folded != folded_key(OsStr::new("OLDPWD"))
        });
        entries.sort_by_key(|(key, _)| folded_key(key));

        let mut block = Vec::new();
        for (key, value) in entries {
            block.extend(key.encode_wide());
            block.push(u16::from(b'='));
            block.extend(value.encode_wide());
            block.push(0);
        }
        block.push(0);
        Ok(block)
    }

    fn append_msvc_arg(out: &mut Vec<u16>, arg: &OsStr) -> io::Result<()> {
        let wide: Vec<u16> = arg.encode_wide().collect();
        if wide.contains(&0) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "argv values must not contain NUL",
            ));
        }
        let quote = wide.is_empty()
            || wide.iter().any(|unit| {
                *unit == u16::from(b' ') || *unit == u16::from(b'\t') || *unit == u16::from(b'"')
            });
        if !quote {
            out.extend(wide);
            return Ok(());
        }

        out.push(u16::from(b'"'));
        let mut backslashes = 0usize;
        for unit in wide {
            if unit == u16::from(b'\\') {
                backslashes += 1;
                continue;
            }
            if unit == u16::from(b'"') {
                for _ in 0..(backslashes * 2 + 1) {
                    out.push(u16::from(b'\\'));
                }
                out.push(u16::from(b'"'));
            } else {
                for _ in 0..backslashes {
                    out.push(u16::from(b'\\'));
                }
                out.push(unit);
            }
            backslashes = 0;
        }
        for _ in 0..(backslashes * 2) {
            out.push(u16::from(b'\\'));
        }
        out.push(u16::from(b'"'));
        Ok(())
    }

    fn command_line(spec: &ProcessSpec) -> io::Result<Vec<u16>> {
        if spec.program.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "program must not be empty",
            ));
        }
        let mut line = Vec::new();
        append_msvc_arg(&mut line, &spec.program)?;
        for arg in &spec.args {
            line.push(u16::from(b' '));
            append_msvc_arg(&mut line, arg)?;
        }
        line.push(0);
        Ok(line)
    }

    fn wide_path(path: &std::path::Path) -> io::Result<Vec<u16>> {
        let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
        if wide.contains(&0) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "paths must not contain NUL",
            ));
        }
        wide.push(0);
        Ok(wide)
    }

    pub fn spawn(spec: &ProcessSpec) -> io::Result<ContainedChild> {
        let job = create_job()?;
        let stdio = prepare_stdio(spec)?;
        let mut attributes = AttributeList::new(2)?;
        let jobs = [job.raw()];
        attributes.update(
            PROC_THREAD_ATTRIBUTE_JOB_LIST,
            jobs.as_ptr().cast::<c_void>(),
            size_of::<[HANDLE; 1]>(),
        )?;
        let inherited = [
            stdio.child_stdin.raw(),
            stdio.child_stdout.raw(),
            stdio.child_stderr.raw(),
        ];
        attributes.update(
            PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
            inherited.as_ptr().cast::<c_void>(),
            size_of::<[HANDLE; 3]>(),
        )?;

        let mut line = command_line(spec)?;
        let environment = environment_block(spec)?;
        let cwd = wide_path(&spec.cwd)?;
        let mut startup = STARTUPINFOEXW::default();
        startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        startup.StartupInfo.hStdInput = stdio.child_stdin.raw();
        startup.StartupInfo.hStdOutput = stdio.child_stdout.raw();
        startup.StartupInfo.hStdError = stdio.child_stderr.raw();
        startup.lpAttributeList = attributes.ptr();
        let mut process_info = PROCESS_INFORMATION::default();
        let flags = CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT | EXTENDED_STARTUPINFO_PRESENT;

        // SAFETY: every pointer is valid for the call. `line` is a mutable NUL-terminated
        // UTF-16 command line because CreateProcessW may write into it. `environment` is a
        // double-NUL-terminated UTF-16 block because CREATE_UNICODE_ENVIRONMENT is set. `cwd` is
        // NUL-terminated. `startup` points at an initialized attribute list whose backing buffer
        // and whose job/handle arrays `jobs` and `inherited` all outlive this call. The three
        // standard handles are live inheritable handles. Null security attributes are allowed.
        // On success Windows duplicates the standard handles into the child, so the parent-side
        // child ends are closed below exactly once.
        let created = unsafe {
            CreateProcessW(
                std::ptr::null(),
                line.as_mut_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                1,
                flags,
                environment.as_ptr().cast::<c_void>(),
                cwd.as_ptr(),
                (&mut startup as *mut STARTUPINFOEXW).cast(),
                &mut process_info,
            )
        };
        if created == 0 {
            return Err(last_error());
        }

        let process = OwnedHandle::from_raw(process_info.hProcess);
        let thread = OwnedHandle::from_raw(process_info.hThread);
        drop(thread);
        let pid = process_info.dwProcessId;
        let StdioHandles {
            child_stdin,
            child_stdout,
            child_stderr,
            parent_stdin,
            parent_stdout,
            parent_stderr,
        } = stdio;
        drop(child_stdin);
        drop(child_stdout);
        drop(child_stderr);

        Ok(ContainedChild {
            process,
            job,
            pid,
            stdin: parent_stdin,
            stdout: parent_stdout,
            stderr: parent_stderr,
            terminated: false,
        })
    }

    const PSEUDOCONSOLE_RESIZE_QUIRK: u32 = 0x2;
    const PSEUDOCONSOLE_WIN32_INPUT_MODE: u32 = 0x4;

    struct PseudoCon(HPCON);

    // HPCON is an opaque kernel-owned pseudoconsole handle. Resize and close are process-wide
    // handle operations; ownership stays unique because PseudoCon is not Clone.
    unsafe impl Send for PseudoCon {}
    unsafe impl Sync for PseudoCon {}

    impl PseudoCon {
        fn raw(&self) -> HPCON {
            self.0
        }
    }

    impl Drop for PseudoCon {
        fn drop(&mut self) {
            if self.0 != 0 {
                // SAFETY: `self.0` is a live pseudoconsole handle owned exclusively by this value,
                // and this is its single close.
                unsafe {
                    ClosePseudoConsole(self.0);
                }
            }
        }
    }

    fn hresult_error(operation: &str, result: i32) -> io::Error {
        io::Error::other(format!("{operation} failed: HRESULT {result:#x}"))
    }

    fn create_pseudo_console(
        size: TerminalPtySize,
        input: HANDLE,
        output: HANDLE,
    ) -> io::Result<PseudoCon> {
        let mut con = 0;
        // SAFETY: `input` and `output` are live pipe handles for the call, `con` is a valid
        // out-pointer, and Windows owns any pseudoconsole references it duplicates before return.
        let result = unsafe {
            CreatePseudoConsole(
                COORD {
                    X: size.cols as i16,
                    Y: size.rows as i16,
                },
                input,
                output,
                PSEUDOCONSOLE_INHERIT_CURSOR
                    | PSEUDOCONSOLE_RESIZE_QUIRK
                    | PSEUDOCONSOLE_WIN32_INPUT_MODE,
                &mut con,
            )
        };
        if result != 0 {
            return Err(hresult_error("CreatePseudoConsole", result));
        }
        Ok(PseudoCon(con))
    }

    /// Parent-owned master side of a Windows ConPTY terminal.
    pub struct TerminalMaster {
        con: PseudoCon,
        readable: File,
        writable: Option<File>,
    }

    impl TerminalMaster {
        pub fn try_clone_reader(&self) -> io::Result<Box<dyn io::Read + Send>> {
            Ok(Box::new(self.readable.try_clone()?))
        }

        pub fn take_writer(&mut self) -> io::Result<Box<dyn io::Write + Send>> {
            let writer = self.writable.take().ok_or_else(|| {
                io::Error::new(io::ErrorKind::BrokenPipe, "terminal writer already taken")
            })?;
            Ok(Box::new(writer))
        }

        pub fn resize(&self, size: TerminalPtySize) -> io::Result<()> {
            // SAFETY: `con` is a live pseudoconsole handle owned by this master; COORD is passed
            // by value and no memory is kept by Windows.
            let result = unsafe {
                ResizePseudoConsole(
                    self.con.raw(),
                    COORD {
                        X: size.cols as i16,
                        Y: size.rows as i16,
                    },
                )
            };
            if result != 0 {
                return Err(hresult_error("ResizePseudoConsole", result));
            }
            Ok(())
        }
    }

    /// The Windows shell process created inside the pseudoconsole.
    pub struct TerminalChild {
        process: OwnedHandle,
        pid: u32,
    }

    impl TerminalChild {
        pub fn process_id(&self) -> u32 {
            self.pid
        }

        pub fn try_wait(&mut self) -> io::Result<Option<TerminalExit>> {
            match wait_for_process(self.process.raw(), 0)? {
                WAIT_OBJECT_0 => {
                    let mut code = 0u32;
                    // SAFETY: `process` is a live process handle and `code` is a valid
                    // out-pointer for the call.
                    let ok = unsafe { GetExitCodeProcess(self.process.raw(), &mut code) };
                    if ok == 0 {
                        return Err(last_error());
                    }
                    Ok(Some(TerminalExit { code, signal: None }))
                }
                WAIT_TIMEOUT => Ok(None),
                other => Err(io::Error::other(format!(
                    "WaitForSingleObject returned {other}"
                ))),
            }
        }
    }

    /// Spawn a terminal shell with the pseudoconsole and kill-on-close job in the same process
    /// attribute list. There is no post-spawn adoption window for a fast child to escape.
    pub fn spawn_terminal(
        spec: &ProcessSpec,
        size: TerminalPtySize,
    ) -> io::Result<(TerminalMaster, TerminalChild, TreeGuard)> {
        let job = create_job()?;
        let (console_input, parent_input) = anonymous_pipe()?;
        let (parent_output, console_output) = anonymous_pipe()?;
        let con = create_pseudo_console(size, console_input.raw(), console_output.raw())?;
        drop(console_input);
        drop(console_output);

        let mut attributes = AttributeList::new(2)?;
        attributes.update(
            PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE,
            con.raw() as usize as *const c_void,
            size_of::<HPCON>(),
        )?;
        let jobs = [job.raw()];
        attributes.update(
            PROC_THREAD_ATTRIBUTE_JOB_LIST,
            jobs.as_ptr().cast::<c_void>(),
            size_of::<[HANDLE; 1]>(),
        )?;

        let mut line = command_line(spec)?;
        let environment = environment_block(spec)?;
        let cwd = wide_path(&spec.cwd)?;
        let mut startup = STARTUPINFOEXW::default();
        startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        startup.StartupInfo.hStdInput = INVALID_HANDLE_VALUE;
        startup.StartupInfo.hStdOutput = INVALID_HANDLE_VALUE;
        startup.StartupInfo.hStdError = INVALID_HANDLE_VALUE;
        startup.lpAttributeList = attributes.ptr();
        let mut process_info = PROCESS_INFORMATION::default();
        let flags = CREATE_UNICODE_ENVIRONMENT | EXTENDED_STARTUPINFO_PRESENT;

        // SAFETY: every pointer is valid for the call. `line` is a mutable NUL-terminated UTF-16
        // command line because CreateProcessW may write into it. `environment` is a
        // double-NUL-terminated UTF-16 block because CREATE_UNICODE_ENVIRONMENT is set. `cwd` is
        // NUL-terminated. `startup` points at an initialized attribute list whose backing buffer
        // and whose job array outlive this call. The pseudoconsole attribute carries the live
        // HPCON value documented for PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE. Handle inheritance is
        // off because a pseudoconsole child receives console handles rather than inherited pipes.
        let created = unsafe {
            CreateProcessW(
                std::ptr::null(),
                line.as_mut_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                0,
                flags,
                environment.as_ptr().cast::<c_void>(),
                cwd.as_ptr(),
                (&mut startup as *mut STARTUPINFOEXW).cast(),
                &mut process_info,
            )
        };
        if created == 0 {
            return Err(last_error());
        }

        let process = OwnedHandle::from_raw(process_info.hProcess);
        let thread = OwnedHandle::from_raw(process_info.hThread);
        drop(thread);
        let pid = process_info.dwProcessId;
        let master = TerminalMaster {
            con,
            readable: file_from_handle(parent_output),
            writable: Some(file_from_handle(parent_input)),
        };
        Ok((
            master,
            TerminalChild { process, pid },
            TreeGuard {
                job,
                terminated: false,
            },
        ))
    }

    /// A kill-on-close job owning an already-started process and its later descendants.
    pub struct TreeGuard {
        job: OwnedHandle,
        terminated: bool,
    }

    impl TreeGuard {
        /// Processes currently assigned to the job and still running.
        pub fn active_processes(&self) -> u32 {
            let mut info = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
            // SAFETY: `job` is live and `info` is a valid accounting-struct out-buffer for the
            // duration of the call. Windows writes no memory after returning.
            let ok = unsafe {
                QueryInformationJobObject(
                    self.job.raw(),
                    JobObjectBasicAccountingInformation,
                    (&mut info as *mut JOBOBJECT_BASIC_ACCOUNTING_INFORMATION).cast::<c_void>(),
                    size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32,
                    std::ptr::null_mut(),
                )
            };
            if ok == 0 { 0 } else { info.ActiveProcesses }
        }

        /// Kill every process in the job. Repeating the call is a no-op.
        pub fn terminate_tree(&mut self) -> io::Result<()> {
            if self.terminated {
                return Ok(());
            }
            // SAFETY: `job` is a live job handle owned by this guard.
            let ok = unsafe { TerminateJobObject(self.job.raw(), 1) };
            if ok == 0 {
                return Err(last_error());
            }
            self.terminated = true;
            Ok(())
        }
    }

    impl Drop for TreeGuard {
        fn drop(&mut self) {
            // SAFETY: `job` is still owned by this guard. Closing it right after this call also
            // kills the tree through KILL_ON_JOB_CLOSE if termination failed.
            unsafe {
                TerminateJobObject(self.job.raw(), 1);
            }
        }
    }

    /// Adopt an existing process into a new kill-on-close job. The caller must adopt before the
    /// process can spawn interesting grandchildren; terminal shells are adopted at their prompt.
    pub fn adopt(pid: u32) -> io::Result<TreeGuard> {
        let job = create_job()?;
        let access = PROCESS_SET_QUOTA | PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION;
        // SAFETY: scalar arguments only; the returned handle, when non-null, is owned by us.
        let process = unsafe { OpenProcess(access, 0, pid) };
        if process.is_null() {
            return Err(last_error());
        }
        let process = OwnedHandle::from_raw(process);
        // SAFETY: both handles are live for the call; Windows stores the process in the job
        // rather than borrowing either handle.
        let ok = unsafe { AssignProcessToJobObject(job.raw(), process.raw()) };
        if ok == 0 {
            return Err(last_error());
        }
        Ok(TreeGuard {
            job,
            terminated: false,
        })
    }
}

#[cfg(unix)]
mod unixtree {
    use std::ffi::OsStr;
    use std::fs::File;
    use std::io;
    use std::mem::size_of;
    use std::os::fd::OwnedFd;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::process::{CommandExt, ExitStatusExt};
    use std::process::{Child, Command, Stdio};
    use std::thread::sleep;
    use std::time::{Duration, Instant};

    use portable_pty::native_pty_system;

    use super::{ProcessExit, ProcessSpec, StdioMode, TerminalExit, TerminalPtySize};

    pub struct ContainedChild {
        child: Child,
        pgid: i32,
        stdin: Option<File>,
        stdout: Option<File>,
        stderr: Option<File>,
        terminated: bool,
    }

    impl ContainedChild {
        pub fn pid(&self) -> u32 {
            self.child.id()
        }

        pub fn take_stdin(&mut self) -> Option<File> {
            self.stdin.take()
        }

        pub fn take_stdout(&mut self) -> Option<File> {
            self.stdout.take()
        }

        pub fn take_stderr(&mut self) -> Option<File> {
            self.stderr.take()
        }

        pub fn try_wait(&mut self) -> io::Result<Option<ProcessExit>> {
            self.child.try_wait().map(|status| status.map(exit_status))
        }

        pub fn wait(&mut self) -> io::Result<ProcessExit> {
            self.child.wait().map(exit_status)
        }

        pub fn terminate_tree(&mut self, grace: Duration) -> io::Result<()> {
            if self.terminated {
                return Ok(());
            }
            signal_group(self.pgid, libc::SIGTERM)?;
            let start = Instant::now();
            while start.elapsed() < grace && group_exists(self.pgid) {
                let _ = self.child.try_wait();
                sleep(Duration::from_millis(10));
            }
            if group_exists(self.pgid) {
                signal_group(self.pgid, libc::SIGKILL)?;
            }
            let _ = self.child.try_wait();
            self.terminated = true;
            Ok(())
        }
    }

    impl Drop for ContainedChild {
        fn drop(&mut self) {
            if !self.terminated {
                let _ = signal_group(self.pgid, libc::SIGKILL);
            }
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    fn exit_status(status: std::process::ExitStatus) -> ProcessExit {
        ProcessExit {
            code: status.code(),
            signal: status.signal(),
        }
    }

    fn validate_os(value: &OsStr, name: &str) -> io::Result<()> {
        if value.as_bytes().contains(&0) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{name} must not contain NUL"),
            ));
        }
        Ok(())
    }

    fn validate_spec(spec: &ProcessSpec) -> io::Result<()> {
        if spec.program.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "program must not be empty",
            ));
        }
        validate_os(&spec.program, "program")?;
        validate_os(spec.cwd.as_os_str(), "cwd")?;
        for arg in &spec.args {
            validate_os(arg, "argv values")?;
        }
        for key in spec
            .env_removals
            .iter()
            .chain(spec.env_overrides.iter().map(|(key, _)| key))
        {
            if key.is_empty() || key.as_bytes().contains(&b'=') {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "environment names must not be empty or contain '='",
                ));
            }
            validate_os(key, "environment names")?;
        }
        for (_, value) in &spec.env_overrides {
            validate_os(value, "environment values")?;
        }
        Ok(())
    }

    fn stdio(mode: StdioMode) -> Stdio {
        match mode {
            StdioMode::Null => Stdio::null(),
            StdioMode::Pipe => Stdio::piped(),
        }
    }

    fn signal_group(pgid: i32, signal: i32) -> io::Result<()> {
        // SAFETY: `kill` is one process-control call with scalar inputs and no memory access. A
        // negative pid addresses the process group that `process_group(0)` created.
        let result = unsafe { libc::kill(-pgid, signal) };
        if result == 0 {
            return Ok(());
        }
        let err = io::Error::last_os_error();
        if err.raw_os_error() == Some(libc::ESRCH) {
            Ok(())
        } else {
            Err(err)
        }
    }

    fn group_exists(pgid: i32) -> bool {
        // SAFETY: signal 0 performs the liveness check only; a negative pid addresses the
        // process group. No memory is passed or kept.
        let result = unsafe { libc::kill(-pgid, 0) };
        if result == 0 {
            return true;
        }
        io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
    }

    pub fn spawn(spec: &ProcessSpec) -> io::Result<ContainedChild> {
        validate_spec(spec)?;
        let mut cmd = Command::new(&spec.program);
        cmd.args(&spec.args)
            .current_dir(&spec.cwd)
            .stdin(stdio(spec.stdin))
            .stdout(stdio(spec.stdout))
            .stderr(stdio(spec.stderr))
            .process_group(0);
        for key in &spec.env_removals {
            cmd.env_remove(key);
        }
        for (key, value) in &spec.env_overrides {
            cmd.env(key, value);
        }
        // The parent's `PWD` would name the parent's folder; a child must see its own.
        cmd.env("PWD", &spec.cwd).env_remove("OLDPWD");
        let mut child = cmd.spawn()?;
        let pgid = child.id() as i32;
        let stdin = child
            .stdin
            .take()
            .map(|pipe| File::from(OwnedFd::from(pipe)));
        let stdout = child
            .stdout
            .take()
            .map(|pipe| File::from(OwnedFd::from(pipe)));
        let stderr = child
            .stderr
            .take()
            .map(|pipe| File::from(OwnedFd::from(pipe)));
        Ok(ContainedChild {
            child,
            pgid,
            stdin,
            stdout,
            stderr,
            terminated: false,
        })
    }

    /// Parent-owned master side of a Unix terminal PTY.
    pub struct TerminalMaster {
        inner: Box<dyn portable_pty::MasterPty + Send>,
    }

    impl TerminalMaster {
        pub fn try_clone_reader(&self) -> io::Result<Box<dyn io::Read + Send>> {
            self.inner
                .try_clone_reader()
                .map_err(|err| io::Error::other(err.to_string()))
        }

        pub fn take_writer(&mut self) -> io::Result<Box<dyn io::Write + Send>> {
            self.inner
                .take_writer()
                .map_err(|err| io::Error::other(err.to_string()))
        }

        pub fn resize(&self, size: TerminalPtySize) -> io::Result<()> {
            self.inner
                .resize(portable_pty::PtySize {
                    rows: size.rows,
                    cols: size.cols,
                    pixel_width: 0,
                    pixel_height: 0,
                })
                .map_err(|err| io::Error::other(err.to_string()))
        }
    }

    /// The Unix shell process created as the PTY session and process-group leader.
    pub struct TerminalChild {
        inner: Box<dyn portable_pty::Child + Send + Sync>,
        pid: u32,
    }

    impl TerminalChild {
        pub fn process_id(&self) -> u32 {
            self.pid
        }

        pub fn try_wait(&mut self) -> io::Result<Option<TerminalExit>> {
            self.inner.try_wait().map(|status| {
                status.map(|status| TerminalExit {
                    code: status.exit_code(),
                    signal: status.signal().map(str::to_owned),
                })
            })
        }
    }

    /// Spawn a Unix terminal shell. `portable-pty` makes it a session and process-group leader
    /// as part of creation, so descendants are in the guard's group from their first instruction.
    pub fn spawn_terminal(
        spec: &ProcessSpec,
        size: TerminalPtySize,
    ) -> io::Result<(TerminalMaster, TerminalChild, TreeGuard)> {
        validate_spec(spec)?;
        let pair = native_pty_system()
            .openpty(portable_pty::PtySize {
                rows: size.rows,
                cols: size.cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|err| io::Error::other(err.to_string()))?;
        let mut command = portable_pty::CommandBuilder::new(&spec.program);
        for arg in &spec.args {
            command.arg(arg);
        }
        command.cwd(&spec.cwd);
        for key in &spec.env_removals {
            command.env_remove(key);
        }
        for (key, value) in &spec.env_overrides {
            command.env(key, value);
        }
        command.env("PWD", &spec.cwd);
        command.env_remove("OLDPWD");
        let child = pair
            .slave
            .spawn_command(command)
            .map_err(|err| io::Error::other(err.to_string()))?;
        drop(pair.slave);
        let pid = child
            .process_id()
            .ok_or_else(|| io::Error::other("PTY child has no process id"))?;
        let tree = adopt(pid)?;
        Ok((
            TerminalMaster { inner: pair.master },
            TerminalChild { inner: child, pid },
            tree,
        ))
    }

    /// A process-group guard for an already-started PTY shell.
    pub struct TreeGuard {
        pid: i32,
        terminated: bool,
    }

    impl TreeGuard {
        /// The shell plus its direct children. The foreground command is a direct child.
        pub fn active_processes(&self) -> u32 {
            if !process_exists(self.pid) {
                return 0;
            }
            1 + direct_child_count(self.pid) as u32
        }

        /// SIGTERM the group, wait up to `grace`, then SIGKILL it. Repeating is a no-op.
        pub fn terminate_tree(&mut self, grace: Duration) -> io::Result<()> {
            if self.terminated {
                return Ok(());
            }
            signal_group(self.pid, libc::SIGTERM)?;
            let start = Instant::now();
            while start.elapsed() < grace && group_exists(self.pid) {
                sleep(Duration::from_millis(10));
            }
            if group_exists(self.pid) {
                signal_group(self.pid, libc::SIGKILL)?;
            }
            self.terminated = true;
            Ok(())
        }
    }

    impl Drop for TreeGuard {
        fn drop(&mut self) {
            if !self.terminated {
                let _ = signal_group(self.pid, libc::SIGKILL);
            }
        }
    }

    /// Adopt an existing PTY shell. `portable-pty` makes the shell a session and process-group
    /// leader, so its process id is also its group id on Unix.
    pub fn adopt(pid: u32) -> io::Result<TreeGuard> {
        if pid == 0 || pid > i32::MAX as u32 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "pid is out of range",
            ));
        }
        Ok(TreeGuard {
            pid: pid as i32,
            terminated: false,
        })
    }

    fn process_exists(pid: i32) -> bool {
        // SAFETY: signal 0 performs only the process-existence check; pid is scalar input and no
        // memory is passed or kept.
        let result = unsafe { libc::kill(pid, 0) };
        if result == 0 {
            return true;
        }
        io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
    }

    #[cfg(target_os = "macos")]
    fn direct_child_count(pid: i32) -> usize {
        let mut pids = vec![0 as libc::pid_t; 4096];
        // SAFETY: `pids` is a valid mutable buffer of the exact byte length passed. The call
        // writes only pid values into it and returns bytes written.
        let written = unsafe {
            libc::proc_listchildpids(
                pid,
                pids.as_mut_ptr().cast::<std::ffi::c_void>(),
                (pids.len() * size_of::<libc::pid_t>()) as i32,
            )
        };
        if written <= 0 {
            return 0;
        }
        let count = (written as usize) / size_of::<libc::pid_t>();
        pids.iter().take(count).filter(|pid| **pid != 0).count()
    }

    #[cfg(target_os = "linux")]
    fn direct_child_count(pid: i32) -> usize {
        let mut count = 0;
        let Ok(entries) = std::fs::read_dir("/proc") else {
            return 0;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Ok(bytes) = std::fs::read(entry.path().join("stat")) else {
                continue;
            };
            let Ok(text) = String::from_utf8(bytes) else {
                continue;
            };
            let Some(end_comm) = text.rfind(')') else {
                continue;
            };
            let parent = text[end_comm..]
                .split_whitespace()
                .nth(2)
                .and_then(|value| value.parse::<i32>().ok());
            if parent == Some(pid) && name.to_string_lossy().parse::<i32>().is_ok() {
                count += 1;
            }
        }
        count
    }

    #[cfg(all(unix, not(any(target_os = "macos", target_os = "linux"))))]
    fn direct_child_count(_pid: i32) -> usize {
        0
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
    fn available_space_reports_space_for_an_existing_folder() {
        let dir =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/unit-tmp/os-space");
        std::fs::create_dir_all(&dir).unwrap();
        assert!(available_space(&dir).unwrap() > 0);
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
