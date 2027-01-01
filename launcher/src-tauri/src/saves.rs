//! Read-only discovery and staged replacement on the active save volume.
//! Wave 8O from tequila-smooth. Adapted from VODKA v0.8.0 / larp-more-better v0.7.0, GPL-3.0-or-later.
//! The command layer serializes access and requires a stopped game for replacements.

use anyhow::{Context, Result, ensure};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs, io,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const TITLE: &str = "7952987A";
const BACKUP: &str = "saves-backup-";

#[derive(Default, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Stats {
    story_slots: usize,
    total_files: usize,
    total_bytes: u64,
    newest_unix: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UniversalSaveSource {
    saves_dir: PathBuf,
    display_path: String,
    port_kind: &'static str,
    label: String,
    #[serde(flatten)]
    stats: Stats,
    has_existing_target_saves: bool,
}

#[derive(Serialize)]
pub struct Backup {
    name: String,
    automatic: bool,
    #[serde(flatten)]
    stats: Stats,
}

#[derive(Serialize)]
pub struct Scan {
    active: Stats,
    sources: Vec<UniversalSaveSource>,
    // Let Browse highlight an already auto-detected source.
    selected: Vec<PathBuf>,
}

fn unix(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub(crate) fn linked(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0 // includes junctions
    }
    #[cfg(not(windows))]
    meta.is_symlink()
}

fn directory(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            ensure!(
                meta.is_dir() && !linked(&meta),
                "Expected a regular directory at {}",
                path.display()
            );
            Ok(true)
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

fn walk(root: &Path, copy_to: Option<&Path>) -> Result<Stats> {
    visit_tree(root, copy_to, None)
}

fn visit_tree(root: &Path, copy_to: Option<&Path>, mut signature: Option<&mut Sha256>) -> Result<Stats> {
    let mut stats = Stats::default();
    let mut pending = vec![(root.to_owned(), copy_to.map(Path::to_owned))];
    while let Some((dir, dest)) = pending.pop() {
        let mut entries = fs::read_dir(&dir)?.collect::<io::Result<Vec<_>>>()?;
        if signature.is_some() {
            entries.sort_unstable_by_key(fs::DirEntry::file_name);
        }
        for entry in entries {
            let path = entry.path();
            let meta = fs::symlink_metadata(&path)?;
            ensure!(
                !linked(&meta),
                "Cannot import a linked save entry at {}",
                path.display()
            );
            if let Some(sha) = signature.as_deref_mut() {
                let relative = path.strip_prefix(root)?.as_os_str().as_encoded_bytes();
                sha.update([u8::from(meta.is_dir())]);
                sha.update((relative.len() as u64).to_le_bytes());
                sha.update(relative);
                if meta.is_file() {
                    sha.update(meta.len().to_le_bytes());
                    let mut file = fs::File::open(&path)?;
                    ensure!(io::copy(&mut file, sha)? == meta.len(), "Save changed while being read");
                }
            }
            let name = entry.file_name();
            if name
                .to_string_lossy()
                .get(..4)
                .is_some_and(|v| v.eq_ignore_ascii_case("SARC"))
            {
                stats.story_slots += 1;
            }
            let out = dest.as_ref().map(|d| d.join(&name));
            if meta.is_dir() {
                if let Some(out) = &out {
                    fs::create_dir(out)?;
                }
                pending.push((path, out));
            } else {
                ensure!(
                    meta.is_file(),
                    "Unsupported save entry at {}",
                    path.display()
                );
                if let Some(out) = out {
                    ensure!(
                        fs::copy(&path, out)? == meta.len(),
                        "Save changed during copy"
                    );
                }
                stats.total_files += 1;
                stats.total_bytes += meta.len();
                stats.newest_unix = stats.newest_unix.max(unix(meta.modified()?));
            }
        }
    }
    Ok(stats)
}

fn live(data: &Path) -> PathBuf {
    data.join(TITLE).join("saves")
}

fn configured(root: &Path) -> Option<PathBuf> {
    let file = fs::File::open(root.join("launcher-config.json")).ok()?;
    if file.metadata().ok()?.len() > 4 * 1024 * 1024 {
        return None;
    }
    let json: serde_json::Value = serde_json::from_reader(file).ok()?;
    let path = json
        .pointer("/paths/dataDir")
        .or_else(|| json.get("dataDir"))?
        .as_str()?;
    (!path.trim().is_empty()).then(|| root.join(path))
}

// Normalize wrapped exports for both discovery and import, including when
// Browse points to the parent of the wrapper. Never follow a linked save root.
fn source_root(mut path: PathBuf) -> Option<PathBuf> {
    while directory(&path).ok()? {
        let title = path.join(TITLE);
        if !directory(&title).ok()? || !directory(&title.join("saves")).ok()? {
            return Some(path);
        }
        path = title.join("saves");
    }
    None
}

fn candidates(path: &Path) -> impl Iterator<Item = PathBuf> {
    let paths = if path
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case("saves"))
    {
        vec![path.to_owned()]
    } else {
        let mut paths = Vec::with_capacity(4);
        if let Some(data) = configured(path) {
            paths.push(live(&data));
        }
        paths.extend([
            live(&path.join("data")),
            live(path),
            path.join("saves"),
            live(&path.join("Profile/data")),
            live(&path.join("Windows/Profile/data")),
        ]);
        paths
    };
    paths.into_iter().filter_map(source_root)
}

pub fn resolve_saves_dir(path: &Path) -> Result<PathBuf> {
    crate::config::absolute(path)?;
    candidates(path)
        .next()
        .context("Choose a port, data, 7952987A or saves folder containing saves")?
        .canonicalize()
        .context("Resolving the save folder")
}

fn display(path: &Path) -> String {
    let s = path.to_string_lossy();
    if let Some(unc) = s.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else {
        s.strip_prefix(r"\\?\").unwrap_or(&s).to_owned()
    }
}

fn kind(path: &Path) -> Option<&'static str> {
    let s = path.file_name()?.to_string_lossy().to_ascii_lowercase();
    if s.contains("cuba libre") || s.contains("cubalibre") || s.contains("cuba-libre") {
        Some("Cuba Libre")
    } else if s.contains("vodka") {
        Some("VODKA")
    } else if s.contains("mandy") {
        Some("Mandy")
    } else if s.contains("whiskey") {
        Some("Whiskey")
    } else if s.contains("tequila") {
        Some("Tequila")
    } else if ["larp", "lmb", "americas", "gta"]
        .iter()
        .any(|k| s.contains(k))
    {
        Some("LarpCity / LMB")
    } else {
        None
    }
}

fn children(root: &Path) -> impl Iterator<Item = PathBuf> {
    fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let m = entry.metadata().ok()?;
            (m.is_dir() && !linked(&m)).then(|| entry.path())
        })
}

pub fn scan_save_sources(current: &Path, exe: &Path, extra: &[PathBuf]) -> Result<Scan> {
    let roots = ["APPDATA", "LOCALAPPDATA"]
        .into_iter()
        .filter_map(std::env::var_os)
        .map(PathBuf::from);
    scan(current, exe, extra, roots)
}

fn scan(
    current: &Path,
    exe: &Path,
    extra: &[PathBuf],
    roots: impl IntoIterator<Item = PathBuf>,
) -> Result<Scan> {
    directory(&crate::config::data_dir(current)?.join(TITLE))?;
    let target = live(current);
    let resolved = prospective(&target)?;
    let mut seen = HashSet::new();
    let active = if directory(&target)? {
        walk(&target, None)?
    } else {
        Stats::default()
    };
    let mut sources = Vec::new();
    let mut selected = Vec::new();
    let mut add = |path: PathBuf, port_kind: &'static str, appdata: bool, picked: bool| {
        let Ok(dir) = path.canonicalize() else { return };
        if dir.starts_with(&resolved) || resolved.starts_with(&dir) {
            return;
        }
        if picked && !selected.contains(&dir) {
            selected.push(dir.clone());
        }
        if !seen.insert(dir.clone()) {
            return;
        }
        let Ok(stats) = walk(&dir, None) else { return };
        if stats.total_files == 0 {
            return;
        }
        sources.push(UniversalSaveSource {
            display_path: display(&dir),
            saves_dir: dir,
            port_kind,
            label: if appdata {
                format!("{port_kind} (AppData)")
            } else {
                port_kind.into()
            },
            stats,
            has_existing_target_saves: active.total_files != 0,
        });
    };
    for root in roots {
        for dir in children(&root) {
            let Some(port) = kind(&dir) else { continue };
            let mut pending = vec![(dir, 0)];
            while let Some((path, depth)) = pending.pop() {
                for candidate in candidates(&path) {
                    add(candidate, port, true, false);
                }
                if depth < 2 {
                    pending.extend(
                        children(&path)
                            .filter(|child| {
                                let name = child
                                    .file_name()
                                    .unwrap_or_default()
                                    .to_string_lossy()
                                    .to_ascii_lowercase();
                                !matches!(name.as_str(), "saves" | "7952987a" | "webview")
                                    && !name.starts_with(BACKUP)
                            })
                            .map(|p| (p, depth + 1)),
                    );
                }
            }
        }
    }
    for parent in [
        exe.parent(),
        current.parent(),
        current.parent().and_then(Path::parent),
    ]
    .into_iter()
    .flatten()
    {
        for sibling in children(parent) {
            if let Some(port) = kind(&sibling) {
                for path in candidates(&sibling) {
                    add(path, port, false, false);
                }
            } else if let Some(path) = source_root(live(&sibling.join("data"))) {
                add(path, "Port Folder", false, false);
            }
        }
    }
    // A portable release can use <build>/Profile/data or <build>/Windows/Profile/data.
    // Search only adjacent named installations, never recurse into drives or caches.
    if current.parent().is_some_and(|p| p.ends_with("Profile"))
        && let Some(install) = current.ancestors().nth(2)
        && let Some(siblings) = install.ancestors().nth(if install.ends_with("Windows") { 2 } else { 1 })
    {
        for dir in children(siblings) {
            if let Some(port) = kind(&dir) {
                for candidate in candidates(&dir) {
                    add(candidate, port, false, false);
                }
            }
        }
    }
    for path in extra {
        crate::config::absolute(path)?;
        for candidate in candidates(path) {
            add(candidate, "Custom", false, true);
        }
    }
    sources.sort_by_key(|s| {
        (
            !selected.contains(&s.saves_dir),
            std::cmp::Reverse(s.stats.newest_unix),
        )
    });
    selected.retain(|p| sources.iter().any(|s| &s.saves_dir == p));
    Ok(Scan {
        active,
        sources,
        selected,
    })
}

// Keep all save writes inside this portable launcher's Profile/data. Reject
// junctions on the three owned levels even if the resulting path is writable.
pub fn profile_data(base: &Path, requested: &Path) -> Result<PathBuf> {
    let owned = base.join("data");
    ensure!(requested == owned, "Choose this Cuba Libre profile for saves");
    directory(base)?;
    directory(&owned)?;
    directory(&owned.join(TITLE))?;
    crate::config::data_dir(&owned)
}

const AUTO: &str = "saves-auto-";
const MAX_AUTO: usize = 10;

// Matching our exact name and SHA-256 of the entire tree is required before
// rotation. Never treat a legacy pre-import backup as a disposable snapshot.
fn auto_id(name: &str) -> Option<(u64, &str)> {
    let (stamp, digest) = name.strip_prefix(AUTO)?.split_once('-')?;
    if stamp.len() != 20 || !stamp.bytes().all(|c| c.is_ascii_digit())
        || digest.len() != 64 || !digest.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let stamp = stamp.parse::<u64>().ok()?;
    // Invalid dates must not advance the rotation cursor or prevent a new copy.
    (stamp <= 253_402_300_799_999).then_some((stamp, digest))
}

fn snapshot_digest(path: &Path) -> Result<String> {
    let mut sha = Sha256::new();
    ensure!(directory(path)?, "The save folder is no longer available");
    visit_tree(path, None, Some(&mut sha))?;
    Ok(format!("{:x}", sha.finalize()))
}

fn check_snapshot(path: &Path, digest: &str) -> Result<()> {
    ensure!(
        snapshot_digest(path)? == digest,
        "The backup contents changed. Nothing was replaced. Check {}",
        display(path)
    );
    Ok(())
}

fn automatic_copies(title: &Path) -> Result<Vec<(u64, PathBuf, String)>> {
    let mut found = Vec::new();
    for entry in fs::read_dir(title)? {
        let path = entry?.path();
        let Some((stamp, digest)) = path.file_name().and_then(|n| n.to_str()).and_then(auto_id) else {
            continue;
        };
        if matches!(directory(&path), Ok(true)) {
            found.push((stamp, path.clone(), digest.to_owned()));
        }
    }
    found.sort_unstable_by_key(|v| v.0);
    Ok(found)
}

// Called inside the launcher's operation lock strictly before a manual Play.
// Hashes include relative names and contents, so replacing a same-sized slot
// is detected even if a sync service preserved its timestamp.
pub fn snapshot_before_play(data: &Path) -> Result<bool> {
    let title = crate::config::data_dir(data)?.join(TITLE);
    let active = live(data);
    if !directory(&title)? || !directory(&active)? {
        return Ok(false);
    }
    let mut sha = Sha256::new();
    if visit_tree(&active, None, Some(&mut sha))?.total_files == 0 {
        return Ok(false);
    }
    let digest = format!("{:x}", sha.finalize());
    let mut copies = automatic_copies(&title)?;
    let unchanged = copies.last().is_some_and(|(_, path, prev)| {
        *prev == digest && check_snapshot(path, prev).is_ok()
    });
    if !unchanged {
        let now = u64::try_from(SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis())?;
        let stamp = match copies.last() {
            Some((latest, _, _)) if *latest >= now => latest.checked_add(1).context("Invalid backup date")?,
            _ => now,
        };
        let dest = title.join(format!("{AUTO}{stamp:020}-{digest}"));
        let stage = tempfile::Builder::new().prefix(".cuba-save-stage-").tempdir_in(&title)?;
        walk(&active, Some(stage.path())).context("Copying saves for the automatic backup")?;
        check_snapshot(stage.path(), &digest).context("Checking the new automatic backup")?;
        ensure!(!dest.try_exists()?, "Automatic backup already exists");
        fs::rename(stage.path(), &dest).context("Finishing the automatic backup")?;
        let _ = stage.keep();
        copies.push((stamp, dest, digest));
    }
    let parent = title.canonicalize()?;
    for (_, path, hash) in copies.iter().take(copies.len().saturating_sub(MAX_AUTO)) {
        // Only remove a verified direct child of this profile's title folder.
        // Leave modified files and anything that has become a link untouched.
        let Ok(resolved) = path.canonicalize() else { continue };
        if resolved.parent() != Some(parent.as_path()) || check_snapshot(path, hash).is_err() {
            continue;
        }
        // The current backup is safe. A locked old copy can wait until next launch.
        if let Err(error) = fs::remove_dir_all(path) {
            eprintln!("Could not rotate {} ({error})", display(path));
        }
    }
    Ok(!unchanged)
}

fn valid_backup(name: &str) -> bool {
    name.strip_prefix(BACKUP).is_some_and(|suffix| {
        suffix
            .split('-')
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
    })
}

pub fn list_save_backups(data: &Path) -> Result<Vec<Backup>> {
    let title = crate::config::data_dir(data)?.join(TITLE);
    directory(&title)?;
    let mut backups = Vec::new();
    for path in children(&title) {
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let automatic = auto_id(&name).is_some();
        if (automatic || valid_backup(&name))
            && let Ok(stats) = walk(&path, None)
        {
            backups.push(Backup { name, automatic, stats });
        }
    }
    backups.sort_by(|a, b| b.name.cmp(&a.name));
    Ok(backups)
}

fn backup_stamp() -> String {
    #[cfg(windows)]
    {
        // SAFETY: GetSystemTime returns the current UTC value by copy.
        let t = unsafe { windows::Win32::System::SystemInformation::GetSystemTime() };
        format!(
            "{:04}{:02}{:02}-{:02}{:02}{:02}",
            t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
        )
    }
    #[cfg(not(windows))]
    unix(SystemTime::now()).to_string()
}

fn backup_path(title: &Path) -> Result<PathBuf> {
    let stem = format!("{BACKUP}{}", backup_stamp());
    let mut dest = title.join(&stem);
    let mut n = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis();
    while dest.try_exists()? {
        dest = title.join(format!("{stem}-{n}"));
        n += 1;
    }
    Ok(dest)
}

// Resolve the nearest existing parent before creating anything. This catches an
// alias through a junction even when the destination does not exist yet.
fn prospective(path: &Path) -> Result<PathBuf> {
    let abs = std::path::absolute(path)?;
    let existing = abs
        .ancestors()
        .find(|p| p.exists())
        .context("Missing save drive")?;
    Ok(existing.canonicalize()?.join(abs.strip_prefix(existing)?))
}

fn replace(
    source: &Path,
    data: &Path,
    promote: impl FnOnce(&Path, &Path) -> io::Result<()>,
) -> Result<String> {
    let source = source.canonicalize()?;
    let title = crate::config::data_dir(data)?.join(TITLE);
    directory(&title)?;
    let target = title.join("saves");
    let existing = directory(&target)?;
    let resolved = prospective(&target)?;
    ensure!(
        !source.starts_with(&resolved)
            && !resolved.starts_with(&source)
            && !(existing && same_file::is_same_file(&source, &target)?),
        "The source and active saves overlap. Choose a different folder."
    );
    // A tree containing links or unreadable entries could be renamed, but
    // our restore path would reject it. Check before changing the live saves.
    if existing {
        walk(&target, None).context("Checking active saves before backup")?;
    }
    fs::create_dir_all(&title)?;
    let stage = tempfile::Builder::new()
        .prefix(&format!(
            ".saves-import-staging-{}-",
            unix(SystemTime::now())
        ))
        .tempdir_in(&title)?;
    let stats = walk(&source, Some(stage.path())).context("Staging save files")?;
    ensure!(
        stats.total_files > 0,
        "No files in the selected save folder"
    );
    let staged = walk(stage.path(), None)?;
    ensure!(
        staged.total_files == stats.total_files
            && staged.total_bytes == stats.total_bytes
            && staged.story_slots == stats.story_slots,
        "Staged saves failed verification"
    );
    let mut message = format!(
        "Imported {} files ({} story slots).",
        stats.total_files, stats.story_slots
    );
    let backup = if existing {
        let path = backup_path(&title)?;
        fs::rename(&target, &path).context("Backing up active saves")?;
        Some(path)
    } else {
        None
    };
    if let Err(error) = promote(stage.path(), &target) {
        if let Some(path) = backup {
            fs::rename(&path, &target).with_context(|| {
                format!(
                    "Import failed ({error}). Could not roll back. Original saves remain at {}",
                    path.display()
                )
            })?;
        }
        return Err(error).context("Installing staged saves");
    }
    let _ = stage.keep();
    if let Some(path) = backup {
        message.push_str(&format!(" Previous saves backed up to {}.", display(&path)));
    }
    Ok(message)
}

pub fn import_saves_universal(source: &Path, data: &Path) -> Result<String> {
    replace(&resolve_saves_dir(source)?, data, |from, to| {
        fs::rename(from, to)
    })
}

pub fn restore_save_backup(data: &Path, name: &str) -> Result<String> {
    let auto = auto_id(name);
    ensure!(auto.is_some() || valid_backup(name), "Invalid save backup name");
    let title = crate::config::data_dir(data)?.join(TITLE);
    ensure!(directory(&title)?, "Backup folder not found");
    let path = title.join(name);
    ensure!(directory(&path)?, "Backup not found");
    if let Some((_, digest)) = auto {
        check_snapshot(&path, digest)?;
    }
    replace(&path, data, |from, to| fs::rename(from, to))
        .map(|report| report.replacen("Imported", "Restored", 1))
}

pub fn open_saves_folder(data: &Path) -> Result<()> {
    let data = crate::config::data_dir(data)?;
    directory(&data.join(TITLE))?;
    let path = live(&data);
    directory(&path)?;
    fs::create_dir_all(&path)?;
    let explorer = PathBuf::from(std::env::var_os("WINDIR").context("Windows folder not found")?)
        .join("explorer.exe");
    crate::process::command(explorer)
        .arg(display(&path.canonicalize()?))
        .spawn()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(data: &Path, bytes: &[u8]) -> PathBuf {
        let root = live(data);
        let slot = root.join("0009000000000001/t/SARC0001~x/v1");
        fs::create_dir_all(&slot).unwrap();
        fs::write(slot.join("0"), bytes).unwrap();
        fs::write(root.join("SARC2"), bytes).unwrap();
        root
    }

    #[test]
    fn v40_portable_install_and_manual_folder_must_not_import_the_profile() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().join("Cuba Libre v4.0.0/Windows/Profile");
        let data = base.join("data");
        let active = fixture(&data, b"current");
        let previous = tmp.path().join("Cuba Libre v3.9.1");
        let old_data = previous.join("Windows/Profile/data");
        let source = fixture(&old_data, b"previous");
        let settings = data.join(TITLE).join("settings.ini");
        fs::write(&settings, b"keep me").unwrap();
        fs::write(old_data.join(TITLE).join("settings.ini"), b"not ours").unwrap();
        assert_eq!(profile_data(&base, &data).unwrap(), data);
        assert!(profile_data(&base, &old_data).is_err());
        let found = scan(&data, &base, &[], []).unwrap();
        assert_eq!(found.sources.len(), 1);
        assert_eq!(found.sources[0].port_kind, "Cuba Libre");
        assert_eq!(found.sources[0].saves_dir, source.canonicalize().unwrap());
        let flat_data = tmp.path().join("New release/Profile/data");
        let flat = scan(&flat_data, &flat_data, &[], []).unwrap();
        assert!(flat.sources.iter().any(|s| s.saves_dir == source.canonicalize().unwrap()));
        assert!(!flat_data.exists());
        for path in [&previous, &previous.join("Windows"), &previous.join("Windows/Profile")] {
            assert_eq!(resolve_saves_dir(path).unwrap(), source.canonicalize().unwrap());
        }
        import_saves_universal(&previous, &data).unwrap();
        assert_eq!(fs::read(active.join("SARC2")).unwrap(), b"previous");
        assert_eq!(fs::read(source.join("SARC2")).unwrap(), b"previous");
        assert_eq!(fs::read(settings).unwrap(), b"keep me");
        assert!(!active.join("settings.ini").exists());
    }

    #[test]
    fn v40_only_new_content_creates_a_snapshot_and_restore_is_copy_only() {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("data");
        assert!(!snapshot_before_play(&data).unwrap());
        assert!(!data.exists());
        fs::create_dir_all(live(&data)).unwrap();
        assert!(!snapshot_before_play(&data).unwrap());
        let active = fixture(&data, b"first");
        assert!(snapshot_before_play(&data).unwrap());
        let first = list_save_backups(&data).unwrap().remove(0);
        assert!(first.automatic);
        fs::write(active.join("SARC2"), b"first").unwrap();
        assert!(!snapshot_before_play(&data).unwrap());
        fs::write(active.join("SARC2"), b"other").unwrap();
        assert!(snapshot_before_play(&data).unwrap());
        restore_save_backup(&data, &first.name).unwrap();
        assert_eq!(fs::read(active.join("SARC2")).unwrap(), b"first");
        let all = list_save_backups(&data).unwrap();
        assert_eq!(all.iter().filter(|b| b.automatic).count(), 2);
        let manual = all.iter().find(|b| !b.automatic).unwrap();
        assert_eq!(fs::read(data.join(TITLE).join(&manual.name).join("SARC2")).unwrap(), b"other");
        assert!(data.join(TITLE).join(first.name).is_dir());
    }

    #[test]
    fn v40_rotation_only_trims_verified_automatic_copies() {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("data");
        let active = fixture(&data, b"keep");
        let manual = data.join(TITLE).join("saves-backup-1700000000");
        let unrelated = data.join(TITLE).join("saves-auto-other");
        for path in [&manual, &unrelated] {
            fs::create_dir(path).unwrap();
            fs::write(path.join("SARC0"), b"manual").unwrap();
        }
        for index in 0..MAX_AUTO + 2 {
            fs::write(active.join("SARC2"), [index as u8]).unwrap();
            assert!(snapshot_before_play(&data).unwrap());
        }
        let copies = automatic_copies(&data.join(TITLE)).unwrap();
        assert_eq!(copies.len(), MAX_AUTO);
        assert_eq!(fs::read(copies[0].1.join("SARC2")).unwrap(), [2]);
        for path in [&manual, &unrelated] {
            assert_eq!(fs::read(path.join("SARC0")).unwrap(), b"manual");
        }
        let broken = &copies[0].1;
        fs::write(broken.join("SARC2"), b"modified").unwrap();
        assert!(restore_save_backup(&data, broken.file_name().unwrap().to_str().unwrap()).is_err());
        assert_eq!(fs::read(active.join("SARC2")).unwrap(), [(MAX_AUTO + 1) as u8]);
        assert!(restore_save_backup(&data, "saves-auto-../../other").is_err());
        fs::write(copies[1].1.join("user-added"), b"mine").unwrap();
        for index in 0..3 {
            fs::write(active.join("SARC2"), [100 + index]).unwrap();
            assert!(snapshot_before_play(&data).unwrap());
        }
        assert!(!snapshot_before_play(&data).unwrap());
        assert_eq!(fs::read(broken.join("SARC2")).unwrap(), b"modified");
        assert_eq!(fs::read(copies[1].1.join("user-added")).unwrap(), b"mine");
        assert!(!copies[2].1.exists());
        assert_eq!(automatic_copies(&data.join(TITLE)).unwrap().len(), MAX_AUTO + 2);
    }

    #[test]
    fn resolves_all_levels_and_relative_config() {
        let tmp = tempfile::tempdir().unwrap();
        let port = tmp.path().join("port");
        let root = fixture(&port.join("data"), b"save");
        for path in [
            &port,
            &port.join("data"),
            &port.join("data").join(TITLE),
            &root,
        ] {
            assert_eq!(
                resolve_saves_dir(path).unwrap(),
                root.canonicalize().unwrap()
            );
        }
        let wrapped = fixture(&tmp.path().join("saves"), b"wrapped");
        assert_eq!(
            resolve_saves_dir(&tmp.path().join("saves")).unwrap(),
            wrapped.canonicalize().unwrap()
        );
        let custom = fixture(&port.join("custom"), b"custom");
        fs::write(
            port.join("launcher-config.json"),
            r#"{"paths":{"dataDir":"custom"}}"#,
        )
        .unwrap();
        assert_eq!(
            resolve_saves_dir(&port).unwrap(),
            custom.canonicalize().unwrap()
        );
        assert!(resolve_saves_dir(&tmp.path().join("unknown")).is_err());
    }

    #[test]
    fn discovers_both_configured_and_portable_saves_once_and_excludes_active() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path();
        let roaming = base.join("roaming");
        let local = base.join("local");
        let current = base.join("ports/tequila/data");
        let exe = base.join("ports/tequila");
        let own = fixture(&current, b"old");
        let vodka = roaming.join("app.skuza.vodka");
        fixture(&vodka.join("data"), b"new");
        let configured = base.join("elsewhere");
        let duplicate = fixture(&configured, b"new");
        fs::write(
            vodka.join("launcher-config.json"),
            serde_json::json!({"paths":{"dataDir":configured}}).to_string(),
        )
        .unwrap();
        fixture(&local.join("some-Mandy/build/1/data"), b"new");
        fixture(&local.join("larp/data"), b"new");
        fixture(&roaming.join("whiskey/another/data"), b"new");
        fixture(&base.join("ports/other/data"), b"new");
        let custom = fixture(&base.join("manual/profile"), b"new");
        let result = scan(&current, &exe, &[custom, duplicate, own], [roaming, local]).unwrap();
        assert_eq!(result.active.total_bytes, 6);
        assert_eq!(result.selected.len(), 2);
        let mut kinds: Vec<_> = result.sources.iter().map(|s| s.port_kind).collect();
        kinds.sort();
        assert_eq!(
            kinds,
            [
                "Custom",
                "LarpCity / LMB",
                "Mandy",
                "Port Folder",
                "VODKA",
                "VODKA",
                "Whiskey"
            ]
        );
        for s in result.sources {
            assert_eq!(
                (
                    s.stats.story_slots,
                    s.stats.total_files,
                    s.stats.total_bytes
                ),
                (2, 2, 6)
            );
            assert!(s.has_existing_target_saves && s.stats.newest_unix > 0);
        }
    }

    #[test]
    fn sibling_port_configs_and_browse_return_importable_absolute_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let ports = tmp.path().join("ports");
        let exe = ports.join("Tequila");
        let data = exe.join("data");
        fixture(&data, b"old");
        let vodka = ports.join("VODKA");
        fixture(&vodka.join("profile"), b"vodka");
        fs::write(vodka.join("launcher-config.json"), r#"{"dataDir":"profile"}"#).unwrap();
        let lmb = fixture(&ports.join("LMB"), b"lmb");
        fixture(&ports.join("Tequila-old/data"), b"tequila");

        let found = scan(&data, &exe, &[lmb], []).unwrap();
        assert_eq!(found.sources.len(), 3);
        assert_eq!(found.sources[0].port_kind, "LarpCity / LMB");
        assert_eq!(found.selected, [found.sources[0].saves_dir.clone()]);
        for src in found.sources {
            assert_eq!(resolve_saves_dir(&src.saves_dir).unwrap(), src.saves_dir);
        }
        assert!(scan(&data, &exe, &[PathBuf::new()], []).is_err());
        assert!(import_saves_universal(Path::new("saves"), &data).is_err());
    }

    #[test]
    fn wrapped_export_preview_matches_import_and_excludes_overlapping_sources() {
        let tmp = tempfile::tempdir().unwrap();
        let exe = tmp.path().join("current");
        let data = exe.join("data");
        let active = fixture(&data, b"old");
        let nested = fixture(&active.join("nested"), b"nested");
        let export = tmp.path().join("export");
        let wrapper = export.join("saves");
        let source = fixture(&wrapper, b"new");
        fs::write(wrapper.join("readme.txt"), b"outside the saves").unwrap();

        let scan = scan(&data, &exe, &[export, wrapper, nested], []).unwrap();
        assert_eq!(scan.selected, [source.canonicalize().unwrap()]);
        assert_eq!(scan.sources.len(), 1);
        let preview = &scan.sources[0];
        assert_eq!(preview.saves_dir, scan.selected[0]);
        let json = serde_json::to_value(preview).unwrap();
        assert_eq!(json["totalFiles"], 2);
        assert_eq!(json["storySlots"], 2);
        assert_eq!(json["totalBytes"], 6);
        assert_eq!(json["hasExistingTargetSaves"], true);
        assert_eq!(fs::read(active.join("SARC2")).unwrap(), b"old");
        assert!(list_save_backups(&data).unwrap().is_empty());

        import_saves_universal(&preview.saves_dir, &data).unwrap();
        assert_eq!(fs::read(active.join("SARC2")).unwrap(), b"new");
        assert!(!active.join("readme.txt").exists());
        assert_eq!(
            walk(&active, None).unwrap().total_files,
            preview.stats.total_files
        );
    }

    #[test]
    fn first_import_and_legacy_epoch_backup() {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("fresh");
        let port = tmp.path().join("source");
        fixture(&port.join("data"), b"story");
        import_saves_universal(&port, &data).unwrap();
        assert!(list_save_backups(&data).unwrap().is_empty());
        let legacy = "saves-backup-1700000000";
        let old = data.join(TITLE).join(legacy);
        fs::create_dir(&old).unwrap();
        fs::write(old.join("SARC1"), b"legacy").unwrap();
        restore_save_backup(&data, legacy).unwrap();
        assert_eq!(fs::read(live(&data).join("SARC1")).unwrap(), b"legacy");
        assert_eq!(list_save_backups(&data).unwrap().len(), 2);
    }

    #[test]
    fn roundtrip_preserves_both_sources_and_handles_collisions() {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("current");
        let source = fixture(&tmp.path().join("other/data"), b"fresh");
        let old = fixture(&data, b"old");
        import_saves_universal(&source, &data).unwrap();
        let bytes = |root: &Path| fs::read(root.join("SARC2")).unwrap();
        assert_eq!(bytes(&source), b"fresh");
        assert_eq!(bytes(&old), b"fresh");
        let backups = list_save_backups(&data).unwrap();
        assert_eq!(backups.len(), 1);
        assert_eq!(backups[0].stats.story_slots, 2);
        let name = &backups[0].name;
        restore_save_backup(&data, name).unwrap();
        assert_eq!(bytes(&old), b"old");
        assert_eq!(bytes(&data.join(TITLE).join(name)), b"old");
        assert_eq!(list_save_backups(&data).unwrap().len(), 2);
        for bad in [
            "..",
            "saves",
            "saves-backup-../foo",
            r"saves-backup-1\..\saves",
            "saves-backup-1:ads",
            "saves-backup-",
        ] {
            assert!(restore_save_backup(&data, bad).is_err());
        }
    }

    #[test]
    fn rejects_overlap_empty_and_failed_promotion_without_losing_live_data() {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("current");
        let old = fixture(&data, b"old");
        let nested = fixture(&old.join("nested"), b"nested");
        let source = fixture(&tmp.path().join("source"), b"new");
        let empty = tmp.path().join("empty/saves");
        fs::create_dir_all(&empty).unwrap();
        for path in [&old, &nested, &empty] {
            assert!(import_saves_universal(path, &data).is_err());
        }
        let inside = source.join("not-created");
        assert!(import_saves_universal(&source, &inside).is_err());
        assert!(!inside.exists());
        let result = replace(&source, &data, |stage, target| {
            assert!(stage.join("SARC2").is_file());
            assert!(!target.exists());
            Err(io::Error::other("simulated promotion failure"))
        });
        assert!(result.unwrap_err().to_string().contains("Installing"));
        assert_eq!(fs::read(old.join("SARC2")).unwrap(), b"old");
        assert_eq!(children(&data.join(TITLE)).count(), 1);
    }
}
