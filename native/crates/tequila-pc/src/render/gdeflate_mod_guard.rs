// SPDX-License-Identifier: GPL-3.0-or-later
// Cuba Libre v4.6, adapted from Ememas07/tequila d0396d1eb9095c14f2454ae4d34975c5cf2e4e42.
//! Admission policy for this Native branch. Use the existing mod loader's result
//! and require an unmodified source before either opening the store or loading
//! DirectStorage. Unknown plugin state or a failed directory read is a miss.
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TextureGuard {
    Clean([u8; 32]),
    Blocked,
}

static CLEAN: OnceLock<[u8; 32]> = OnceLock::new();
static TRUSTED: OnceLock<(PathBuf, [File; 2])> = OnceLock::new();

pub(super) fn texture_state() -> TextureGuard {
    CLEAN.get().copied().map_or(TextureGuard::Blocked, TextureGuard::Clean)
}

fn stock_order(game: &Path) -> io::Result<[u8; 32]> {
    let game = game.canonicalize()?;
    let mut order = blake3::Hasher::new();
    order.update(b"cuba-libre-fast-stream-v1");
    order.update(game.as_os_str().as_encoded_bytes());
    // In addition to the file identity and mip shape in the bridge key, separate
    // different game builds and reinstalled or replaced texture archives.
    let mut files = vec![game.join(crate::title::PROGRAM)];
    let mut pending = vec![game.clone()];
    let mut entries = 0;
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(dir)? {
            let item = entry?;
            entries += 1;
            let info = item.metadata()?;
            if entries > 131_072 || info.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                return Err(io::Error::other("ambiguous game directory"));
            }
            let p = item.path();
            if info.is_dir() {
                if p.file_name().is_some_and(|n| n.eq_ignore_ascii_case("mods")) {
                    if fs::read_dir(&p)?.next().is_some() {
                        return Err(io::Error::other("loose game mods present"));
                    }
                    continue;
                }
                pending.push(p);
            } else if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("ttpf")) {
                files.push(p);
            }
        }
    }
    files.sort_unstable();
    for path in files {
        let name = path.as_os_str().as_encoded_bytes();
        let meta = path.metadata()?;
        order.update(&(name.len() as u64).to_le_bytes());
        order.update(name);
        order.update(&meta.len().to_le_bytes());
        order.update(&meta.last_write_time().to_le_bytes());
    }
    Ok(*order.finalize().as_bytes())
}

fn trusted_file(dir: &Path, name: &str, size: u64, expected: &[u8; 32]) -> Option<File> {
    let path = dir.join(name);
    let meta = fs::symlink_metadata(&path).ok()?;
    if !meta.is_file() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 || meta.len() != size {
        return None;
    }
    // Keep write and delete sharing disabled for the lifetime of the loaded codec.
    let mut file = OpenOptions::new().read(true).share_mode(1).open(path).ok()?;
    let mut bytes = Vec::with_capacity(size as usize);
    (&mut file).take(size + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 == size && crate::session::sum(&bytes)? == *expected).then_some(file)
}

/// Microsoft DirectStorage 1.4.2611.2305 x64, matching the signed package in the launcher.
pub(super) fn runtime(dir: PathBuf) -> Option<PathBuf> {
    if !dir.is_absolute() { return None; }
    if let Some((approved, _)) = TRUSTED.get() {
        return (approved == &dir).then_some(dir);
    }
    let one = trusted_file(&dir, "dstorage.dll", 207128, &[0x7f, 0x8d, 0x11, 0x0f, 0xff, 0x4a, 0xab, 0xa1, 0x5b, 0xa5, 0x01, 0x35, 0xda, 0xf0, 0x58, 0x4f, 0xaa, 0x09, 0x89, 0x42, 0xdc, 0x24, 0xf5, 0x85, 0x3a, 0xbf, 0xc6, 0x6b, 0xd6, 0x17, 0xe1, 0x9d])?;
    let core = trusted_file(&dir, "dstoragecore.dll", 2842952, &[0x7a, 0x5d, 0x3c, 0x9b, 0x5d, 0xee, 0x9a, 0xc9, 0xac, 0x10, 0xaf, 0x67, 0x61, 0xf5, 0xbb, 0x46, 0xb4, 0x98, 0xf5, 0x7c, 0x45, 0xb8, 0x7b, 0xfa, 0x50, 0xaa, 0xf9, 0x52, 0x10, 0x49, 0x0c, 0xd8])?;
    let _ = TRUSTED.set((dir.clone(), [one, core]));
    TRUSTED.get().filter(|(approved, _)| approved == &dir).map(|p| p.0.clone())
}

pub(super) fn start(game: &Path) {
    if !super::gdeflate_loader::on() { return; }
    if crate::mods::vise_stream_guard() {
        tracing::info!("Fast-Stream Cache bypassed: VISE host or unreadable VISE path (HF6)");
        return;
    }
    if !super::dlss_inputs::says("LARP_PC_GDEFLATE_MOD_GUARD") || !crate::mods::fast_stream_clean() {
        tracing::info!("Fast-Stream Cache bypassed: plugin, proxy or unverified mod state");
        return;
    }
    match stock_order(game) {
        Ok(order) => { let _ = CLEAN.set(order); }
        Err(why) => tracing::warn!("Fast-Stream Cache bypassed: {why}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn v46_unknown_mod_state_and_relative_runtimes_fail_closed() {
        assert_eq!(texture_state(), TextureGuard::Blocked);
        assert!(runtime(PathBuf::from("unknown-runtime")).is_none());
    }
}
