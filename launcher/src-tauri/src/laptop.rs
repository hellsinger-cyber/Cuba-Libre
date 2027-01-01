//! Optional first-run preset for the RTX 4060 laptop archive.
//! Nothing is read from the marker or another installation.

use std::{fs, path::Path};

use anyhow::{Context, Result};

use crate::{config::Config, settings};

const MARKER: &str = "Cuba-Libre-Laptop-4060.txt";

/// Only seed a new portable profile. An existing directory, even if it is
/// empty or has lost its config, belongs to the player. The normal launcher
/// remains responsible for creating any missing controls and directories.
pub(super) fn seed_if_fresh(root: &Path, base: &Path) -> Result<()> {
    if !root.join(MARKER).symlink_metadata().is_ok_and(|m| m.is_file())
        || base.try_exists()?
        || root.join("launcher-config.json").try_exists()?
    {
        return Ok(());
    }

    // Use the final paths in the config, but prepare both files next to the
    // destination. Publishing a directory keeps a partial preset invisible.
    let staging = tempfile::Builder::new().prefix(".cuba-first-run-").tempdir_in(root)?;
    let mut profile = Config::initial(base);
    let options = &mut profile.launch;
    options.console = "series-s".into();
    options.resolution = "1920x1080".into();
    options.rt = "hardware".into();
    options.private_light = "smooth".into();
    options.mip_bias_mode = "stable".into();
    options.rt_light_fix = true;
    options.distance_shadows = true;
    // Keep the normal weather, daylight, paint, water and adaptive heap
    // defaults. Workers and all memory budgets remain automatic.
    options.quad_prewarm = false;
    options.use_mfg_unlocker = false;
    profile.save(staging.path())?;

    let picture = [
        ("upscaler", "dlss"),
        ("upscaler_mode", "ultra quality"),
        ("frame_generation", "2x"),
        ("frame_generator", "xess"),
        ("reflex", "on"),
        ("ray_reconstruction", "off"),
        ("beer_rr", "off"),
    ];
    let choices = picture.into_iter().map(|(key, value)| (key.to_owned(), value.to_owned())).collect();
    settings::save(&staging.path().join("data"), &choices)?;

    // On Windows a directory rename cannot replace an existing directory.
    // If another launcher won the race, leave its profile exactly as it is.
    if base.try_exists()? {
        return Ok(());
    }
    if let Err(error) = fs::rename(staging.path(), base) {
        if base.try_exists()? {
            return Ok(());
        }
        return Err(error).with_context(|| format!("Creating {}", base.display()));
    }
    let _ = staging.keep();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn install() -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("Play")).unwrap();
        fs::write(root.path().join("Play/tequila.exe"), b"stub").unwrap();
        root
    }

    /// Emit only the clean, path-free defaults for the offline 3.3 laptop updater.
    /// The launcher resolves portable paths relative to its own directory on load.
    #[test]
    fn laptop_4060_portable_update_matches_a_fresh_install() {
        let dir = install();
        let root = dir.path();
        fs::write(root.join(MARKER), b"").unwrap();
        let base = crate::public_profile(&root.join("Cuba Libre.exe")).unwrap();
        let profile = Config::load(&base).unwrap();
        let mut portable = profile.clone();
        portable.paths = Default::default();
        let config = serde_json::to_string(&portable).unwrap();
        let ini = fs::read_to_string(settings::path(&profile.paths.data_dir)).unwrap();
        assert!(!config.contains("Users"));
        fs::write(base.join("launcher-config.json"), &config).unwrap();
        assert_eq!(Config::load(&base).unwrap(), profile);
        println!("CUBA35_TEMPLATE={}", serde_json::to_string(&(config, ini)).unwrap());
    }

    #[test]
    fn laptop_4060_first_launch_is_local_and_keeps_the_game_picker() {
        let dir = install();
        let root = dir.path();
        fs::write(root.join(MARKER), b"").unwrap();
        let base = crate::public_profile(&root.join("Cuba Libre.exe")).unwrap();
        let profile = Config::load(&base).unwrap();
        let paths = &profile.paths;
        assert!(paths.game_dir.as_os_str().is_empty());
        assert!(paths.shader_replace.as_os_str().is_empty());
        assert_eq!(paths.larp_exe, root.join("Play/tequila.exe"));
        assert_eq!(paths.data_dir, base.join("data"));
        assert_eq!(paths.cache_dir, base.join("cache"));
        assert!(paths.cache_dir.read_dir().unwrap().next().is_none());
        assert!(paths.bindings.is_file());
        assert!(!profile.discord.enabled);

        let l = &profile.launch;
        assert_eq!(l.engine, "native");
        assert_eq!(l.console, "series-s");
        assert_eq!(l.resolution, "1920x1080");
        assert_eq!(l.rt, "hardware");
        assert_eq!(l.private_light, "smooth");
        assert_eq!(l.mip_bias_value(), "stable");
        assert!(l.adaptive_heaps && l.rt_light_fix && l.distance_shadows && l.daylight_edges);
        assert!(l.fidelity_water && l.paint_reflections && l.weather_fix && l.rain_fidelity);
        assert!(!l.use_mfg_unlocker && l.mfg_unlocker.as_os_str().is_empty());
        assert!(l.stream_budget.is_none() && l.card_budget.is_none() && l.kept_mips_mb.is_none());
        assert!(l.dstorage_cache_gb.is_none() && l.texture_policy.is_none());
        assert_eq!(l.cpu_profile, "custom");
        assert_eq!(l.subrender_workers, 0);
        assert!(l.async_compute && !l.quad_prewarm);
        let picture = settings::load(&paths.data_dir).unwrap();
        assert_eq!(picture["upscaler"], "dlss");
        assert_eq!(picture["upscaler_mode"], "ultra quality");
        assert_eq!(picture["frame_generator"], "xess");
        assert_eq!(picture["frame_generation"], "2x");
        assert_eq!(picture["reflex"], "on");
        assert_eq!(picture["ray_reconstruction"], "off");
        assert_eq!(picture["beer_rr"], "off");
        assert_eq!(picture.len(), 7);
    }

    #[test]
    fn laptop_4060_never_reapplies_the_preset() {
        let dir = install();
        let root = dir.path();
        let exe = root.join("Cuba Libre.exe");
        fs::write(root.join(MARKER), b"not parsed").unwrap();
        let base = crate::public_profile(&exe).unwrap();
        let saved = base.join("launcher-config.json");
        let ini = settings::path(&base.join("data"));
        let mut profile = Config::load(&base).unwrap();
        profile.launch.resolution = "2560x1440".into();
        profile.launch.distance_shadows = false;
        profile.save(&base).unwrap();
        let json = fs::read(&saved).unwrap();
        let custom = b"[picture]\r\nupscaler_mode = native\r\n";
        fs::write(&ini, custom).unwrap();
        crate::public_profile(&exe).unwrap();
        assert_eq!(fs::read(&saved).unwrap(), json);
        assert_eq!(fs::read(&ini).unwrap().as_slice(), custom);
    }

    #[test]
    fn laptop_4060_requires_a_regular_marker_and_absent_profile() {
        let dir = install();
        let root = dir.path();
        let base = root.join("Profile");
        seed_if_fresh(root, &base).unwrap();
        assert!(!base.exists());
        fs::create_dir(root.join(MARKER)).unwrap();
        seed_if_fresh(root, &base).unwrap();
        assert!(!base.exists());

        let dir = install();
        let root = dir.path();
        let base = root.join("Profile");
        fs::write(root.join(MARKER), b"").unwrap();
        fs::create_dir(&base).unwrap();
        seed_if_fresh(root, &base).unwrap();
        assert!(base.read_dir().unwrap().next().is_none());
        let ini = settings::path(&base.join("data"));
        fs::create_dir_all(ini.parent().unwrap()).unwrap();
        fs::write(&ini, b"preserve").unwrap();
        seed_if_fresh(root, &base).unwrap();
        assert!(!base.join("launcher-config.json").exists());
        assert_eq!(fs::read(&ini).unwrap().as_slice(), b"preserve");
    }

    #[test]
    fn laptop_4060_does_not_seed_over_a_legacy_configuration() {
        let dir = install();
        let root = dir.path();
        fs::write(root.join(MARKER), b"").unwrap();
        fs::write(root.join("launcher-config.json"), b"legacy").unwrap();
        let base = root.join("Profile");
        seed_if_fresh(root, &base).unwrap();
        assert!(!base.exists());
        assert_eq!(fs::read(root.join("launcher-config.json")).unwrap().as_slice(), b"legacy");
    }
}
