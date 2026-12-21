//! Installing an update: download, verify, unpack, swap, restart.
//!
//! Trust comes from one signed file. Every release carries `SHA256SUMS` and
//! `SHA256SUMS.minisig`, signed with the owner's private key (kept only in
//! GitHub's secrets). The program carries the matching public key. An archive
//! is installed only if (1) the signature on `SHA256SUMS` is valid for that
//! key and (2) the archive's SHA-256 is the one listed there. Anything else
//! leaves the installed program untouched.
//!
//! The pieces that touch files take paths, so they are tested on temporary
//! folders; [`install_update`] is the thin layer that points them at the
//! running program.

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use sha2::{Digest, Sha256};

use crate::{Asset, Release};

/// The owner's minisign public key. The matching secret key is the GitHub secret `UPDATE_SIGNING_KEY`
/// (see `docs/releasing.md`; `scripts/setup-update-key.sh` creates both). Until it has been created this
/// file is a placeholder and the app only links to the release page instead of installing.
pub const PUBLIC_KEY: &str = include_str!("../update-public-key.pub");

/// Has a real public key been committed?
pub fn has_public_key() -> bool {
    minisign_verify::PublicKey::decode(PUBLIC_KEY).is_ok()
}

/// Where release files are allowed to come from.
pub const DOWNLOAD_PREFIX: &str = "https://github.com/davidroberthoare/Nestle/releases/download/";

const SUMS_NAME: &str = "SHA256SUMS";
const SIG_NAME: &str = "SHA256SUMS.minisig";
/// No release archive is anywhere near this large; a bigger one is refused.
const MAX_ARCHIVE_BYTES: u64 = 400 * 1024 * 1024;
const MAX_SMALL_BYTES: u64 = 1024 * 1024;
/// Unpacked size limit (a decompression-bomb guard).
const MAX_UNPACKED_BYTES: u64 = 1024 * 1024 * 1024;

#[derive(Debug)]
pub enum InstallError {
    /// This system has no packaged build, or the release lacks one.
    Unsupported(String),
    Network(String),
    /// The signature, checksum or archive did not check out: nothing was installed.
    Untrusted(String),
    /// The install location can't be written to (installed system-wide, read-only disk image).
    NotWritable(PathBuf),
    /// macOS is running the app from a temporary read-only copy ("App
    /// Translocation": an app opened from a downloaded folder or a disk image).
    /// It must be dragged into Applications first.
    NeedsMove(PathBuf),
    Cancelled,
    Io(String),
}

impl std::fmt::Display for InstallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            InstallError::Unsupported(why) => write!(f, "This update can't be installed from inside the app: {why}"),
            InstallError::Network(why) => write!(f, "The download failed: {why}"),
            InstallError::Untrusted(why) => write!(f, "The download was not trusted, so nothing was installed: {why}"),
            InstallError::NotWritable(dir) => write!(
                f,
                "Nestle is installed somewhere this account can't change ({}). Download the new version from the release page instead.",
                dir.display()
            ),
            InstallError::NeedsMove(dir) => write!(
                f,
                "Nestle is running from a temporary place ({}). In Finder, drag Nestle.app into your Applications folder, open it from there, then update again.",
                dir.display()
            ),
            InstallError::Cancelled => write!(f, "Cancelled"),
            InstallError::Io(why) => write!(f, "Could not install the update: {why}"),
        }
    }
}

impl std::error::Error for InstallError {}

fn io(error: impl std::fmt::Display) -> InstallError {
    InstallError::Io(error.to_string())
}

// ---- Trust ---------------------------------------------------------------------

/// The trusted comment the release workflow signs into every release.
pub fn trusted_comment_for(tag: &str) -> String {
    format!("Nestle {tag}")
}

/// Check that `sig` is a valid signature of `sums` by the key in `public_key`,
/// and that it was made for this very release: the signed (trusted) comment
/// must be `expected_comment`. Without that, an older signed `SHA256SUMS`
/// could be replayed under a newer release.
pub fn verify_signature(
    public_key: &str,
    sums: &[u8],
    sig: &str,
    expected_comment: &str,
) -> Result<(), InstallError> {
    let key = minisign_verify::PublicKey::decode(public_key)
        .map_err(|e| InstallError::Untrusted(format!("the built-in public key is unreadable ({e})")))?;
    let signature = minisign_verify::Signature::decode(sig)
        .map_err(|e| InstallError::Untrusted(format!("the signature file is unreadable ({e})")))?;
    key.verify(sums, &signature, false)
        .map_err(|e| InstallError::Untrusted(format!("the signature does not match ({e})")))?;
    if signature.trusted_comment() != expected_comment {
        return Err(InstallError::Untrusted("the signature was made for a different release".into()));
    }
    Ok(())
}

/// The checksum listed for `name` in a `sha256sum`-style file.
pub fn expected_sha256(sums: &str, name: &str) -> Option<String> {
    sums.lines().find_map(|line| {
        let (hash, file) = line.split_once(char::is_whitespace)?;
        let file = file.trim().trim_start_matches('*');
        (file == name && hash.len() == 64 && hash.chars().all(|c| c.is_ascii_hexdigit()))
            .then(|| hash.to_ascii_lowercase())
    })
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// Check a downloaded archive against the signed list. The only way bytes get
/// from "downloaded" to "trusted".
pub fn verify_archive(
    public_key: &str,
    sums: &[u8],
    sig: &str,
    expected_comment: &str,
    name: &str,
    archive: &[u8],
) -> Result<(), InstallError> {
    verify_signature(public_key, sums, sig, expected_comment)?;
    let sums = std::str::from_utf8(sums).map_err(|_| InstallError::Untrusted("the checksum list is not text".into()))?;
    let want = expected_sha256(sums, name)
        .ok_or_else(|| InstallError::Untrusted(format!("{name} is not in the signed checksum list")))?;
    if sha256_hex(archive) != want {
        return Err(InstallError::Untrusted(format!("{name} does not match its signed checksum")));
    }
    Ok(())
}

// ---- Finding the right download ---------------------------------------------------

/// The archive made for this system, if there is one.
pub fn platform_archive_name() -> Option<&'static str> {
    if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        Some("nestle-linux-x86_64.tar.gz")
    } else if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
        Some("nestle-windows-x86_64.zip")
    } else if cfg!(target_os = "macos") {
        Some("nestle-macos-universal.zip")
    } else {
        None
    }
}

/// The three files an install needs from a release.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    /// The release's tag, which the signature must name.
    pub tag: String,
    pub archive: Asset,
    pub sums: Asset,
    pub sig: Asset,
}

pub fn plan_for(release: &Release, archive_name: Option<&str>) -> Result<Plan, InstallError> {
    let archive_name = archive_name
        .ok_or_else(|| InstallError::Unsupported("there is no build for this kind of computer".into()))?;
    let find = |name: &str| {
        release
            .assets
            .iter()
            .find(|a| a.name == name)
            .filter(|a| a.url.starts_with(DOWNLOAD_PREFIX))
            .cloned()
            .ok_or_else(|| InstallError::Unsupported(format!("this release has no {name}")))
    };
    Ok(Plan { tag: release.tag.clone(), archive: find(archive_name)?, sums: find(SUMS_NAME)?, sig: find(SIG_NAME)? })
}

/// Can this release be installed from inside the app on this system?
pub fn can_install(release: &Release) -> bool {
    let deb = std::env::current_exe().is_ok_and(|exe| is_deb_install(&exe));
    has_public_key() && plan_for(release, Some(archive_name_for(release, deb).as_str()).filter(|n| !n.is_empty())).is_ok()
}

// ---- Package (.deb) installs -----------------------------------------------------------

/// The package the release workflow builds (see `packaging/build-deb.sh`).
pub fn deb_name(release: &Release) -> String {
    format!("nestle_{}_amd64.deb", release.version)
}

/// Which download suits this install: the package for a package install, else the platform archive
/// (empty when there is none for this kind of computer).
fn archive_name_for(release: &Release, deb: bool) -> String {
    if deb { deb_name(release) } else { platform_archive_name().unwrap_or_default().to_string() }
}

/// Does dpkg's file list for our package (`list`) claim `exe`?
fn list_owns(list: &str, exe: &Path) -> bool {
    list.lines().any(|line| Path::new(line) == exe)
}

/// Was the running program installed by the `nestle` package? Then it lives in a root-owned folder and
/// must be updated by the package manager.
pub fn is_deb_install(exe: &Path) -> bool {
    if !cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        return false;
    }
    ["/var/lib/dpkg/info/nestle.list", "/var/lib/dpkg/info/nestle:amd64.list"]
        .iter()
        .any(|p| fs::read_to_string(p).is_ok_and(|list| list_owns(&list, exe)))
}

/// Run `dpkg -i` as administrator: `pkexec` shows the desktop's password prompt. Returns the exit code.
fn pkexec_dpkg(package: &Path) -> std::io::Result<Option<i32>> {
    Ok(std::process::Command::new("pkexec").arg("dpkg").arg("-i").arg(package).status()?.code())
}

/// Save the verified package in a private folder and hand it to `run`. The folder is removed afterwards,
/// except when the install could not be run, so that it can be done by hand.
fn install_deb(
    bytes: &[u8],
    name: &str,
    dir: &Path,
    run: &dyn Fn(&Path) -> std::io::Result<Option<i32>>,
) -> Result<(), InstallError> {
    // `create_dir` (not `_all`) fails if something is already there, so nobody else's folder is used.
    fs::create_dir(dir).map_err(io)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).map_err(io)?;
    }
    let package = dir.join(name);
    fs::write(&package, bytes).map_err(io)?;
    let by_hand = |why: String| InstallError::Io(format!("{why}. To install it yourself: sudo apt install {}", package.display()));
    let result = match run(&package) {
        Ok(Some(0)) => Ok(()),
        // pkexec: 126 = the prompt was dismissed, 127 = not authorised
        Ok(Some(126)) => Err(InstallError::Cancelled),
        Ok(Some(127)) => Err(by_hand("Permission was not granted".into())),
        Ok(code) => Err(by_hand(format!("The package manager failed (exit code {})", code.map_or("unknown".into(), |c| c.to_string())))),
        Err(e) => Err(by_hand(format!("Could not ask for administrator rights ({e})"))),
    };
    if matches!(result, Ok(()) | Err(InstallError::Cancelled)) {
        let _ = fs::remove_dir_all(dir);
    }
    result
}

// ---- Downloading -------------------------------------------------------------------

/// Download one file into memory, reporting `(bytes so far, total if known)`.
pub fn download(
    url: &str,
    limit: u64,
    progress: &dyn Fn(u64, Option<u64>),
    cancel: &AtomicBool,
) -> Result<Vec<u8>, InstallError> {
    if !url.starts_with(DOWNLOAD_PREFIX) {
        return Err(InstallError::Untrusted("the download address is not this project's releases".into()));
    }
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_connect(Some(std::time::Duration::from_secs(15)))
        .timeout_global(Some(std::time::Duration::from_secs(600)))
        .build()
        .into();
    let response = agent
        .get(url)
        .header("User-Agent", concat!("nestle/", env!("CARGO_PKG_VERSION")))
        .call()
        .map_err(|e| InstallError::Network(e.to_string()))?;
    let total = response.headers().get("content-length").and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<u64>().ok());
    if total.is_some_and(|t| t > limit) {
        return Err(InstallError::Untrusted("the file is larger than any release should be".into()));
    }
    let mut body = response.into_body().into_reader();
    let mut out = Vec::with_capacity(total.unwrap_or(0).min(limit) as usize);
    let mut chunk = [0u8; 64 * 1024];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(InstallError::Cancelled);
        }
        let n = body.read(&mut chunk).map_err(|e| InstallError::Network(e.to_string()))?;
        if n == 0 {
            break;
        }
        out.extend_from_slice(&chunk[..n]);
        if out.len() as u64 > limit {
            return Err(InstallError::Untrusted("the file is larger than any release should be".into()));
        }
        progress(out.len() as u64, total);
    }
    Ok(out)
}

/// Fetch the signed checksum list and the archive, and return the archive's
/// bytes only once they are verified.
pub fn download_verified(
    plan: &Plan,
    stage: &dyn Fn(&str),
    progress: &dyn Fn(u64, Option<u64>),
    cancel: &AtomicBool,
) -> Result<Vec<u8>, InstallError> {
    stage("Checking the signature…");
    let sums = download(&plan.sums.url, MAX_SMALL_BYTES, &|_, _| {}, cancel)?;
    let sig = download(&plan.sig.url, MAX_SMALL_BYTES, &|_, _| {}, cancel)?;
    let sig = String::from_utf8(sig).map_err(|_| InstallError::Untrusted("the signature file is not text".into()))?;
    let comment = trusted_comment_for(&plan.tag);
    verify_signature(PUBLIC_KEY, &sums, &sig, &comment)?;
    stage("Downloading…");
    let archive = download(&plan.archive.url, MAX_ARCHIVE_BYTES, progress, cancel)?;
    stage("Verifying…");
    verify_archive(PUBLIC_KEY, &sums, &sig, &comment, &plan.archive.name, &archive)?;
    Ok(archive)
}

// ---- Unpacking ---------------------------------------------------------------------

fn too_big() -> String {
    "the archive unpacks to an unreasonable size".into()
}

/// Unpack a release archive (`.tar.gz` or `.zip`) into `dest`, which must be
/// an empty or new folder. Links, absolute paths and `..` are refused. Returns
/// the single top-level folder inside, e.g. `nestle-linux-x86_64`.
pub fn unpack(archive: &[u8], name: &str, dest: &Path) -> Result<PathBuf, InstallError> {
    fs::create_dir_all(dest).map_err(io)?;
    if name.ends_with(".tar.gz") {
        let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(archive));
        let mut total = 0u64;
        for entry in tar.entries().map_err(io)? {
            let mut entry = entry.map_err(io)?;
            let kind = entry.header().entry_type();
            if !(kind.is_file() || kind.is_dir()) {
                return Err(InstallError::Untrusted("the archive contains a link or special file".into()));
            }
            // The header's size is only a claim; the bytes written count.
            let claimed = entry.header().size().unwrap_or(0);
            if total.saturating_add(claimed) > MAX_UNPACKED_BYTES {
                return Err(InstallError::Untrusted(too_big()));
            }
            // `unpack_in` refuses paths that would leave `dest`.
            if !entry.unpack_in(dest).map_err(io)? {
                return Err(InstallError::Untrusted("the archive tries to write outside its folder".into()));
            }
            total += claimed;
        }
    } else if name.ends_with(".zip") {
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(archive)).map_err(io)?;
        let mut total = 0u64;
        for i in 0..zip.len() {
            let mut file = zip.by_index(i).map_err(io)?;
            let Some(relative) = file.enclosed_name() else {
                return Err(InstallError::Untrusted("the archive tries to write outside its folder".into()));
            };
            if file.is_symlink() {
                return Err(InstallError::Untrusted("the archive contains a link".into()));
            }
            let target = dest.join(relative);
            if file.is_dir() {
                fs::create_dir_all(&target).map_err(io)?;
                continue;
            }
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).map_err(io)?;
            }
            let mut out = fs::File::create(&target).map_err(io)?;
            // Count what is really written, not what the entry says it holds:
            // one byte past the allowance is already too much.
            let allowance = MAX_UNPACKED_BYTES - total;
            let written = std::io::copy(&mut (&mut file).take(allowance + 1), &mut out).map_err(io)?;
            if written > allowance {
                return Err(InstallError::Untrusted(too_big()));
            }
            total += written;
            out.flush().map_err(io)?;
            #[cfg(unix)]
            if let Some(mode) = file.unix_mode() {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&target, fs::Permissions::from_mode(mode & 0o777)).map_err(io)?;
            }
        }
    } else {
        return Err(InstallError::Unsupported(format!("unknown archive type: {name}")));
    }
    let mut tops: Vec<PathBuf> = fs::read_dir(dest)
        .map_err(io)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect();
    if tops.len() != 1 || !tops[0].is_dir() {
        return Err(InstallError::Untrusted("the archive does not hold exactly one folder".into()));
    }
    Ok(tops.remove(0))
}

// ---- Swapping files ---------------------------------------------------------------

/// Is `dir` one of the places macOS runs a freshly downloaded app from: a
/// translocated copy (random read-only path) or a mounted disk image?
pub fn is_temporary_mac_location(dir: &Path) -> bool {
    let text = dir.to_string_lossy();
    text.contains("/AppTranslocation/") || text.starts_with("/Volumes/")
}

/// Is `dir` somewhere this account can create files?
pub fn can_write_to(dir: &Path) -> bool {
    let probe = dir.join(format!(".nestle-write-test-{}", std::process::id()));
    let ok = fs::File::create(&probe).is_ok();
    let _ = fs::remove_file(&probe);
    ok
}

/// Where the running program lives, and what kind of install it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Layout {
    /// A loose program file in a folder (Linux, Windows, or a macOS binary run directly).
    Loose { exe: PathBuf, dir: PathBuf },
    /// Inside a macOS `Nestle.app` bundle.
    MacBundle { bundle: PathBuf, exe: PathBuf },
}

impl Layout {
    pub fn detect(current_exe: &Path) -> Layout {
        // …/Nestle.app/Contents/MacOS/nestle-app
        let bundle = current_exe
            .parent()
            .and_then(Path::parent)
            .and_then(Path::parent)
            .filter(|b| b.extension().is_some_and(|e| e == "app"));
        match bundle {
            Some(bundle) if current_exe.parent().and_then(Path::file_name).is_some_and(|n| n == "MacOS") => {
                Layout::MacBundle { bundle: bundle.to_path_buf(), exe: current_exe.to_path_buf() }
            }
            _ => Layout::Loose {
                exe: current_exe.to_path_buf(),
                dir: current_exe.parent().map(Path::to_path_buf).unwrap_or_default(),
            },
        }
    }

    /// The folder files are replaced in. Staging happens here too, so every
    /// swap is a rename inside one file system.
    pub fn install_dir(&self) -> PathBuf {
        match self {
            Layout::Loose { dir, .. } => dir.clone(),
            Layout::MacBundle { bundle, .. } => bundle.parent().map(Path::to_path_buf).unwrap_or_default(),
        }
    }

    /// What to run to start the new version.
    pub fn restart_path(&self) -> PathBuf {
        match self {
            Layout::Loose { exe, .. } | Layout::MacBundle { exe, .. } => exe.clone(),
        }
    }
}

const EXTRA_PROGRAMS: [&str; 1] = ["nestle"];

fn exe_name(base: &str) -> String {
    if cfg!(windows) { format!("{base}.exe") } else { base.to_string() }
}

/// Replace `target` with `new`, keeping the old file as `<target>.old` so a
/// failed copy is undone. Works for a program that is currently running.
fn replace_file(target: &Path, new: &Path) -> Result<(), InstallError> {
    let old = old_name(target);
    let _ = fs::remove_file(&old);
    let had_old = target.exists();
    if had_old {
        fs::rename(target, &old).map_err(io)?;
    }
    if let Err(error) = fs::copy(new, target) {
        if had_old {
            let _ = fs::rename(&old, target);
        }
        return Err(io(error));
    }
    Ok(())
}

fn old_name(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".old");
    PathBuf::from(name)
}

/// Replace the macOS bundle with the new one, keeping the old as `<bundle>.old`.
fn swap_bundle(bundle: &Path, new_bundle: &Path) -> Result<(), InstallError> {
    let old = old_name(bundle);
    if old.exists() {
        fs::remove_dir_all(&old).map_err(io)?;
    }
    fs::rename(bundle, &old).map_err(io)?;
    if let Err(error) = fs::rename(new_bundle, bundle) {
        let _ = fs::rename(&old, bundle);
        return Err(io(error));
    }
    Ok(())
}

/// Put the unpacked `package` (the folder inside the archive) in place of the
/// installed program. `replace_running` swaps the running program's own file;
/// the real one is `self_replace::self_replace`, a test passes a stand-in.
pub fn swap_in(
    package: &Path,
    layout: &Layout,
    replace_running: &dyn Fn(&Path) -> std::io::Result<()>,
) -> Result<(), InstallError> {
    let install_dir = layout.install_dir();
    // Check the package before touching anything.
    match layout {
        Layout::MacBundle { .. } if !package.join("Nestle.app").is_dir() => {
            return Err(InstallError::Untrusted("the archive has no Nestle.app".into()));
        }
        Layout::Loose { .. } if !package.join(exe_name("nestle-app")).is_file() => {
            return Err(InstallError::Untrusted("the archive has no nestle program".into()));
        }
        _ => {}
    }
    // The command-line tool and MCP server travel with the app; update the
    // ones that are installed beside it. They go first, and the ones replaced
    // are remembered, so that if the main program then cannot be swapped the
    // companions go back and the install stays one consistent version.
    let mut replaced: Vec<PathBuf> = Vec::new();
    for base in EXTRA_PROGRAMS {
        let name = exe_name(base);
        let (new, target) = (package.join(&name), install_dir.join(&name));
        if new.is_file() && target.exists() {
            if let Err(error) = replace_file(&target, &new) {
                restore_files(&replaced);
                return Err(error);
            }
            replaced.push(target);
        }
    }
    let main = match layout {
        Layout::MacBundle { bundle, .. } => swap_bundle(bundle, &package.join("Nestle.app")),
        Layout::Loose { .. } => replace_running(&package.join(exe_name("nestle-app"))).map_err(io),
    };
    if let Err(error) = main {
        restore_files(&replaced);
        return Err(error);
    }
    Ok(())
}

/// Undo [`replace_file`] for each target: the saved `<target>.old` goes back.
fn restore_files(targets: &[PathBuf]) {
    for target in targets {
        let old = old_name(target);
        if old.exists() {
            let _ = fs::remove_file(target);
            let _ = fs::rename(&old, target);
        }
    }
}

/// Remove files an earlier update left behind (`*.old`) next to the program.
/// Call once at startup; failures are ignored.
pub fn clean_up_old_files(current_exe: &Path) {
    let layout = Layout::detect(current_exe);
    let dir = layout.install_dir();
    let mut candidates: Vec<PathBuf> = EXTRA_PROGRAMS.iter().map(|b| old_name(&dir.join(exe_name(b)))).collect();
    match &layout {
        Layout::MacBundle { bundle, .. } => {
            let old = old_name(bundle);
            if old.is_dir() {
                let _ = fs::remove_dir_all(old);
            }
        }
        Layout::Loose { exe, .. } => candidates.push(old_name(exe)),
    }
    for path in candidates {
        let _ = fs::remove_file(path);
    }
    // Staging folders from an update that was interrupted.
    if let Ok(entries) = fs::read_dir(&dir) {
        for entry in entries.flatten() {
            if entry.file_name().to_string_lossy().starts_with(".nestle-update-") {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
    }
}

/// What a finished install hands back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installed {
    pub restart_path: PathBuf,
}

/// The whole install: download and verify, unpack beside the program, swap.
/// Call from a background thread. `current_exe` must be taken *before* the
/// swap (on Linux the running file's path reads "(deleted)" afterwards).
pub fn install_update(
    release: &Release,
    current_exe: &Path,
    stage: &dyn Fn(&str),
    progress: &dyn Fn(u64, Option<u64>),
    cancel: &AtomicBool,
) -> Result<Installed, InstallError> {
    if is_deb_install(current_exe) {
        let plan = plan_for(release, Some(&deb_name(release)))?;
        let package = download_verified(&plan, stage, progress, cancel)?;
        if cancel.load(Ordering::Relaxed) {
            return Err(InstallError::Cancelled);
        }
        stage("Waiting for your password, then installing…");
        let unique = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!("nestle-update-{}-{unique}", std::process::id()));
        install_deb(&package, &plan.archive.name, &dir, &pkexec_dpkg)?;
        return Ok(Installed { restart_path: current_exe.to_path_buf() });
    }
    let plan = plan_for(release, platform_archive_name())?;
    let layout = Layout::detect(current_exe);
    let dir = layout.install_dir();
    if is_temporary_mac_location(&dir) {
        return Err(InstallError::NeedsMove(dir));
    }
    if !can_write_to(&dir) {
        return Err(InstallError::NotWritable(dir));
    }
    let archive = download_verified(&plan, stage, progress, cancel)?;
    if cancel.load(Ordering::Relaxed) {
        return Err(InstallError::Cancelled);
    }
    stage("Installing…");
    let staging = dir.join(format!(".nestle-update-{}", std::process::id()));
    let _ = fs::remove_dir_all(&staging);
    let result = unpack(&archive, &plan.archive.name, &staging)
        .and_then(|package| swap_in(&package, &layout, &|new| self_replace::self_replace(new)));
    let _ = fs::remove_dir_all(&staging);
    result?;
    Ok(Installed { restart_path: layout.restart_path() })
}

#[cfg(test)]
mod tests {
    #[test]
    fn translocated_and_disk_image_apps_are_recognised() {
        assert!(is_temporary_mac_location(Path::new("/private/var/folders/x/AppTranslocation/ABC/d/Nestle.app")));
        assert!(is_temporary_mac_location(Path::new("/Volumes/Nestle/Nestle.app")));
        assert!(!is_temporary_mac_location(Path::new("/Applications/Nestle.app")));
    }

    use super::*;
    use std::io::Cursor;

    /// A throwaway key pair, the public half in `.minisign` text form, and a
    /// signature over `message` made the way the release workflow does.
    fn sign(message: &[u8]) -> (String, String) {
        sign_as(message, TEST_COMMENT)
    }

    const TEST_COMMENT: &str = "Nestle v9.9.9";

    fn sign_as(message: &[u8], comment: &str) -> (String, String) {
        let pair = minisign::KeyPair::generate_unencrypted_keypair().unwrap();
        let public = pair.pk.to_box().unwrap().to_string();
        let sig = minisign::sign(Some(&pair.pk), &pair.sk, Cursor::new(message), Some(comment), None).unwrap();
        (public, sig.to_string())
    }

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("nestle-install-{tag}-{}-{}", std::process::id(), sha256_hex(tag.as_bytes())));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn tar_gz(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut builder = tar::Builder::new(Vec::new());
        for (name, body) in files {
            let mut header = tar::Header::new_gnu();
            header.set_size(body.len() as u64);
            header.set_mode(0o755);
            header.set_cksum();
            builder.append_data(&mut header, name, *body).unwrap();
        }
        let tar = builder.into_inner().unwrap();
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(&tar).unwrap();
        gz.finish().unwrap()
    }

    fn zip_of(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, body) in files {
            zip.start_file(*name, zip::write::SimpleFileOptions::default().unix_permissions(0o755)).unwrap();
            zip.write_all(body).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    // ---- trust -----------------------------------------------------------------

    #[test]
    fn a_good_signature_and_checksum_are_accepted() {
        let archive = b"pretend archive";
        let sums = format!("{}  nestle-linux-x86_64.tar.gz\n", sha256_hex(archive));
        let (public, sig) = sign(sums.as_bytes());
        verify_archive(&public, sums.as_bytes(), &sig, TEST_COMMENT, "nestle-linux-x86_64.tar.gz", archive).unwrap();
    }

    #[test]
    fn a_changed_archive_is_refused() {
        let sums = format!("{}  a.zip\n", sha256_hex(b"real"));
        let (public, sig) = sign(sums.as_bytes());
        let error = verify_archive(&public, sums.as_bytes(), &sig, TEST_COMMENT, "a.zip", b"tampered").unwrap_err();
        assert!(matches!(error, InstallError::Untrusted(_)), "{error}");
    }

    #[test]
    fn a_changed_checksum_list_is_refused() {
        let sums = format!("{}  a.zip\n", sha256_hex(b"real"));
        let (public, sig) = sign(sums.as_bytes());
        // An attacker swaps in their own file and rewrites the list to match.
        let forged = format!("{}  a.zip\n", sha256_hex(b"evil"));
        assert!(verify_archive(&public, forged.as_bytes(), &sig, TEST_COMMENT, "a.zip", b"evil").is_err());
    }

    #[test]
    fn a_signature_from_another_key_is_refused() {
        let sums = format!("{}  a.zip\n", sha256_hex(b"real"));
        let (_, sig_from_stranger) = sign(sums.as_bytes());
        let (owners_public, _) = sign(b"unrelated");
        assert!(verify_archive(&owners_public, sums.as_bytes(), &sig_from_stranger, TEST_COMMENT, "a.zip", b"real").is_err());
    }

    #[test]
    fn a_signature_made_for_another_release_is_refused() {
        let sums = format!("{}  a.zip\n", sha256_hex(b"real"));
        let (public, sig) = sign_as(sums.as_bytes(), "Nestle v0.1.0");
        assert!(verify_archive(&public, sums.as_bytes(), &sig, "Nestle v0.1.0", "a.zip", b"real").is_ok());
        let error = verify_archive(&public, sums.as_bytes(), &sig, "Nestle v0.2.0", "a.zip", b"real").unwrap_err();
        assert!(matches!(error, InstallError::Untrusted(_)));
        assert_eq!(trusted_comment_for("v0.2.0"), "Nestle v0.2.0");
    }

    #[test]
    fn an_archive_missing_from_the_list_is_refused() {
        let sums = format!("{}  other.zip\n", sha256_hex(b"x"));
        let (public, sig) = sign(sums.as_bytes());
        assert!(verify_archive(&public, sums.as_bytes(), &sig, TEST_COMMENT, "a.zip", b"x").is_err());
    }

    #[test]
    fn checksum_lines_are_read_like_sha256sum_writes_them() {
        let hash = "a".repeat(64);
        let text = format!("{hash}  one.zip\n{}  *two.zip\nnot-a-line\n", "B".repeat(64));
        assert_eq!(expected_sha256(&text, "one.zip"), Some(hash));
        assert_eq!(expected_sha256(&text, "two.zip"), Some("b".repeat(64)));
        assert_eq!(expected_sha256(&text, "three.zip"), None);
        assert_eq!(expected_sha256("zzzz  one.zip", "one.zip"), None, "a short or non-hex hash is not a checksum");
    }

    // ---- finding the download ---------------------------------------------------

    fn release_with(names: &[&str]) -> Release {
        Release {
            version: crate::Version::new(0, 2, 0),
            tag: "v0.2.0".into(),
            page_url: "https://github.com/davidroberthoare/Nestle/releases/tag/v0.2.0".into(),
            notes: String::new(),
            assets: names
                .iter()
                .map(|n| Asset { name: n.to_string(), url: format!("{DOWNLOAD_PREFIX}v0.2.0/{n}"), size: 1 })
                .collect(),
        }
    }

    #[test]
    fn a_plan_needs_the_archive_the_list_and_the_signature() {
        let all = release_with(&["a.zip", SUMS_NAME, SIG_NAME]);
        assert!(plan_for(&all, Some("a.zip")).is_ok());
        assert!(plan_for(&release_with(&["a.zip", SUMS_NAME]), Some("a.zip")).is_err(), "unsigned release");
        assert!(plan_for(&release_with(&[SUMS_NAME, SIG_NAME]), Some("a.zip")).is_err());
        assert!(plan_for(&all, None).is_err(), "no build for this system");
    }

    #[test]
    fn files_from_other_places_are_never_downloaded() {
        let mut release = release_with(&["a.zip", SUMS_NAME, SIG_NAME]);
        release.assets[0].url = "https://evil.example/a.zip".into();
        assert!(plan_for(&release, Some("a.zip")).is_err());
        let cancel = AtomicBool::new(false);
        assert!(matches!(
            download("http://github.com/davidroberthoare/Nestle/releases/download/x", 10, &|_, _| {}, &cancel),
            Err(InstallError::Untrusted(_))
        ));
    }

    // ---- unpacking ----------------------------------------------------------------

    #[test]
    fn a_tar_gz_unpacks_to_its_one_folder() {
        let dir = scratch("tar");
        let archive = tar_gz(&[("pkg/nestle", b"exe"), ("pkg/README.md", b"hi")]);
        let package = unpack(&archive, "x.tar.gz", &dir).unwrap();
        assert_eq!(package.file_name().unwrap(), "pkg");
        assert_eq!(fs::read(package.join("nestle")).unwrap(), b"exe");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_zip_unpacks_and_keeps_programs_executable() {
        let dir = scratch("zip");
        let archive = zip_of(&[("pkg/nestle", b"exe"), ("pkg/sub/file.txt", b"x")]);
        let package = unpack(&archive, "x.zip", &dir).unwrap();
        assert_eq!(fs::read(package.join("sub/file.txt")).unwrap(), b"x");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(package.join("nestle")).unwrap().permissions().mode() & 0o111, 0o111);
        }
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn archives_that_escape_their_folder_are_refused() {
        let dir = scratch("escape");
        let evil = zip_of(&[("../evil.txt", b"x"), ("pkg/a", b"y")]);
        assert!(matches!(unpack(&evil, "x.zip", &dir), Err(InstallError::Untrusted(_))));
        assert!(!dir.parent().unwrap().join("evil.txt").exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn an_archive_with_two_top_folders_or_none_is_refused() {
        let dir = scratch("tops");
        assert!(unpack(&zip_of(&[("a/x", b"1"), ("b/y", b"2")]), "x.zip", &dir).is_err());
        let dir2 = scratch("tops-loose");
        assert!(unpack(&zip_of(&[("loose.txt", b"1")]), "x.zip", &dir2).is_err());
        assert!(unpack(b"junk", "x.rar", &scratch("rar")).is_err());
        let _ = fs::remove_dir_all(dir);
        let _ = fs::remove_dir_all(dir2);
    }

    // ---- swapping -------------------------------------------------------------------

    #[test]
    fn layouts_are_recognised() {
        assert!(matches!(
            Layout::detect(Path::new("/Applications/Nestle.app/Contents/MacOS/nestle-app")),
            Layout::MacBundle { .. }
        ));
        let loose = Layout::detect(Path::new("/opt/nestle/nestle"));
        assert_eq!(loose.install_dir(), Path::new("/opt/nestle"));
        assert!(matches!(Layout::detect(Path::new("/x/Foo.app/nestle")), Layout::Loose { .. }));
    }

    #[test]
    fn a_loose_install_replaces_the_program_and_its_companions() {
        let root = scratch("loose");
        let (install, package) = (root.join("install"), root.join("package"));
        fs::create_dir_all(&install).unwrap();
        fs::create_dir_all(&package).unwrap();
        let exe = install.join(exe_name("nestle-app"));
        fs::write(&exe, "old app").unwrap();
        fs::write(install.join(exe_name("nestle")), "old cli").unwrap();
        // nestle-extra is not installed here, so it is not added.
        for (name, body) in [("nestle-app", "new app"), ("nestle", "new cli"), ("nestle-extra", "new extra")] {
            fs::write(package.join(exe_name(name)), body).unwrap();
        }
        let layout = Layout::detect(&exe);
        let exe_for_stand_in = exe.clone();
        swap_in(&package, &layout, &move |new| fs::copy(new, &exe_for_stand_in).map(|_| ())).unwrap();
        assert_eq!(fs::read_to_string(&exe).unwrap(), "new app");
        assert_eq!(fs::read_to_string(install.join(exe_name("nestle"))).unwrap(), "new cli");
        assert!(!install.join(exe_name("nestle-extra")).exists());
        assert_eq!(fs::read_to_string(old_name(&install.join(exe_name("nestle")))).unwrap(), "old cli");

        clean_up_old_files(&exe);
        assert!(!old_name(&install.join(exe_name("nestle"))).exists(), "leftovers are cleaned up");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_failed_replacement_leaves_the_old_program() {
        let root = scratch("failed");
        let (install, package) = (root.join("install"), root.join("package"));
        fs::create_dir_all(&install).unwrap();
        fs::create_dir_all(&package).unwrap();
        let exe = install.join(exe_name("nestle-app"));
        fs::write(&exe, "old app").unwrap();
        fs::write(package.join(exe_name("nestle-app")), "new app").unwrap();
        let error = swap_in(&package, &Layout::detect(&exe), &|_| Err(std::io::Error::other("disk full"))).unwrap_err();
        assert!(matches!(error, InstallError::Io(_)));
        assert_eq!(fs::read_to_string(&exe).unwrap(), "old app");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_failed_main_swap_puts_the_companions_back() {
        let root = scratch("companions");
        let (install, package) = (root.join("install"), root.join("package"));
        fs::create_dir_all(&install).unwrap();
        fs::create_dir_all(&package).unwrap();
        let exe = install.join(exe_name("nestle-app"));
        let cli = install.join(exe_name("nestle"));
        fs::write(&exe, "old app").unwrap();
        fs::write(&cli, "old cli").unwrap();
        fs::write(package.join(exe_name("nestle-app")), "new app").unwrap();
        fs::write(package.join(exe_name("nestle")), "new cli").unwrap();
        let error = swap_in(&package, &Layout::detect(&exe), &|_| Err(std::io::Error::other("busy"))).unwrap_err();
        assert!(matches!(error, InstallError::Io(_)));
        assert_eq!(fs::read_to_string(&exe).unwrap(), "old app");
        assert_eq!(fs::read_to_string(&cli).unwrap(), "old cli", "the companion is back too");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_mac_bundle_is_swapped_and_the_old_one_kept_until_cleanup() {
        let root = scratch("mac");
        let bundle = root.join("Nestle.app");
        let exe = bundle.join("Contents/MacOS/nestle-app");
        fs::create_dir_all(exe.parent().unwrap()).unwrap();
        fs::write(&exe, "old").unwrap();
        let package = root.join("package");
        let new_exe = package.join("Nestle.app/Contents/MacOS/nestle-app");
        fs::create_dir_all(new_exe.parent().unwrap()).unwrap();
        fs::write(&new_exe, "new").unwrap();

        let layout = Layout::detect(&exe);
        assert_eq!(layout.install_dir(), root);
        swap_in(&package, &layout, &|_| unreachable!("a bundle never uses the running-file swap")).unwrap();
        assert_eq!(fs::read_to_string(&exe).unwrap(), "new");
        assert_eq!(fs::read_to_string(old_name(&bundle).join("Contents/MacOS/nestle-app")).unwrap(), "old");
        clean_up_old_files(&exe);
        assert!(!old_name(&bundle).exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_folder_that_cannot_be_written_is_detected() {
        let root = scratch("ro");
        assert!(can_write_to(&root));
        assert!(!can_write_to(&root.join("does-not-exist")));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_package_install_is_recognised_from_dpkgs_file_list() {
        let list = "/.\n/usr\n/usr/bin\n/usr/bin/nestle\n/usr/bin/nestle-app\n";
        assert!(list_owns(list, Path::new("/usr/bin/nestle-app")));
        assert!(!list_owns(list, Path::new("/home/me/nestle/nestle-app")));
    }

    #[test]
    fn a_package_install_downloads_the_deb() {
        let release = release_with(&[]);
        assert_eq!(archive_name_for(&release, true), format!("nestle_{}_amd64.deb", release.version));
    }

    #[test]
    fn the_package_is_handed_over_and_cleaned_up() {
        let root = scratch("deb");
        let ok = root.join("ok");
        install_deb(b"deb", "n.deb", &ok, &|p| {
            assert_eq!(fs::read(p).unwrap(), b"deb");
            Ok(Some(0))
        })
        .unwrap();
        assert!(!ok.exists());
        let dismissed = root.join("dismissed");
        assert!(matches!(install_deb(b"deb", "n.deb", &dismissed, &|_| Ok(Some(126))), Err(InstallError::Cancelled)));
        assert!(!dismissed.exists());
        let failed = root.join("failed");
        let error = install_deb(b"deb", "n.deb", &failed, &|_| Ok(Some(1))).unwrap_err();
        assert!(error.to_string().contains("sudo apt install"), "{error}");
        assert!(failed.join("n.deb").is_file(), "kept so it can be installed by hand");
        assert!(install_deb(b"deb", "n.deb", &failed, &|_| Ok(Some(0))).is_err(), "an existing folder is refused");
        let _ = fs::remove_dir_all(root);
    }
}
