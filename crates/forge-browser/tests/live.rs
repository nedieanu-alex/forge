#![allow(clippy::expect_used, clippy::unwrap_used)]

#[cfg(windows)]
use std::ffi::OsString;
#[cfg(windows)]
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
use forge_browser::install::install_chrome_archive;
use forge_browser::launch::{launch_chrome, profile_dir};
#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
use forge_browser::pins::{CFT_VERSION, current_pin};
use forge_browser::{CdpEvent, CdpLink, CdpSession, WsCdpLink};
#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
use forge_core::ipc_browser::BrowserAdminReply;
#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
use forge_install::{InstallOptions, InstallSource};
#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
use forge_paths::DataDir;
use forge_paths::fence::ProcessFence;
#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
use forge_paths::install_map::InstalledBy;
use forge_paths::os::ContainedChild;
#[cfg(windows)]
use forge_paths::os::spawn_in_process_tree;
use forge_paths::project::ProjectDirs;
use futures_util::StreamExt;
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

fn required_path(name: &str) -> PathBuf {
    let value = std::env::var_os(name)
        .unwrap_or_else(|| panic!("set {name} before running this ignored live test"));
    PathBuf::from(value)
}

async fn byte_server(bytes: Arc<Vec<u8>>, content_type: &'static str) -> String {
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .await
        .expect("bind loopback");
    let port = listener.local_addr().expect("addr").port();
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let bytes = bytes.clone();
            tokio::spawn(async move {
                let mut request = vec![0_u8; 8192];
                let _ = socket.read(&mut request).await;
                let head = format!(
                    "HTTP/1.1 200 OK\r\ncontent-length: {}\r\ncontent-type: {content_type}\r\nconnection: close\r\n\r\n",
                    bytes.len()
                );
                let _ = socket.write_all(head.as_bytes()).await;
                let _ = socket.write_all(&bytes).await;
            });
        }
    });
    format!("http://127.0.0.1:{port}")
}

#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
#[tokio::test]
#[ignore = "installs the real Chrome archive"]
async fn live_installs_pinned_win64_archive() {
    let archive_path = required_path("FORGE_CFT_ARCHIVE");
    let dest = required_path("FORGE_CFT_INSTALL_DEST");
    let pin = current_pin().expect("current platform pin");
    assert_eq!(pin.platform, "win64");
    let bytes = Arc::new(std::fs::read(&archive_path).expect("read pinned archive"));
    assert_eq!(bytes.len() as u64, pin.size, "archive byte size");
    let base = byte_server(bytes, "application/octet-stream").await;
    let source = InstallSource::new(base).expect("loopback source");
    let temp = tempfile::tempdir().expect("temp");
    let data = DataDir::from_flag(&temp.path().join("data")).expect("data");
    let expected = dest
        .join(format!("chrome-for-testing-{CFT_VERSION}"))
        .join("chrome-win64")
        .join("chrome.exe");
    assert!(
        !expected.exists(),
        "live install destination must be empty so the hash check runs"
    );
    let outcome = install_chrome_archive(
        &data,
        &source,
        &pin.archive(),
        InstallOptions {
            dest: dest.clone(),
            version: CFT_VERSION.into(),
            c_confirmed: false,
            installed_by: InstalledBy::User,
        },
    )
    .await
    .expect("install pinned archive");
    let BrowserAdminReply::Installed { version, binary } = outcome else {
        panic!("install returned a non-install reply");
    };
    assert_eq!(version, CFT_VERSION);
    assert_eq!(binary, expected);
    assert!(binary.is_file());
    println!("installed_binary={}", binary.display());
}

async fn wait_for_devtools(profile: &Path, child: &mut ContainedChild) -> (u16, String) {
    let path = profile.join("DevToolsActivePort");
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if let Some(status) = child.try_wait().expect("poll chrome") {
            panic!("Chrome exited before CDP was ready: {status:?}");
        }
        if let Ok(text) = std::fs::read_to_string(&path) {
            let mut lines = text.lines();
            if let (Some(port), Some(ws_path)) = (lines.next(), lines.next())
                && let Ok(port) = port.parse::<u16>()
            {
                return (port, ws_path.to_owned());
            }
        }
        assert!(Instant::now() < deadline, "DevToolsActivePort timed out");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

fn event_is_session(event: &CdpEvent, session: &CdpSession) -> bool {
    event.session.as_ref() == Some(session)
}

#[cfg(windows)]
async fn probe_chrome_windows(fence: &ProcessFence, binary: &Path, pid: u32) -> String {
    let fence = fence.clone();
    let binary = binary.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let script = r##"
$ErrorActionPreference = 'Stop'
$binary = [System.IO.Path]::GetFullPath($env:FORGE_PROBE_BINARY)
$chromePid = [int]$env:FORGE_PROBE_PID
$code = @'
using System;
using System.Runtime.InteropServices;
public static class ForgeConsoleProbe {
    [DllImport("kernel32.dll")] public static extern bool FreeConsole();
    [DllImport("kernel32.dll")] public static extern bool AttachConsole(uint dwProcessId);
    [DllImport("kernel32.dll")] public static extern IntPtr GetConsoleWindow();
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hWnd);
}
'@
Add-Type -TypeDefinition $code
[ForgeConsoleProbe]::FreeConsole() | Out-Null
$console = 'absent'
if ([ForgeConsoleProbe]::AttachConsole([uint32]$chromePid)) {
    $hwnd = [ForgeConsoleProbe]::GetConsoleWindow()
    if ($hwnd -eq [IntPtr]::Zero) {
        $console = 'attached-no-window'
    } elseif ([ForgeConsoleProbe]::IsWindowVisible($hwnd)) {
        $console = 'visible'
    } else {
        $console = 'hidden'
    }
    [ForgeConsoleProbe]::FreeConsole() | Out-Null
}
$visible = 0
$count = 0
Get-CimInstance Win32_Process -Filter "Name = 'chrome.exe'" | ForEach-Object {
    if ($_.ExecutablePath -and [string]::Equals($_.ExecutablePath, $binary, [System.StringComparison]::OrdinalIgnoreCase)) {
        $count++
        try {
            $process = Get-Process -Id $_.ProcessId -ErrorAction Stop
            if ($process.MainWindowHandle -ne 0) { $visible++ }
        } catch {
        }
    }
}
Write-Output "console=$console"
Write-Output "visible_main_windows=$visible"
Write-Output "chrome_processes=$count"
"##;
        let args = vec![
            OsString::from("-NoProfile"),
            OsString::from("-NonInteractive"),
            OsString::from("-ExecutionPolicy"),
            OsString::from("Bypass"),
            OsString::from("-Command"),
            OsString::from(script),
        ];
        let mut spec = fence.process_spec("powershell.exe", args);
        spec.env_overrides.push((
            OsString::from("FORGE_PROBE_BINARY"),
            binary.as_os_str().to_os_string(),
        ));
        spec.env_overrides.push((
            OsString::from("FORGE_PROBE_PID"),
            OsString::from(pid.to_string()),
        ));
        let mut child = spawn_in_process_tree(&spec).expect("spawn PowerShell probe");
        drop(child.take_stdin());
        let status = child.wait().expect("wait for PowerShell probe");
        let mut stdout = String::new();
        if let Some(mut pipe) = child.take_stdout() {
            pipe.read_to_string(&mut stdout).expect("read probe stdout");
        }
        let mut stderr = String::new();
        if let Some(mut pipe) = child.take_stderr() {
            pipe.read_to_string(&mut stderr).expect("read probe stderr");
        }
        assert_eq!(status.code, Some(0), "probe stderr: {stderr}");
        stdout
    })
    .await
    .expect("probe task")
}

#[cfg(not(windows))]
async fn probe_chrome_windows(_fence: &ProcessFence, _binary: &Path, _pid: u32) -> String {
    "console=not-probed-on-this-os\nvisible_main_windows=not-probed\nchrome_processes=not-probed"
        .into()
}

fn probe_value<'a>(output: &'a str, key: &str) -> &'a str {
    output
        .lines()
        .find_map(|line| line.strip_prefix(key))
        .unwrap_or_else(|| panic!("probe output missing {key}: {output}"))
}

#[tokio::test]
#[ignore = "launches real Chrome"]
async fn live_chrome_headless_profile_cdp_frame_and_no_window() {
    let binary = required_path("FORGE_CFT_BINARY");
    assert!(
        binary.is_file(),
        "Chrome binary missing: {}",
        binary.display()
    );
    let temp = tempfile::tempdir().expect("temp");
    let project_root = temp.path().join("project");
    std::fs::create_dir_all(&project_root).expect("project");
    let project = ProjectDirs::open(&project_root).expect("project dirs");
    project.ensure().expect("project layout");
    let fence = ProcessFence::for_project(&project).expect("fence");
    let mut chrome = launch_chrome(&fence, &binary, &project_root).expect("launch Chrome");
    let profile = profile_dir(&project_root);
    assert!(profile.starts_with(project_root.join(".forge").join("browser")));
    let (port, ws_path) = wait_for_devtools(&profile, &mut chrome).await;
    assert!(profile.join("DevToolsActivePort").is_file());

    let probe = probe_chrome_windows(&fence, &binary, chrome.pid()).await;
    println!("{probe}");
    if cfg!(windows) {
        assert_ne!(probe_value(&probe, "console="), "visible");
        assert_eq!(probe_value(&probe, "visible_main_windows="), "0");
        assert_ne!(probe_value(&probe, "chrome_processes="), "0");
    }

    let link = WsCdpLink::connect(format!("ws://127.0.0.1:{port}{ws_path}"))
        .await
        .expect("connect CDP");
    let target = link
        .send(None, "Target.createTarget", json!({"url":"about:blank"}))
        .await
        .expect("create target");
    let target_id = target["targetId"].as_str().expect("target id");
    let attached = link
        .send(
            None,
            "Target.attachToTarget",
            json!({"targetId":target_id,"flatten":true}),
        )
        .await
        .expect("attach target");
    let session = CdpSession(attached["sessionId"].as_str().expect("session id").into());
    let mut events = link.events();
    link.send(Some(session.clone()), "Page.enable", json!({}))
        .await
        .expect("enable page domain");
    link.send(
        Some(session.clone()),
        "Page.startScreencast",
        json!({"format":"jpeg","quality":70}),
    )
    .await
    .expect("start screencast");

    let html = Arc::new(
        b"<!doctype html><title>Forge CDP fixture</title><body>Forge CDP fixture</body>".to_vec(),
    );
    let base = byte_server(html, "text/html").await;
    link.send(Some(session.clone()), "Page.navigate", json!({"url":base}))
        .await
        .expect("navigate fixture");

    let deadline = Instant::now() + Duration::from_secs(10);
    let mut saw_load = false;
    let mut frame_data_len = 0_usize;
    while Instant::now() < deadline && (!saw_load || frame_data_len == 0) {
        let event = tokio::time::timeout(Duration::from_millis(500), events.next())
            .await
            .ok()
            .flatten()
            .unwrap_or_else(|| CdpEvent {
                session: None,
                method: String::new(),
                params: serde_json::Value::Null,
            });
        if !event_is_session(&event, &session) {
            continue;
        }
        if event.method == "Page.loadEventFired" {
            saw_load = true;
        }
        if event.method == "Page.screencastFrame" {
            frame_data_len = event.params["data"].as_str().unwrap_or("").len();
            let screencast_session = event.params["sessionId"].clone();
            link.send(
                Some(session.clone()),
                "Page.screencastFrameAck",
                json!({"sessionId":screencast_session}),
            )
            .await
            .expect("ack screencast frame");
        }
    }
    assert!(saw_load, "fixture load event");
    assert!(
        frame_data_len > 100,
        "screencast frame data length {frame_data_len}"
    );

    let evaluated = link
        .send(
            Some(session.clone()),
            "Runtime.evaluate",
            json!({"expression":"document.title+'|'+document.body.innerText","returnByValue":true}),
        )
        .await
        .expect("evaluate fixture text");
    let text = evaluated["result"]["value"].as_str().unwrap_or("");
    assert!(text.contains("Forge CDP fixture"), "{text}");
    let _ = link
        .send(Some(session), "Page.stopScreencast", json!({}))
        .await;
    let _ = link.send(None, "Browser.close", json!({})).await;
    drop(link);

    let close_deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if chrome.try_wait().expect("poll Chrome close").is_some() {
            break;
        }
        if Instant::now() >= close_deadline {
            chrome
                .terminate_tree(Duration::from_secs(1))
                .expect("terminate Chrome tree");
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    println!("profile={}", profile.display());
    println!("cdp=navigate-load-screencast-frame-evaluate-ok");
}
