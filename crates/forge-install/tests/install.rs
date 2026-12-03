#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use forge_install::{
    ArchiveKind, InstallOptions, InstallSource, PinnedArchive, install_archive, install_plan,
};
use forge_paths::DataDir;
use forge_paths::install_map::InstalledBy;
use ring::digest;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

fn sha256_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let digest = digest::digest(&digest::SHA256, bytes);
    let mut out = String::new();
    for byte in digest.as_ref() {
        out.push(char::from(HEX[usize::from(byte >> 4)]));
        out.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    out
}

fn archive_for(bytes: &[u8], sha256: Option<String>) -> PinnedArchive {
    PinnedArchive {
        name: "fake-tool".into(),
        version: "1.0.0".into(),
        file: "fake-tool.zip".into(),
        size: bytes.len() as u64,
        sha256,
        unpacked_max: 1024 * 1024,
        kind: ArchiveKind::Zip,
        binary_rel: PathBuf::from("bin/tool"),
    }
}

fn options(dest: &Path) -> InstallOptions {
    InstallOptions {
        dest: dest.to_path_buf(),
        version: "1.0.0".into(),
        c_confirmed: false,
        installed_by: InstalledBy::Forge,
    }
}

fn data_dir(root: &Path) -> DataDir {
    DataDir::from_flag(&root.join("data")).expect("data")
}

async fn fake_server(bytes: Vec<u8>) -> (String, Arc<AtomicUsize>) {
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .await
        .expect("bind loopback");
    let port = listener.local_addr().expect("addr").port();
    let hits = Arc::new(AtomicUsize::new(0));
    let server_hits = hits.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            server_hits.fetch_add(1, Ordering::SeqCst);
            let bytes = bytes.clone();
            tokio::spawn(async move {
                let mut buf = vec![0_u8; 8192];
                let _ = socket.read(&mut buf).await;
                let head = format!(
                    "HTTP/1.1 200 OK\r\ncontent-length: {}\r\ncontent-type: application/octet-stream\r\nconnection: close\r\n\r\n",
                    bytes.len()
                );
                let _ = socket.write_all(head.as_bytes()).await;
                let _ = socket.write_all(&bytes).await;
            });
        }
    });
    (format!("http://127.0.0.1:{port}"), hits)
}

fn zip_bytes(entries: &[(&str, &[u8], u32)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, body, mode) in entries {
        let offset = out.len() as u32;
        push_u32(&mut out, 0x0403_4b50);
        push_u16(&mut out, 20);
        push_u16(&mut out, 0);
        push_u16(&mut out, 0);
        push_u16(&mut out, 0);
        push_u16(&mut out, 0);
        push_u32(&mut out, 0);
        push_u32(&mut out, body.len() as u32);
        push_u32(&mut out, body.len() as u32);
        push_u16(&mut out, name.len() as u16);
        push_u16(&mut out, 0);
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(body);

        push_u32(&mut central, 0x0201_4b50);
        push_u16(&mut central, 20);
        push_u16(&mut central, 20);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u32(&mut central, 0);
        push_u32(&mut central, body.len() as u32);
        push_u32(&mut central, body.len() as u32);
        push_u16(&mut central, name.len() as u16);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u32(&mut central, mode << 16);
        push_u32(&mut central, offset);
        central.extend_from_slice(name.as_bytes());
    }
    let cd_offset = out.len() as u32;
    let cd_size = central.len() as u32;
    out.extend_from_slice(&central);
    push_u32(&mut out, 0x0605_4b50);
    push_u16(&mut out, 0);
    push_u16(&mut out, 0);
    push_u16(&mut out, entries.len() as u16);
    push_u16(&mut out, entries.len() as u16);
    push_u32(&mut out, cd_size);
    push_u32(&mut out, cd_offset);
    push_u16(&mut out, 0);
    out
}

fn push_u16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn push_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn good_archive() -> Vec<u8> {
    zip_bytes(&[("bin/tool", b"fake tool", 0o100755)])
}

#[tokio::test]
async fn install_refuses_unpinned_hash() {
    let archive = good_archive();
    let (base, hits) = fake_server(archive.clone()).await;
    let source = InstallSource::new(base).expect("source");
    let temp = tempfile::tempdir().expect("temp");
    let data = data_dir(temp.path());
    let err = install_archive(
        &data,
        &source,
        &archive_for(&archive, None),
        options(&temp.path().join("chosen")),
        None,
    )
    .await
    .expect_err("unpinned hash must fail");
    assert!(
        err.to_string().contains("checksums are not pinned yet"),
        "{err}"
    );
    assert_eq!(hits.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn install_from_local_server_verifies_sha256() {
    let archive = good_archive();
    let pin = archive_for(&archive, Some(sha256_hex(&archive)));
    let (base, hits) = fake_server(archive).await;
    let source = InstallSource::new(base).expect("source");
    let temp = tempfile::tempdir().expect("temp");
    let dest = temp.path().join("chosen");
    let data = data_dir(temp.path());
    let outcome = install_archive(&data, &source, &pin, options(&dest), None)
        .await
        .expect("install");
    assert_eq!(hits.load(Ordering::SeqCst), 1);
    assert!(outcome.binary.is_file());
    assert!(!outcome.reused_existing);
    assert_eq!(outcome.record.name, "fake-tool");

    let second = install_archive(&data, &source, &pin, options(&dest), None)
        .await
        .expect("idempotent install");
    assert!(second.reused_existing);
    assert_eq!(hits.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn install_rejects_tampered_archive_and_zip_slip() {
    let archive = good_archive();
    let mut pin = archive_for(&archive, Some(sha256_hex(&archive)));
    pin.sha256 = Some("0".repeat(64));
    let (base, _) = fake_server(archive).await;
    let source = InstallSource::new(base).expect("source");
    let temp = tempfile::tempdir().expect("temp");
    let err = install_archive(
        &data_dir(temp.path()),
        &source,
        &pin,
        options(&temp.path().join("chosen")),
        None,
    )
    .await
    .expect_err("tampered archive must fail");
    assert!(err.to_string().contains("SHA-256"), "{err}");

    let bad = zip_bytes(&[
        ("../evil.txt", b"evil", 0o100644),
        ("bin/tool", b"tool", 0o100755),
    ]);
    let pin = archive_for(&bad, Some(sha256_hex(&bad)));
    let (base, _) = fake_server(bad).await;
    let source = InstallSource::new(base).expect("source");
    let temp = tempfile::tempdir().expect("temp");
    let err = install_archive(
        &data_dir(temp.path()),
        &source,
        &pin,
        options(&temp.path().join("chosen")),
        None,
    )
    .await
    .expect_err("zip slip must fail");
    assert!(err.to_string().contains("unsafe path"), "{err}");
    assert!(!temp.path().join("evil.txt").exists());
}

#[cfg(unix)]
#[tokio::test]
async fn install_keeps_inside_symlinks_rejects_escaping_ones() {
    let inside = zip_bytes(&[
        ("bin/tool", b"tool", 0o100755),
        ("bin/link", b"tool", 0o120777),
    ]);
    let pin = archive_for(&inside, Some(sha256_hex(&inside)));
    let (base, _) = fake_server(inside).await;
    let source = InstallSource::new(base).expect("source");
    let temp = tempfile::tempdir().expect("temp");
    let outcome = install_archive(
        &data_dir(temp.path()),
        &source,
        &pin,
        options(&temp.path().join("chosen")),
        None,
    )
    .await
    .expect("in-tree symlink install");
    let link = outcome.install_dir.join("bin/link");
    assert!(
        std::fs::symlink_metadata(&link)
            .expect("link")
            .file_type()
            .is_symlink()
    );
    let mode = std::fs::metadata(&outcome.binary)
        .expect("binary")
        .permissions();
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(mode.mode() & 0o111, 0o111);

    let escaping = zip_bytes(&[
        ("bin/tool", b"tool", 0o100755),
        ("bin/link", b"../../outside", 0o120777),
    ]);
    let pin = archive_for(&escaping, Some(sha256_hex(&escaping)));
    let (base, _) = fake_server(escaping).await;
    let source = InstallSource::new(base).expect("source");
    let temp = tempfile::tempdir().expect("temp");
    let err = install_archive(
        &data_dir(temp.path()),
        &source,
        &pin,
        options(&temp.path().join("chosen")),
        None,
    )
    .await
    .expect_err("escaping symlink must fail");
    assert!(err.to_string().contains("escapes"), "{err}");
}

#[cfg(windows)]
#[tokio::test]
async fn install_system_drive_needs_confirm() {
    let archive = good_archive();
    let pin = archive_for(&archive, Some(sha256_hex(&archive)));
    let (base, hits) = fake_server(archive).await;
    let source = InstallSource::new(base).expect("source");
    let temp = tempfile::tempdir().expect("temp");
    let mut opts = options(Path::new(r"C:\forge-never-should-write"));
    opts.c_confirmed = false;
    let err = install_archive(&data_dir(temp.path()), &source, &pin, opts, None)
        .await
        .expect_err("system drive must be refused");
    assert!(err.to_string().contains("system drive"), "{err}");
    assert_eq!(hits.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn no_network_before_install_call() {
    let archive = good_archive();
    let (base, hits) = fake_server(archive.clone()).await;
    let source = InstallSource::new(base).expect("source");
    let temp = tempfile::tempdir().expect("temp");
    let pin = archive_for(&archive, Some(sha256_hex(&archive)));
    let plan = install_plan(&source, &pin, temp.path().join("chosen")).expect("plan");
    assert_eq!(plan.version, "1.0.0");
    assert_eq!(hits.load(Ordering::SeqCst), 0);
}
