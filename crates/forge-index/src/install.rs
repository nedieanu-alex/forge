//! On-demand CodeGraph installer. Construction and planning perform no network IO; only an
//! explicit `install*` call opens the pinned URL. Downloads, staging and extraction all stay
//! below the user-chosen destination.

use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

use forge_core::index::{IndexError, InstallPlan};
use forge_paths::DataDir;
use forge_paths::fence::ProcessFence;
use forge_paths::install_map::{InstallMap, InstallRecord, InstalledBy, NewInstall};
use forge_paths::resolve::is_on_system_drive;
use futures_util::StreamExt;
use ring::digest;

use crate::codegraph::smoke_version;
use crate::pins::{CODEGRAPH_VERSION, TargetPin, current_pin};

const PRODUCTION_BASE_URL: &str =
    "https://github.com/colbymchenry/codegraph/releases/download/v1.6.7";
const MAX_ARCHIVE_BYTES: u64 = 256 * 1024 * 1024;
const MAX_TAR_FILE_BYTES: u64 = 256 * 1024 * 1024;

/// Download source. `production()` is the pinned GitHub release; tests inject a loopback server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallSource {
    base_url: String,
}

impl InstallSource {
    /// The pinned GitHub release source. No network call is made.
    pub fn production() -> Self {
        InstallSource {
            base_url: PRODUCTION_BASE_URL.into(),
        }
    }

    /// A custom source for tests or a future reviewed mirror. HTTPS is required except for
    /// loopback HTTP, which exists for local fake release servers.
    pub fn new(base_url: impl Into<String>) -> Result<Self, IndexError> {
        let base_url = base_url.into();
        let parsed = reqwest::Url::parse(&base_url)
            .map_err(|err| IndexError::Refused(format!("invalid install source URL: {err}")))?;
        let loopback = parsed
            .host_str()
            .is_some_and(|host| host == "localhost" || host == "127.0.0.1" || host == "::1");
        if parsed.scheme() != "https" && !(parsed.scheme() == "http" && loopback) {
            return Err(IndexError::Refused(
                "install source must be HTTPS, or loopback HTTP in tests".into(),
            ));
        }
        Ok(InstallSource {
            base_url: base_url.trim_end_matches('/').to_owned(),
        })
    }

    fn url(&self, file: &str) -> String {
        format!("{}/{file}", self.base_url)
    }
}

/// User-confirmed install input.
#[derive(Debug, Clone)]
pub struct InstallOptions {
    /// User-chosen parent folder.
    pub dest: PathBuf,
    /// Version shown to the user. It must equal the source pin.
    pub version: String,
    /// Explicit confirmation for a system-drive destination.
    pub c_confirmed: bool,
    /// Who initiated the install.
    pub installed_by: InstalledBy,
}

/// Completed install.
#[derive(Debug, Clone)]
pub struct InstallOutcome {
    /// Plan that was executed.
    pub plan: InstallPlan,
    /// Final `codegraph-<version>` folder.
    pub install_dir: PathBuf,
    /// Located executable.
    pub binary: PathBuf,
    /// Install-map entry.
    pub record: InstallRecord,
    /// Whether an existing valid install was reused instead of downloading again.
    pub reused_existing: bool,
}

#[derive(Debug, Clone)]
struct PinSpec {
    file: String,
    size: u64,
    sha256: String,
}

impl From<&TargetPin> for PinSpec {
    fn from(pin: &TargetPin) -> Self {
        PinSpec {
            file: pin.file.into(),
            size: pin.size,
            sha256: pin.sha256.into(),
        }
    }
}

/// Build the user-visible install plan for the current target. Pure: no network or disk IO.
pub fn install_plan(dest: impl Into<PathBuf>) -> Result<InstallPlan, IndexError> {
    install_plan_from(&InstallSource::production(), dest)
}

/// Build an install plan against an explicit source. Pure: no network or disk IO.
pub fn install_plan_from(
    source: &InstallSource,
    dest: impl Into<PathBuf>,
) -> Result<InstallPlan, IndexError> {
    let pin = current_pin().ok_or_else(|| {
        IndexError::Refused("CodeGraph has no pinned build for this platform".into())
    })?;
    let dest = dest.into();
    validate_dest(&dest, true)?;
    Ok(InstallPlan {
        version: CODEGRAPH_VERSION.into(),
        url: source.url(pin.file),
        size: pin.size,
        dest,
        sha256: pin.sha256.into(),
    })
}

/// Install pinned CodeGraph from the production release.
pub async fn install_codegraph(
    data: &DataDir,
    options: InstallOptions,
) -> Result<InstallOutcome, IndexError> {
    let (source, pin) = production_source_and_pin()?;
    install_inner(data, &source, options, pin, None).await
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct InstallOverride {
    base_url: String,
    sha256: Option<String>,
    size: Option<u64>,
}

#[cfg(any(test, feature = "test-support"))]
fn install_override_enabled() -> bool {
    true
}

#[cfg(not(any(test, feature = "test-support")))]
fn install_override_enabled() -> bool {
    false
}

#[cfg(any(test, feature = "test-support"))]
fn env_install_override() -> Result<Option<InstallOverride>, IndexError> {
    let Ok(base_url) = std::env::var("FORGE_INDEX_INSTALL_SOURCE") else {
        return Ok(None);
    };
    let sha256 = std::env::var("FORGE_INDEX_INSTALL_SHA256").ok();
    let size = match std::env::var("FORGE_INDEX_INSTALL_SIZE") {
        Ok(size) => Some(size.parse().map_err(|_| {
            IndexError::Refused("FORGE_INDEX_INSTALL_SIZE is not a byte count".into())
        })?),
        Err(_) => None,
    };
    Ok(Some(InstallOverride {
        base_url,
        sha256,
        size,
    }))
}

#[cfg(not(any(test, feature = "test-support")))]
fn env_install_override() -> Result<Option<InstallOverride>, IndexError> {
    Ok(None)
}

fn resolve_source_and_pin(
    allow_override: bool,
    install_override: Option<InstallOverride>,
) -> Result<(InstallSource, PinSpec), IndexError> {
    let pin = current_pin().ok_or_else(|| {
        IndexError::Refused("CodeGraph has no pinned build for this platform".into())
    })?;
    let mut spec = PinSpec::from(pin);
    let mut source = InstallSource::production();
    if allow_override && let Some(install_override) = install_override {
        source = InstallSource::new(install_override.base_url)?;
        if let Some(sha256) = install_override.sha256 {
            spec.sha256 = sha256;
        }
        if let Some(size) = install_override.size {
            spec.size = size;
        }
    }
    Ok((source, spec))
}

/// The production source and pin. `FORGE_INDEX_INSTALL_SOURCE` (plus `_SHA256` and `_SIZE`)
/// exists only in test-support builds, where it retargets the download at a loopback fake
/// release server: the HTTPS-or-loopback rule still applies and the override is read per
/// install call. Production builds do not read those variables.
fn production_source_and_pin() -> Result<(InstallSource, PinSpec), IndexError> {
    resolve_source_and_pin(install_override_enabled(), env_install_override()?)
}

/// Install pinned CodeGraph from an explicit source. The network is touched only inside this
/// call, and only after validation succeeds.
pub async fn install_codegraph_from(
    data: &DataDir,
    source: &InstallSource,
    options: InstallOptions,
) -> Result<InstallOutcome, IndexError> {
    let pin = current_pin().ok_or_else(|| {
        IndexError::Refused("CodeGraph has no pinned build for this platform".into())
    })?;
    install_inner(data, source, options, PinSpec::from(pin), None).await
}

type SmokeHook = dyn Fn(&Path, &ProcessFence, &str) -> Result<(), IndexError> + Send + Sync;

async fn install_inner(
    data: &DataDir,
    source: &InstallSource,
    options: InstallOptions,
    pin: PinSpec,
    smoke_hook: Option<&SmokeHook>,
) -> Result<InstallOutcome, IndexError> {
    if options.version != CODEGRAPH_VERSION {
        return Err(IndexError::Refused(format!(
            "install version {} does not match the pinned version {CODEGRAPH_VERSION}",
            options.version
        )));
    }
    validate_dest(&options.dest, options.c_confirmed)?;
    std::fs::create_dir_all(&options.dest).map_err(|err| IndexError::io(&options.dest, &err))?;

    let final_dir = options.dest.join(format!("codegraph-{CODEGRAPH_VERSION}"));
    let staging_dir = options
        .dest
        .join(format!("codegraph-{CODEGRAPH_VERSION}.staging"));
    let download_dir = options.dest.join(".download");
    let part_path = download_dir.join(format!("{}.part", pin.file));
    let plan = InstallPlan {
        version: CODEGRAPH_VERSION.into(),
        url: source.url(&pin.file),
        size: pin.size,
        dest: options.dest.clone(),
        sha256: pin.sha256.clone(),
    };
    let fence = ProcessFence::for_data(data).map_err(paths_error)?;
    let smoke = |binary: &Path| -> Result<(), IndexError> {
        match smoke_hook {
            Some(hook) => hook(binary, &fence, CODEGRAPH_VERSION),
            None => smoke_version(binary, &fence, CODEGRAPH_VERSION),
        }
    };

    if final_dir.is_dir()
        && let Some(binary) = find_binary(&final_dir)
        && smoke(&binary).is_ok()
    {
        let record = record_install(data, &final_dir, &options.installed_by)?;
        return Ok(InstallOutcome {
            plan,
            install_dir: final_dir,
            binary,
            record,
            reused_existing: true,
        });
    }
    if final_dir.exists() {
        return Err(IndexError::Refused(format!(
            "{} exists but is not a valid pinned CodeGraph install",
            final_dir.display()
        )));
    }

    // Crash leftovers are recognizable because they use Forge's own `.part` and `.staging`
    // names below the chosen destination. Removing them before work makes a retry converge.
    remove_if_exists(&part_path)?;
    remove_if_exists(&staging_dir)?;
    std::fs::create_dir_all(&download_dir).map_err(|err| IndexError::io(&download_dir, &err))?;

    let downloaded = download_archive(source, &pin, &part_path).await;
    if let Err(err) = downloaded {
        let _ = remove_if_exists(&part_path);
        return Err(err);
    }
    let extracted = extract_archive(&part_path, &pin.file, &staging_dir)
        .and_then(|()| {
            find_binary(&staging_dir).ok_or_else(|| {
                // V1 unverified: exact archive layout and binary name per OS.
                IndexError::Backend("codegraph binary was not found in the archive".into())
            })
        })
        .and_then(|binary| {
            smoke(&binary)?;
            let relative = binary.strip_prefix(&staging_dir).map_err(|_| {
                IndexError::Backend("codegraph binary escaped its extraction folder".into())
            })?;
            std::fs::rename(&staging_dir, &final_dir)
                .map_err(|err| IndexError::io(&final_dir, &err))?;
            Ok((final_dir.join(relative), final_dir.clone()))
        });
    let _ = remove_if_exists(&part_path);
    let (binary, install_dir) = match extracted {
        Ok(done) => done,
        Err(err) => {
            let _ = remove_if_exists(&staging_dir);
            return Err(err);
        }
    };
    let record = record_install(data, &install_dir, &options.installed_by)?;
    Ok(InstallOutcome {
        plan,
        install_dir,
        binary,
        record,
        reused_existing: false,
    })
}

fn validate_dest(dest: &Path, c_confirmed: bool) -> Result<(), IndexError> {
    if !dest.is_absolute() {
        return Err(IndexError::Refused(
            "install destination must be absolute".into(),
        ));
    }
    if dest.parent().is_none()
        || dest
            .components()
            .all(|component| matches!(component, Component::Prefix(_) | Component::RootDir))
    {
        return Err(IndexError::Refused(
            "install destination must not be a drive root".into(),
        ));
    }
    if is_on_system_drive(dest) && !c_confirmed {
        return Err(IndexError::Refused(
            "install destination is on the system drive and was not explicitly confirmed".into(),
        ));
    }
    if dest.exists() && !dest.is_dir() {
        return Err(IndexError::Refused(
            "install destination exists but is not a folder".into(),
        ));
    }
    Ok(())
}

fn paths_error(err: forge_paths::PathsError) -> IndexError {
    IndexError::Refused(err.to_string())
}

fn record_install(
    data: &DataDir,
    install_dir: &Path,
    installed_by: &InstalledBy,
) -> Result<InstallRecord, IndexError> {
    let mut map = InstallMap::open(data).map_err(paths_error)?;
    map.record(NewInstall {
        name: "codegraph".into(),
        version: Some(CODEGRAPH_VERSION.into()),
        path: install_dir.to_path_buf(),
        installed_by: installed_by.clone(),
        project_root: None,
        user_chosen_location: true,
    })
    .cloned()
    .map_err(paths_error)
}

/// Remove the files of a recorded CodeGraph install, then its InstallMap entry.
pub fn uninstall_codegraph(data: &DataDir, path: &Path) -> Result<bool, IndexError> {
    let mut map = InstallMap::open(data).map_err(paths_error)?;
    map.remove("codegraph", path).map_err(paths_error)
}

/// Move a recorded install to a user-chosen folder and update InstallMap. The target is the
/// new final install folder, not its parent.
pub fn move_codegraph(
    data: &DataDir,
    from: &Path,
    to: &Path,
    c_confirmed: bool,
) -> Result<InstallRecord, IndexError> {
    validate_dest(to, c_confirmed)?;
    let mut map = InstallMap::open(data).map_err(paths_error)?;
    let Some(old) = map
        .list()
        .iter()
        .find(|entry| entry.name == "codegraph" && entry.path == from)
        .cloned()
    else {
        return Err(IndexError::Refused(
            "the old install is not recorded in InstallMap".into(),
        ));
    };
    if to.exists() {
        return Err(IndexError::Refused(
            "move destination already exists".into(),
        ));
    }
    std::fs::rename(from, to).map_err(|err| IndexError::io(to, &err))?;
    map.forget("codegraph", from).map_err(paths_error)?;
    map.record(NewInstall {
        name: old.name,
        version: old.version,
        path: to.to_path_buf(),
        installed_by: old.installed_by,
        project_root: old.project_root,
        user_chosen_location: true,
    })
    .cloned()
    .map_err(paths_error)
}

async fn download_archive(
    source: &InstallSource,
    pin: &PinSpec,
    part_path: &Path,
) -> Result<(), IndexError> {
    if pin.size > MAX_ARCHIVE_BYTES {
        return Err(IndexError::Refused(
            "pinned archive is unreasonably large".into(),
        ));
    }
    let client = reqwest::Client::builder().build().map_err(|err| {
        IndexError::Backend(format!("HTTP client could not be constructed: {err}"))
    })?;
    let response = client
        .get(source.url(&pin.file))
        .send()
        .await
        .map_err(|err| IndexError::Backend(format!("download failed: {err}")))?
        .error_for_status()
        .map_err(|err| IndexError::Backend(format!("download failed: {err}")))?;
    let mut file =
        std::fs::File::create(part_path).map_err(|err| IndexError::io(part_path, &err))?;
    let mut hash = digest::Context::new(&digest::SHA256);
    let mut size = 0_u64;
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|err| IndexError::Backend(format!("download failed: {err}")))?;
        size = size.saturating_add(chunk.len() as u64);
        if size > MAX_ARCHIVE_BYTES {
            return Err(IndexError::Refused(
                "downloaded archive is too large".into(),
            ));
        }
        hash.update(&chunk);
        file.write_all(&chunk)
            .map_err(|err| IndexError::io(part_path, &err))?;
    }
    file.sync_all()
        .map_err(|err| IndexError::io(part_path, &err))?;
    drop(file);
    if size != pin.size {
        return Err(IndexError::Backend(format!(
            "downloaded size {size} does not match pinned size {}",
            pin.size
        )));
    }
    let digest = hex_lower(hash.finish().as_ref());
    if digest != pin.sha256 {
        return Err(IndexError::Backend(
            "downloaded archive SHA-256 does not match the reviewed pin".into(),
        ));
    }
    Ok(())
}

fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(char::from(HEX[usize::from(byte >> 4)]));
        out.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    out
}

fn remove_if_exists(path: &Path) -> Result<(), IndexError> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => {
            std::fs::remove_dir_all(path).map_err(|err| IndexError::io(path, &err))
        }
        Ok(_) => std::fs::remove_file(path).map_err(|err| IndexError::io(path, &err)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(IndexError::io(path, &err)),
    }
}

/// Locate the CodeGraph executable below a recorded install folder.
pub fn locate_binary(root: &Path) -> Option<PathBuf> {
    find_binary(root)
}

fn find_binary(root: &Path) -> Option<PathBuf> {
    find_binary_at(root, 0)
}

fn find_binary_at(dir: &Path, depth: u32) -> Option<PathBuf> {
    if depth > 6 {
        return None;
    }
    let wanted = if cfg!(windows) {
        "codegraph.exe"
    } else {
        "codegraph"
    };
    let mut entries = std::fs::read_dir(dir).ok()?.flatten().collect::<Vec<_>>();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in &entries {
        if entry.file_type().ok()?.is_file() && entry.file_name() == wanted {
            return Some(entry.path());
        }
    }
    for entry in &entries {
        if entry.file_type().ok()?.is_dir()
            && let Some(found) = find_binary_at(&entry.path(), depth + 1)
        {
            return Some(found);
        }
    }
    None
}

fn extract_archive(archive: &Path, file_name: &str, dest: &Path) -> Result<(), IndexError> {
    std::fs::create_dir_all(dest).map_err(|err| IndexError::io(dest, &err))?;
    if file_name.ends_with(".zip") {
        extract_zip(archive, dest)
    } else if file_name.ends_with(".tar.gz") || file_name.ends_with(".tgz") {
        extract_tar_gz(archive, dest)
    } else {
        Err(IndexError::Backend(
            "pinned archive is neither zip nor tar.gz".into(),
        ))
    }
}

fn safe_relative(raw: &str) -> Result<PathBuf, IndexError> {
    if raw.is_empty() || raw.starts_with('/') || raw.starts_with('\\') || raw.contains('\0') {
        return Err(IndexError::Refused(
            "archive contains an unsafe path".into(),
        ));
    }
    let mut out = PathBuf::new();
    let mut saw_component = false;
    for component in raw.split(['/', '\\']) {
        if component.is_empty() || component == "." {
            continue;
        }
        if component == ".."
            || component.contains(':')
            || component.chars().any(char::is_control)
            || is_device_name(component)
        {
            return Err(IndexError::Refused(
                "archive contains an unsafe path".into(),
            ));
        }
        saw_component = true;
        out.push(component);
    }
    if !saw_component {
        return Err(IndexError::Refused("archive contains an empty path".into()));
    }
    Ok(out)
}

fn is_device_name(component: &str) -> bool {
    let stem = component.split('.').next().unwrap_or(component);
    let upper = stem.to_ascii_uppercase();
    matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (upper.len() == 4
            && (upper.starts_with("COM") || upper.starts_with("LPT"))
            && upper.as_bytes().get(3).is_some_and(|b| b.is_ascii_digit()))
}

fn write_extracted_file(
    dest: &Path,
    relative: &Path,
    bytes: &[u8],
    unix_mode: Option<u32>,
) -> Result<(), IndexError> {
    let path = dest.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|err| IndexError::io(parent, &err))?;
    }
    std::fs::write(&path, bytes).map_err(|err| IndexError::io(&path, &err))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = unix_mode.unwrap_or(0o644);
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode))
            .map_err(|err| IndexError::io(&path, &err))?;
    }
    #[cfg(not(unix))]
    let _ = unix_mode;
    Ok(())
}

fn extract_zip(archive: &Path, dest: &Path) -> Result<(), IndexError> {
    let bytes = std::fs::read(archive).map_err(|err| IndexError::io(archive, &err))?;
    let eocd = find_zip_eocd(&bytes)?;
    if bytes.len() < eocd + 22 {
        return Err(IndexError::Backend("zip end record is truncated".into()));
    }
    let count = u16_le(&bytes, eocd + 10) as usize;
    let cd_size = u32_le(&bytes, eocd + 12) as usize;
    let cd_offset = u32_le(&bytes, eocd + 16) as usize;
    if count == 0
        || cd_offset
            .checked_add(cd_size)
            .is_none_or(|end| end > bytes.len())
    {
        return Err(IndexError::Backend(
            "zip central directory is invalid".into(),
        ));
    }
    let mut cursor = cd_offset;
    for _ in 0..count {
        if cursor.checked_add(46).is_none_or(|end| end > bytes.len())
            || u32_le(&bytes, cursor) != 0x0201_4b50
        {
            return Err(IndexError::Backend("zip central entry is invalid".into()));
        }
        let flags = u16_le(&bytes, cursor + 8);
        let method = u16_le(&bytes, cursor + 10);
        let compressed_size = u32_le(&bytes, cursor + 20) as usize;
        let uncompressed_size = u32_le(&bytes, cursor + 24) as usize;
        let name_len = u16_le(&bytes, cursor + 28) as usize;
        let extra_len = u16_le(&bytes, cursor + 30) as usize;
        let comment_len = u16_le(&bytes, cursor + 32) as usize;
        let external_attrs = u32_le(&bytes, cursor + 38);
        let local_offset = u32_le(&bytes, cursor + 42) as usize;
        let name_start = cursor + 46;
        let name_end = name_start
            .checked_add(name_len)
            .filter(|end| *end <= bytes.len())
            .ok_or_else(|| IndexError::Backend("zip file name is truncated".into()))?;
        if flags & 1 != 0 {
            return Err(IndexError::Refused(
                "encrypted zip entries are refused".into(),
            ));
        }
        let unix_mode = (external_attrs >> 16) & 0xffff;
        if unix_mode & 0xf000 == 0xa000 {
            return Err(IndexError::Refused("zip symlinks are refused".into()));
        }
        let raw_name = std::str::from_utf8(&bytes[name_start..name_end])
            .map_err(|_| IndexError::Refused("zip file name is not UTF-8".into()))?;
        let is_dir = raw_name.ends_with('/');
        let relative = safe_relative(raw_name)?;
        let local_end = local_offset
            .checked_add(30)
            .filter(|end| *end <= bytes.len())
            .ok_or_else(|| IndexError::Backend("zip local header is truncated".into()))?;
        if u32_le(&bytes, local_offset) != 0x0403_4b50 {
            return Err(IndexError::Backend("zip local header is invalid".into()));
        }
        let local_name_len = u16_le(&bytes, local_offset + 26) as usize;
        let local_extra_len = u16_le(&bytes, local_offset + 28) as usize;
        let data_start = local_end
            .checked_add(local_name_len)
            .and_then(|pos| pos.checked_add(local_extra_len))
            .filter(|end| *end <= bytes.len())
            .ok_or_else(|| IndexError::Backend("zip local data is truncated".into()))?;
        let data_end = data_start
            .checked_add(compressed_size)
            .filter(|end| *end <= bytes.len())
            .ok_or_else(|| IndexError::Backend("zip compressed data is truncated".into()))?;
        if !is_dir {
            if uncompressed_size as u64 > MAX_TAR_FILE_BYTES {
                return Err(IndexError::Refused("zip file is too large".into()));
            }
            let compressed = &bytes[data_start..data_end];
            let contents = match method {
                0 => compressed.to_vec(),
                8 => {
                    let mut out = Vec::with_capacity(uncompressed_size.min(1024 * 1024));
                    flate2::read::DeflateDecoder::new(compressed)
                        .take(MAX_TAR_FILE_BYTES + 1)
                        .read_to_end(&mut out)
                        .map_err(|err| IndexError::Backend(format!("zip deflate failed: {err}")))?;
                    out
                }
                _ => {
                    return Err(IndexError::Backend(format!(
                        "unsupported zip compression method {method}"
                    )));
                }
            };
            if contents.len() != uncompressed_size {
                return Err(IndexError::Backend(
                    "zip uncompressed size does not match its central directory".into(),
                ));
            }
            write_extracted_file(dest, &relative, &contents, Some(unix_mode))?;
        } else {
            let dir = dest.join(relative);
            std::fs::create_dir_all(&dir).map_err(|err| IndexError::io(&dir, &err))?;
        }
        cursor = name_end
            .checked_add(extra_len)
            .and_then(|pos| pos.checked_add(comment_len))
            .ok_or_else(|| IndexError::Backend("zip central entry is truncated".into()))?;
    }
    Ok(())
}

fn find_zip_eocd(bytes: &[u8]) -> Result<usize, IndexError> {
    if bytes.len() < 22 {
        return Err(IndexError::Backend("zip file is too short".into()));
    }
    let first = bytes.len() - 22;
    let last = first.saturating_sub(65_535);
    for pos in (last..=first).rev() {
        if bytes[pos..pos + 4] == [0x50, 0x4b, 0x05, 0x06] {
            return Ok(pos);
        }
    }
    Err(IndexError::Backend("zip end record was not found".into()))
}

fn u16_le(bytes: &[u8], pos: usize) -> u16 {
    u16::from_le_bytes([bytes[pos], bytes[pos + 1]])
}

fn u32_le(bytes: &[u8], pos: usize) -> u32 {
    u32::from_le_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]])
}

fn extract_tar_gz(archive: &Path, dest: &Path) -> Result<(), IndexError> {
    let file = std::fs::File::open(archive).map_err(|err| IndexError::io(archive, &err))?;
    let mut tar = flate2::read::GzDecoder::new(file);
    let mut long_name: Option<String> = None;
    loop {
        let mut header = [0_u8; 512];
        if tar.read_exact(&mut header).is_err() {
            return Err(IndexError::Backend("tar header is truncated".into()));
        }
        if header.iter().all(|byte| *byte == 0) {
            return Ok(());
        }
        let typeflag = header[156];
        let size = parse_octal(&header[124..136])?;
        if size > MAX_TAR_FILE_BYTES {
            return Err(IndexError::Refused("tar file is too large".into()));
        }
        let mode = parse_octal(&header[100..108]).unwrap_or(0o644) as u32;
        let mut name = parse_tar_name(&header);
        let mut body = vec![0_u8; size as usize];
        tar.read_exact(&mut body)
            .map_err(|err| IndexError::Backend(format!("tar body is truncated: {err}")))?;
        let padding = (512 - (size as usize % 512)) % 512;
        if padding > 0 {
            let mut pad = vec![0_u8; padding];
            tar.read_exact(&mut pad)
                .map_err(|err| IndexError::Backend(format!("tar padding is truncated: {err}")))?;
        }
        if typeflag == b'L' {
            long_name = Some(
                String::from_utf8(body)
                    .map_err(|_| IndexError::Refused("tar long name is not UTF-8".into()))?
                    .trim_end_matches('\0')
                    .to_owned(),
            );
            continue;
        }
        if typeflag == b'x'
            && let Some(path) = parse_pax_path(&body)
        {
            long_name = Some(path);
            continue;
        }
        if let Some(long) = long_name.take() {
            name = long;
        }
        match typeflag {
            b'0' | 0 => {
                let relative = safe_relative(&name)?;
                write_extracted_file(dest, &relative, &body, Some(mode))?;
            }
            b'5' => {
                let relative = safe_relative(&name)?;
                let dir = dest.join(relative);
                std::fs::create_dir_all(&dir).map_err(|err| IndexError::io(&dir, &err))?;
            }
            b'1' | b'2' => {
                return Err(IndexError::Refused("tar links are refused".into()));
            }
            _ => {}
        }
    }
}

fn parse_octal(bytes: &[u8]) -> Result<u64, IndexError> {
    let text = bytes
        .iter()
        .take_while(|byte| **byte != 0)
        .map(|byte| char::from(*byte))
        .collect::<String>();
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(0);
    }
    u64::from_str_radix(trimmed, 8)
        .map_err(|_| IndexError::Backend("tar numeric field is invalid".into()))
}

fn parse_tar_name(header: &[u8; 512]) -> String {
    let name = zero_terminated(&header[0..100]);
    let prefix = zero_terminated(&header[345..500]);
    if prefix.is_empty() {
        name
    } else {
        format!("{prefix}/{name}")
    }
}

fn zero_terminated(bytes: &[u8]) -> String {
    let end = bytes
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).into_owned()
}

fn parse_pax_path(body: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(body).ok()?;
    for record in text.split('\n') {
        if let Some((_, value)) = record.split_once(" path=") {
            return Some(value.trim_end_matches('\0').to_owned());
        }
        if let Some(value) = record.strip_prefix("path=") {
            return Some(value.trim_end_matches('\0').to_owned());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use forge_paths::install_map::InstalledBy;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    fn pin_for(bytes: &[u8]) -> PinSpec {
        let digest = digest::digest(&digest::SHA256, bytes);
        PinSpec {
            file: current_pin().expect("pin").file.into(),
            size: bytes.len() as u64,
            sha256: hex_lower(digest.as_ref()),
        }
    }

    fn options(dest: &Path) -> InstallOptions {
        InstallOptions {
            dest: dest.to_path_buf(),
            version: CODEGRAPH_VERSION.into(),
            c_confirmed: false,
            installed_by: InstalledBy::Forge,
        }
    }

    fn data_dir(root: &Path) -> DataDir {
        DataDir::from_flag(&root.join("data")).expect("data")
    }

    fn no_smoke(_bin: &Path, _fence: &ProcessFence, _version: &str) -> Result<(), IndexError> {
        Ok(())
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

    fn test_archive() -> Vec<u8> {
        let binary = if cfg!(windows) {
            "codegraph.exe"
        } else {
            "codegraph"
        };
        if current_pin().expect("pin").file.ends_with(".zip") {
            zip_bytes(&[(binary, b"fake codegraph 1.6.7", 0o755)])
        } else {
            tar_gz_bytes(&[(binary, b"fake codegraph 1.6.7", 0o755)])
        }
    }

    #[test]
    fn release_ignores_install_source_env_override() {
        let pin = current_pin().expect("pin");
        let ignored = InstallOverride {
            base_url: "http://127.0.0.1:1".into(),
            sha256: Some("0".repeat(64)),
            size: Some(1),
        };
        let (source, spec) = resolve_source_and_pin(false, Some(ignored)).expect("production pin");
        assert_eq!(source.base_url, PRODUCTION_BASE_URL);
        assert_eq!(spec.sha256, pin.sha256);
        assert_eq!(spec.size, pin.size);
    }

    #[tokio::test]
    async fn install_from_local_server_verifies_sha256() {
        let archive = test_archive();
        let pin = pin_for(&archive);
        let (base, hits) = fake_server(archive).await;
        let source = InstallSource::new(base).expect("source");
        let temp = tempfile::tempdir().expect("temp");
        let dest = temp.path().join("chosen");
        let data = data_dir(temp.path());
        let outcome = install_inner(&data, &source, options(&dest), pin.clone(), Some(&no_smoke))
            .await
            .expect("install");
        assert_eq!(hits.load(Ordering::SeqCst), 1);
        assert!(outcome.binary.is_file());
        assert!(outcome.install_dir.is_dir());
        assert!(!outcome.reused_existing);

        let second = install_inner(&data, &source, options(&dest), pin, Some(&no_smoke))
            .await
            .expect("idempotent install");
        assert!(second.reused_existing);
        assert_eq!(hits.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn install_refuses_bad_checksum() {
        let archive = test_archive();
        let mut pin = pin_for(&archive);
        pin.sha256 = "0".repeat(64);
        let (base, _) = fake_server(archive).await;
        let source = InstallSource::new(base).expect("source");
        let temp = tempfile::tempdir().expect("temp");
        let dest = temp.path().join("chosen");
        let data = data_dir(temp.path());
        let err = install_inner(&data, &source, options(&dest), pin, Some(&no_smoke))
            .await
            .expect_err("bad checksum must fail");
        assert!(err.to_string().contains("SHA-256"), "{err}");
        assert!(
            !dest
                .join(".download")
                .join(format!("{}.part", current_pin().expect("pin").file))
                .exists()
        );
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn install_refuses_c_drive_without_confirm() {
        let temp = tempfile::tempdir().expect("temp");
        let data = data_dir(temp.path());
        let archive = test_archive();
        let pin = pin_for(&archive);
        let (base, hits) = fake_server(archive).await;
        let source = InstallSource::new(base).expect("source");
        let mut opts = options(Path::new(r"C:\forge-never-should-write"));
        opts.c_confirmed = false;
        let err = install_inner(&data, &source, opts, pin, Some(&no_smoke))
            .await
            .expect_err("system drive must be refused");
        assert!(err.to_string().contains("system drive"), "{err}");
        assert_eq!(hits.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn extract_is_zip_slip_safe() {
        let temp = tempfile::tempdir().expect("temp");
        let archive_path = temp.path().join("bad.zip");
        std::fs::write(&archive_path, zip_bytes(&[("../evil.txt", b"evil", 0o644)]))
            .expect("write zip");
        let err =
            extract_zip(&archive_path, &temp.path().join("out")).expect_err("zip slip must fail");
        assert!(err.to_string().contains("unsafe path"), "{err}");
        assert!(!temp.path().join("evil.txt").exists());
    }

    #[tokio::test]
    async fn install_records_installmap() {
        let archive = test_archive();
        let pin = pin_for(&archive);
        let (base, _) = fake_server(archive).await;
        let source = InstallSource::new(base).expect("source");
        let temp = tempfile::tempdir().expect("temp");
        let dest = temp.path().join("chosen");
        let data = data_dir(temp.path());
        let outcome = install_inner(&data, &source, options(&dest), pin, Some(&no_smoke))
            .await
            .expect("install");
        assert_eq!(outcome.record.name, "codegraph");
        assert_eq!(outcome.record.version.as_deref(), Some(CODEGRAPH_VERSION));
        assert_eq!(outcome.record.path, outcome.install_dir);
        assert!(outcome.record.user_chosen_location);
        let map = InstallMap::open(&data).expect("map");
        assert!(
            map.list()
                .iter()
                .any(|entry| entry.path == outcome.install_dir)
        );
    }

    #[tokio::test]
    async fn no_network_before_install_call() {
        let archive = test_archive();
        let (base, hits) = fake_server(archive).await;
        let source = InstallSource::new(base).expect("source");
        let temp = tempfile::tempdir().expect("temp");
        let pin = pin_for(&test_archive());
        let _plan = InstallPlan {
            version: CODEGRAPH_VERSION.into(),
            url: source.url(&pin.file),
            size: pin.size,
            dest: temp.path().join("chosen"),
            sha256: pin.sha256,
        };
        assert_eq!(hits.load(Ordering::SeqCst), 0);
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

    fn tar_gz_bytes(entries: &[(&str, &[u8], u32)]) -> Vec<u8> {
        let mut tar = Vec::new();
        for (name, body, mode) in entries {
            let mut header = [0_u8; 512];
            let name_bytes = name.as_bytes();
            header[..name_bytes.len()].copy_from_slice(name_bytes);
            write_octal(&mut header[100..108], u64::from(*mode));
            write_octal(&mut header[124..136], body.len() as u64);
            header[156] = b'0';
            header[257..262].copy_from_slice(b"ustar");
            header[148..156].copy_from_slice(b"        ");
            let checksum: u64 = header.iter().map(|byte| u64::from(*byte)).sum();
            write_octal(&mut header[148..156], checksum);
            tar.extend_from_slice(&header);
            tar.extend_from_slice(body);
            let padding = (512 - (body.len() % 512)) % 512;
            tar.extend_from_slice(&vec![0_u8; padding]);
        }
        tar.extend_from_slice(&[0_u8; 1024]);
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        encoder.write_all(&tar).expect("gzip write");
        encoder.finish().expect("gzip finish")
    }

    fn write_octal(field: &mut [u8], value: u64) {
        let text = format!("{:o}", value);
        let start = field.len() - 1 - text.len();
        let end = field.len() - 1;
        field[start..end].copy_from_slice(text.as_bytes());
        field[field.len() - 1] = 0;
    }

    #[test]
    fn sha256_hex_matches_known_vector() {
        let digest = digest::digest(&digest::SHA256, b"abc");
        assert_eq!(
            hex_lower(digest.as_ref()),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn zip_extracts_stored_file() {
        let temp = tempfile::tempdir().expect("temp");
        let zip = zip_bytes(&[("dir/codegraph.exe", b"bin", 0o755)]);
        let path = temp.path().join("good.zip");
        std::fs::write(&path, zip).expect("write");
        extract_zip(&path, &temp.path().join("out")).expect("extract");
        assert_eq!(
            std::fs::read(temp.path().join("out/dir/codegraph.exe")).expect("read"),
            b"bin"
        );
    }
}
