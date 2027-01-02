#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod benchmark;
mod bindings;
mod budget;
mod config;
mod cpu_profile;
mod discord_rpc;
mod foreground;
mod game_state;
mod hardware;
mod laptop;
mod migrate;
mod mods;
mod native;
mod pcsetup;
#[cfg(windows)]
mod platform {
    pub(crate) mod windows;
    pub(crate) use windows::dll_search;
}

#[cfg(not(test))]
mod process;
#[cfg(test)]
mod process {
    // Keep launch regressions next to the private command builder in test builds.
    include!("process.rs");
    mod tests_launch;
}
mod runtime_terms;
mod runtimes;
mod saves;
mod settings;
mod share;
mod support;
mod trophies;
mod updater;

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use anyhow::{Context, Result, ensure};
use config::{Config, LaunchOptions, validate_path};
use serde::Serialize;
use settings::Values;
use tauri::{AppHandle, Manager, State, WindowEvent, async_runtime};

#[derive(Clone)]
struct Launcher {
    base: PathBuf,
    operations: Arc<Mutex<()>>,
    settings_io: Arc<Mutex<()>>,
    runner: process::Runner,
    discord: discord_rpc::DiscordRpcService,
}

type Reply<T> = std::result::Result<T, String>;

fn reply<T>(result: Result<T>) -> Reply<T> {
    result.map_err(|error| format!("{error:#}"))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Bootstrap {
    app_version: String,
    config: Config,
    config_path: PathBuf,
    default_launch: LaunchOptions,
    definitions: Vec<settings::Definition>,
    notice: Option<String>,
}

#[tauri::command]
fn bootstrap(state: State<'_, Launcher>) -> Bootstrap {
    let (mut config, notice) = match Config::load(&state.base) {
        Ok(config) => (config, None),
        Err(error) => (Config::initial(&state.base), Some(format!("{error:#}"))),
    };
    // Even a recovery configuration must ignore inherited data and cache paths.
    config.private_paths(&state.base);
    Bootstrap {
        app_version: updater::CURRENT_VERSION.to_owned(),
        config,
        config_path: state.base.join("launcher-config.json"),
        default_launch: Config::initial(&state.base).launch,
        definitions: settings::definitions(),
        notice,
    }
}

// `(async)` = off the window's own thread, here and below. These read and write files (each save waits for the disk) or
// ask Windows about the card: on a busy PC that takes seconds, and the window did not move or close meanwhile. The page
// already waits for one save before it asks for the next.
#[tauri::command(async)]
fn hardware_info(state: State<'_, Launcher>) -> hardware::Hardware {
    let mut hw = hardware::detect();
    let _lock = state.settings_io.lock().unwrap();
    // Read a snapshot without running config migrations during hardware detection.
    let config = match fs::read(state.base.join("launcher-config.json")) {
        Ok(bytes) => serde_json::from_slice::<Config>(&bytes).ok(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(Config::initial(&state.base)),
        Err(_) => None,
    };
    if let Some(mut config) = config {
        config.private_paths(&state.base);
        let values = settings::load(&config.paths.data_dir).unwrap_or_default();
        hw.estimated_vram_mib = Some(budget::estimate(&hw, &config, &values));
    }
    hw
}

#[tauri::command]
fn check_path(key: String, path: PathBuf) -> Reply<()> {
    reply(validate_path(&key, &path))
}

#[tauri::command(async)]
fn save_config(state: State<'_, Launcher>, config: Config) -> Reply<()> {
    let _lock = state.settings_io.lock().unwrap();
    let mut config = config;
    config.private_paths(&state.base);
    reply(config.save(&state.base))?;
    state.discord.update_config(config.discord);
    Ok(())
}

#[tauri::command]
fn discord_rpc_status(state: State<'_, Launcher>) -> discord_rpc::RpcStatus {
    state.discord.status()
}

#[tauri::command]
fn open_discord_regions(state: State<'_, Launcher>) -> Reply<()> {
    reply((|| {
        let path = state.base.join("discord-regions.json");
        if !path.is_file() {
            let template = "[\n  {\n    \"name\": \"Example District\",\n    \"parent\": \"Vice City\",\n    \"rect\": [-500.0, -500.0, 500.0, 500.0]\n  }\n]\n";
            fs::write(&path, template).context("Creating discord-regions.json")?;
        }
        let explorer = std::env::var_os("WINDIR")
            .map(PathBuf::from)
            .context("The Windows folder could not be located")?
            .join("explorer.exe");
        process::command(explorer)
            .arg(format!("/select,{}", path.display()))
            .spawn()
            .context("Opening discord-regions.json")?;
        Ok(())
    })())
}

#[tauri::command(async)]
fn ps5_pro_preset_values() -> Reply<Values> {
    reply(settings::ps5_pro_preset_values())
}

// Reject stale paths from another installation before reading or writing settings.
fn profile_data_dir(state: &Launcher, requested: &Path) -> Result<PathBuf> {
    let local = state.base.join("data");
    ensure!(requested == local.as_path(), "Use the Cuba Libre profile for settings");
    config::data_dir(&local)
}

#[tauri::command(async)]
fn export_settings(state: State<'_, Launcher>, path: PathBuf, data_dir: PathBuf, launch: LaunchOptions) -> Reply<()> {
    let _lock = state.settings_io.lock().unwrap();
    reply(profile_data_dir(&state, &data_dir).and_then(|dir| share::export(&path, &dir, &launch)))
}

#[tauri::command(async)]
fn import_settings(
    state: State<'_, Launcher>,
    path: PathBuf,
    data_dir: PathBuf,
    config: Config,
) -> Reply<share::Imported> {
    let _lock = state.settings_io.lock().unwrap();
    let mut config = config;
    config.private_paths(&state.base);
    reply(profile_data_dir(&state, &data_dir).and_then(|dir| share::import(&state.base, &path, &dir, config)))
}

#[tauri::command(async)]
fn load_settings(state: State<'_, Launcher>, data_dir: PathBuf) -> Reply<Values> {
    let _lock = state.settings_io.lock().unwrap();
    reply(profile_data_dir(&state, &data_dir).and_then(|dir| settings::load(&dir)))
}

#[tauri::command(async)]
fn save_settings(state: State<'_, Launcher>, data_dir: PathBuf, changes: Values) -> Reply<Values> {
    let _lock = state.settings_io.lock().unwrap();
    reply(profile_data_dir(&state, &data_dir).and_then(|dir| settings::save(&dir, &changes)))
}

#[tauri::command(async)]
fn has_settings_backup(state: State<'_, Launcher>, data_dir: PathBuf) -> Reply<bool> {
    let _lock = state.settings_io.lock().unwrap();
    reply(profile_data_dir(&state, &data_dir).and_then(|dir| settings::has_settings_backup(&dir)))
}

#[tauri::command(async)]
fn apply_ps5_pro_preset(state: State<'_, Launcher>, data_dir: PathBuf) -> Reply<Values> {
    let _lock = state.settings_io.lock().unwrap();
    reply(profile_data_dir(&state, &data_dir).and_then(|dir| settings::apply_ps5_pro_preset(&dir)))
}

#[tauri::command(async)]
fn apply_console_preset(state: State<'_, Launcher>, data_dir: PathBuf, console: String) -> Reply<Values> {
    let _lock = state.settings_io.lock().unwrap();
    reply(profile_data_dir(&state, &data_dir).and_then(|dir| settings::apply_console_preset(&dir, &console)))
}

#[tauri::command(async)]
fn restore_settings_backup(state: State<'_, Launcher>, data_dir: PathBuf) -> Reply<Values> {
    let _lock = state.settings_io.lock().unwrap();
    reply(profile_data_dir(&state, &data_dir).and_then(|dir| settings::restore_settings_backup(&dir)))
}

#[tauri::command(async)]
fn load_bindings(
    state: State<'_, Launcher>,
    bindings_path: PathBuf,
    game_dir: PathBuf,
) -> Reply<bindings::BindingsPayload> {
    let _lock = state.settings_io.lock().unwrap();
    let _ = (bindings_path, game_dir);
    let target = state.base.join("bindings.ini");
    reply(bindings::load(&target, config::third_party_bindings()))
}

#[tauri::command(async)]
fn save_bindings(
    state: State<'_, Launcher>,
    bindings_path: PathBuf,
    game_dir: PathBuf,
    bindings: bindings::Bindings,
) -> Reply<bindings::BindingsPayload> {
    let _lock = state.settings_io.lock().unwrap();
    let _ = (bindings_path, game_dir);
    let target = state.base.join("bindings.ini");
    reply(bindings::save(&target, bindings))
}

#[tauri::command(async)]
fn reset_bindings(
    state: State<'_, Launcher>,
    bindings_path: PathBuf,
    game_dir: PathBuf,
) -> Reply<bindings::BindingsPayload> {
    let _lock = state.settings_io.lock().unwrap();
    let _ = (bindings_path, game_dir);
    let target = state.base.join("bindings.ini");
    reply(bindings::save(&target, bindings::Bindings::default()))
}

fn automatic_save_backup(kind: process::Kind, benchmark: bool) -> bool {
    kind == process::Kind::Play && !benchmark
}

#[test]
fn v40_only_an_interactive_play_takes_a_snapshot() {
    use process::Kind;
    assert!(automatic_save_backup(Kind::Play, false));
    assert!(!automatic_save_backup(Kind::Play, true));
    assert!(!automatic_save_backup(Kind::Shaders, false));
    assert!(!automatic_save_backup(Kind::Profile, false));
}

#[tauri::command(async)]
fn start_process(
    app: AppHandle,
    state: State<'_, Launcher>,
    config: Config,
    kind: process::Kind,
    changes: Values,
    benchmark: Option<bool>,
) -> Reply<()> {
    let _operation = state
        .operations
        .try_lock()
        .map_err(|_| "Another launcher operation is in progress".to_owned())?;
    let _settings = state.settings_io.lock().unwrap();
    let mut config = config;
    config.private_paths(&state.base);
    if kind == process::Kind::Profile { return Err("Cuba Libre leaves NVIDIA profiles unchanged".into()); }
    let benchmark = benchmark.unwrap_or(false);
    if automatic_save_backup(kind, benchmark) {
        // Keep the operation lock through Runner::start. A concurrent import
        // or launch must not intervene between the backup and game startup.
        if state.runner.busy() {
            return Err("A game or preparation is already running.".into());
        }
        if native::running() {
            return Err(native::RUNNING.into());
        }
        reply(saves::profile_data(&state.base, &config.paths.data_dir)
            .and_then(|data| saves::snapshot_before_play(&data))
            .context("Automatic save backup failed before Play. Check the profile folder and free space"))?;
    }
    reply(state.runner.start(app, &state.base, config, kind, changes, benchmark))
}

#[tauri::command]
fn stop_process(state: State<'_, Launcher>) -> Reply<()> {
    reply(state.runner.stop())
}

#[tauri::command]
async fn runtime_status(larp_exe: PathBuf) -> Reply<Vec<runtimes::Status>> {
    async_runtime::spawn_blocking(move || {
        let root = process::runtime_dir(&larp_exe).ok();
        runtimes::list(root.as_deref())
    })
    .await
    .map_err(|error| error.to_string())
}

fn runtime_operation(
    state: &Launcher,
    exe: &Path,
    action: impl FnOnce(&Path) -> Result<()>,
) -> Result<Vec<runtimes::Status>> {
    let _operation = state
        .operations
        .try_lock()
        .map_err(|_| anyhow::anyhow!("Another launcher operation is in progress"))?;
    ensure!(
        !state.runner.busy(),
        "Stop the current Cuba Libre operation before installing runtimes"
    );
    ensure!(!native::running(), native::RUNNING);
    let root = process::runtime_dir(exe)?;
    action(&root)?;
    Ok(runtimes::list(Some(&root)))
}

#[tauri::command]
async fn install_runtimes(
    app: AppHandle,
    state: State<'_, Launcher>,
    larp_exe: PathBuf,
    id: Option<String>,
) -> Reply<Vec<runtimes::Status>> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        reply(runtime_operation(&state, &larp_exe, |root| {
            runtimes::install(&app, root, id.as_deref())
        }))
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn import_runtime(
    app: AppHandle,
    state: State<'_, Launcher>,
    larp_exe: PathBuf,
    id: String,
    files: Vec<PathBuf>,
) -> Reply<Vec<runtimes::Status>> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        reply(runtime_operation(&state, &larp_exe, |root| {
            runtimes::import(&app, root, &id, &files)
        }))
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn check_update() -> Reply<updater::UpdateInfo> {
    Err("Updates disabled for Cuba Libre".into())
}

#[tauri::command]
async fn install_update(
    app: AppHandle,
    state: State<'_, Launcher>,
    larp_exe: PathBuf,
) -> Reply<updater::UpdateInfo> {
    let _ = (app, state, larp_exe);
    Err("Updates disabled for Cuba Libre".into())
}

/// Community links the launcher may open. Only these fixed URLs are accepted.
const COMMUNITY_LINKS: &[(&str, &str)] = &[
    ("upstream-github", "https://github.com/skuza-oss/vodka"),
    ("larpcity-releases", "https://github.com/larpcity/larp/releases"),
    ("nvidia-driver", "https://www.nvidia.com/en-us/geforce/drivers/"),
];

/// The folder `tequila.exe` runs from (its runtimes, the MFG ini), or the
/// launcher's own folder when tequila.exe is not chosen yet.
fn runtime_root(state: &Launcher, config: &Config) -> PathBuf {
    process::runtime_dir(&config.paths.larp_exe).unwrap_or_else(|_| state.base.clone())
}

#[tauri::command]
async fn pc_checks(state: State<'_, Launcher>, config: Config, console: String, texture: String) -> Reply<Vec<pcsetup::Check>> {
    let mut config = config;
    config.private_paths(&state.base);
    let root = runtime_root(&state, &config);
    async_runtime::spawn_blocking(move || pcsetup::run_checks(&config, &root, &console, &texture))
        .await
        .map_err(|error| error.to_string())
}

/// The row of PC Setup about the game folder alone: it takes no time, unlike the others.
#[tauri::command]
async fn check_game_folder(game_dir: PathBuf) -> Reply<pcsetup::Check> {
    async_runtime::spawn_blocking(move || pcsetup::check_game_files(&game_dir))
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
async fn pc_fix(state: State<'_, Launcher>, config: Config, id: String) -> Reply<String> {
    let mut config = config;
    config.private_paths(&state.base);
    let root = runtime_root(&state, &config);
    let result = async_runtime::spawn_blocking(move || pcsetup::apply(&id, &config, &root))
        .await
        .map_err(|error| error.to_string())?;
    reply(result)
}

#[tauri::command]
async fn native_state(config: Config) -> Reply<native::State> {
    async_runtime::spawn_blocking(move || reply(native::state(&config)))
        .await
        .map_err(|error| error.to_string())?
}

/// Whether a game runs: this launcher's, or one it did not start. The page rests while one does.
#[tauri::command(async)]
fn game_running(state: State<'_, Launcher>) -> bool {
    match state.runner.kind() {
        Some(process::Kind::Play) => true,
        // (That `tequila.exe` is at work for the launcher.)
        Some(_) => native::running(),
        None => game_state::sample(None, None).is_some(),
    }
}

#[tauri::command(async)]
fn mfg_status(config: Config) -> process::MfgStatus {
    process::mfg_status(&config)
}

/// Deletes what the native version made from the game's files. Returns the bytes freed.
#[tauri::command]
async fn clean_native(state: State<'_, Launcher>, config: Config) -> Reply<u64> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        reply((|| {
            let _operation = state
                .operations
                .try_lock()
                .map_err(|_| anyhow::anyhow!("Another launcher operation is in progress"))?;
            ensure!(!state.runner.busy(), "Stop Cuba Libre before deleting its files");
            native::clean(&config)
        })())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
fn find_saves(data_dir: PathBuf, extra: Option<PathBuf>) -> Vec<pcsetup::SaveSource> {
    pcsetup::find_saves(&data_dir, extra.as_deref())
}

#[derive(Clone, Copy)]
enum SaveAccess {
    Inspect,
    Replace,
}

// Take the same lock as start_process *before* checking the runner. Keep it
// through promotion and rollback. Readers must not see a half-finished swap.
fn with_saves<T>(state: &Launcher, access: SaveAccess, action: impl FnOnce() -> Result<T>) -> Result<T> {
    let _operation = state
        .operations
        .try_lock()
        .map_err(|_| anyhow::anyhow!("Another launcher operation is in progress"))?;
    if matches!(access, SaveAccess::Replace) {
        ensure!(!state.runner.busy(), "Stop Cuba Libre before replacing saves");
        // (Also one that an earlier launcher started.)
        ensure!(!native::running(), native::RUNNING);
    }
    action()
}

#[test]
fn save_replacement_excludes_launch_and_scan_until_rollback_finishes() {
    let state = Launcher {
        base: PathBuf::new(),
        operations: Arc::default(),
        settings_io: Arc::default(),
        runner: process::Runner::default(),
        discord: discord_rpc::DiscordRpcService::inert(),
    };
    let result: Result<()> = with_saves(&state, SaveAccess::Replace, || {
        assert!(state.operations.try_lock().is_err());
        for access in [SaveAccess::Inspect, SaveAccess::Replace] {
            assert!(with_saves(&state, access, || Ok(())).is_err());
        }
        anyhow::bail!("simulated rollback")
    });
    assert!(result.is_err());
    with_saves(&state, SaveAccess::Inspect, || Ok(())).unwrap();
}

async fn save_operation<T: Send + 'static>(
    state: State<'_, Launcher>,
    access: SaveAccess,
    action: impl FnOnce(&Launcher) -> Result<T> + Send + 'static,
) -> Reply<T> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || reply(with_saves(&state, access, || action(&state))))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn discover_external_saves(
    state: State<'_, Launcher>,
    data_dir: PathBuf,
    larp_exe: Option<PathBuf>,
    extra: Option<PathBuf>,
) -> Reply<saves::Scan> {
    save_operation(state, SaveAccess::Inspect, move |state| {
        let root = larp_exe.as_deref().and_then(Path::parent).unwrap_or(&state.base);
        saves::scan_save_sources(&saves::profile_data(&state.base, &data_dir)?, root, extra.as_slice())
    })
    .await
}

#[tauri::command]
async fn import_external_save(state: State<'_, Launcher>, source: PathBuf, data_dir: PathBuf) -> Reply<String> {
    save_operation(state, SaveAccess::Replace, move |state| {
        saves::import_saves_universal(&source, &saves::profile_data(&state.base, &data_dir)?)
    })
    .await
}

#[tauri::command]
async fn list_save_backups(state: State<'_, Launcher>, data_dir: PathBuf) -> Reply<Vec<saves::Backup>> {
    save_operation(state, SaveAccess::Inspect, move |state| {
        saves::list_save_backups(&saves::profile_data(&state.base, &data_dir)?)
    }).await
}

#[tauri::command]
async fn restore_save_backup(state: State<'_, Launcher>, data_dir: PathBuf, name: String) -> Reply<String> {
    save_operation(state, SaveAccess::Replace, move |state| {
        saves::restore_save_backup(&saves::profile_data(&state.base, &data_dir)?, &name)
    }).await
}

#[tauri::command]
async fn open_saves_folder(state: State<'_, Launcher>, data_dir: PathBuf) -> Reply<()> {
    save_operation(state, SaveAccess::Replace, move |state| {
        saves::open_saves_folder(&saves::profile_data(&state.base, &data_dir)?)
    }).await
}

#[tauri::command]
async fn import_saves(state: State<'_, Launcher>, source: PathBuf, data_dir: PathBuf) -> Reply<String> {
    save_operation(state, SaveAccess::Replace, move |state| {
        let _settings = state.settings_io.lock().unwrap();
        saves::import_saves_universal(&source, &saves::profile_data(&state.base, &data_dir)?)
    })
    .await
}

// Previous-install imports from Ememas07/tequila b42fc01 and dc78ab6 (GPL-3.0-or-later).
fn launcher_folder() -> Option<PathBuf> {
    std::env::current_exe().ok().and_then(|p| p.parent().map(|dir| dir.join("Play")))
}

#[tauri::command]
async fn inspect_tequila_install(
    state: State<'_, Launcher>,
    data_dir: PathBuf,
    cache_dir: Option<PathBuf>,
    custom_dir: Option<PathBuf>,
) -> Reply<migrate::TequilaInstallPreview> {
    let base = state.base.clone();
    async_runtime::spawn_blocking(move || {
        migrate::inspect_tequila_install(&base, &data_dir, launcher_folder().as_deref(), cache_dir.as_deref(), custom_dir.as_deref())
    })
    .await
    .map_err(|error| error.to_string())
}

#[tauri::command]
async fn import_from_tequila(
    state: State<'_, Launcher>,
    config: Config,
    source_dir: PathBuf,
    options: migrate::TequilaImportOptions,
) -> Reply<migrate::TequilaImportReport> {
    save_operation(state, SaveAccess::Replace, move |state| {
        let _settings = state.settings_io.lock().unwrap();
        let install_dir = launcher_folder();
        if options.shaders && let Some(install) = &install_dir {
            native::stop_later(&install.join("native"))?;
        }
        let mut config = config;
        config.private_paths(&state.base);
        migrate::import_from_tequila(&state.base, install_dir.as_deref(), config, &source_dir, &options)
    })
    .await
}

#[tauri::command]
fn inspect_vodka_profile(
    state: State<'_, Launcher>,
    data_dir: PathBuf,
    custom_dir: Option<PathBuf>,
) -> migrate::VodkaProfilePreview {
    migrate::inspect_vodka_profile(&state.base, &data_dir, custom_dir.as_deref())
}

#[tauri::command]
async fn import_from_vodka(
    state: State<'_, Launcher>,
    config: Config,
    source_dir: PathBuf,
    options: migrate::VodkaImportOptions,
) -> Reply<migrate::VodkaImportReport> {
    let access = if options.saves { SaveAccess::Replace } else { SaveAccess::Inspect };
    save_operation(state, access, move |state| {
        let _settings = state.settings_io.lock().unwrap();
        let mut config = config;
        config.private_paths(&state.base);
        migrate::import_from_vodka(&state.base, config, &source_dir, &options)
    })
    .await
}

#[tauri::command]
fn open_link(name: String) -> Reply<()> {
    reply((|| {
        let url = COMMUNITY_LINKS
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, url)| *url)
            .context("Unknown link")?;
        let explorer = std::env::var_os("WINDIR")
            .map(PathBuf::from)
            .context("The Windows folder could not be located")?
            .join("explorer.exe");
        process::command(explorer)
            .arg(url)
            .spawn()
            .context("Opening the link in your browser")?;
        Ok(())
    })())
}

#[tauri::command]
fn native_progress_action(state: State<'_, Launcher>, action: String) -> Reply<()> {
    reply(state.runner.native_progress_action(&action))
}

#[tauri::command]
fn open_logs(state: State<'_, Launcher>) -> Reply<()> {
    reply((|| {
        let logs = state.base.join("logs");
        fs::create_dir_all(&logs).context("Creating the logs folder")?;
        let explorer = std::env::var_os("WINDIR")
            .map(PathBuf::from)
            .context("The Windows folder could not be located")?
            .join("explorer.exe");
        process::command(explorer)
            .arg(logs)
            .spawn()
            .context("Opening the logs folder")?;
        Ok(())
    })())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SupportBundle {
    text: String,
    saved_to: String,
}

#[tauri::command]
fn support_bundle(state: State<'_, Launcher>) -> Reply<SupportBundle> {
    reply((|| {
        let hardware = hardware::detect();
        let env = state.runner.last_launch_env();
        let (text, saved_to) =
            support::collect(&state.base, &hardware, &env, env!("TEQUILA_BUILD_ID"))?;
        Ok(SupportBundle { text, saved_to })
    })())
}

/// The build's identity (`build.rs`), kept in the executable as
/// `TEQUILA-BUILD-ID:<id>;`.
#[used]
static BUILD_ID: &str = concat!("TEQUILA-BUILD-ID:", env!("TEQUILA_BUILD_ID"), ";");

// Adapted from VODKA v0.8.1 (da4549a), GPL-3.0-or-later.
fn portable_directory(dir: &Path) -> bool {
    // Native Windows file lookup accepts mixed-case marker names.
    ["tequila-portable.txt", "vodka-portable.txt", "launcher-config.json"]
        .iter()
        .any(|name| dir.join(name).is_file())
}

#[test]
fn portable_markers_and_existing_config_each_enable_portable_mode() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    for name in ["tequila-portable.txt", "vodka-portable.txt", "launcher-config.json"] {
        let path = dir.join(name);
        fs::write(&path, b"").unwrap();
        assert!(portable_directory(dir), "{name}");
        fs::remove_file(path).unwrap();
        assert!(!portable_directory(dir));
    }
}

#[test]
fn portable_mode_requires_a_marker_file_or_config() {
    let tmp = tempfile::tempdir().unwrap();
    assert!(!portable_directory(tmp.path()));
    fs::create_dir(tmp.path().join("tequila-portable.txt")).unwrap();
    fs::write(tmp.path().join("launcher-config.json.bak"), b"").unwrap();
    assert!(!portable_directory(tmp.path()));
}

#[cfg(windows)]
#[test]
fn portable_marker_accepts_mixed_case_on_windows() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("Tequila-Portable.TXT"), b"").unwrap();
    assert!(portable_directory(tmp.path()));
}

#[test]
fn portable_defaults_use_the_launcher_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    fs::write(dir.join("vodka-portable.txt"), b"").unwrap();
    let base = Some(dir).filter(|dir| portable_directory(dir)).unwrap();
    let paths = Config::initial(base).paths;
    let overridden = |key| std::env::var_os(key).is_some_and(|value| !value.is_empty());
    // Like VODKA #709, explicit overrides and packaged game data take precedence.
    let packaged = paths.game_dir.join("data");
    if !overridden("LARP_DATA_DIR") && !(packaged.is_absolute() && packaged.is_dir()) {
        assert_eq!(paths.data_dir, dir.join("data"));
    }
    if !overridden("LARP_CACHE_DIR") {
        assert_eq!(paths.cache_dir, dir.join("cache"));
    }
}

/// Keep the portable release self-contained even when a shortcut starts in a different folder.
fn public_profile(exe: &Path) -> Result<PathBuf> {
    let root = exe.parent().context("Missing Cuba Libre installation folder")?;
    ensure!(root.join("Play").is_dir(), "Extract Cuba Libre.exe and the entire Play folder together.");
    let base = root.join("Profile");
    config::writable_dir(&base)?;
    laptop::seed_if_fresh(root, &base)?;
    for folder in ["webview", "data", "cache"] {
        let path = base.join(folder);
        fs::create_dir_all(&path).with_context(|| format!("Creating {}", path.display()))?;
    }
    let keyboard = base.join("bindings.ini");
    if !keyboard.try_exists()? {
        bindings::save(&keyboard, bindings::Bindings::default())?;
    }
    ensure!(keyboard.is_file(), "Expected a file at {}", keyboard.display());
    let saved = base.join("launcher-config.json");
    if !saved.try_exists()? {
        Config::initial(&base).save(&base)?;
    }
    ensure!(saved.is_file(), "Expected a file at {}", saved.display());
    Ok(base)
}

#[test]
fn public_install_makes_an_empty_portable_profile() {
    let temp = tempfile::tempdir().unwrap();
    let play = temp.path().join("Cuba Libre İstanbul").join("Play");
    fs::create_dir_all(&play).unwrap();
    let exe = play.parent().unwrap().join("Cuba Libre.exe");
    fs::write(play.join("tequila.exe"), b"stub").unwrap();
    let base = public_profile(&exe).unwrap();
    assert_eq!(base, play.parent().unwrap().join("Profile"));
    let cfg = Config::load(&base).unwrap();
    assert!(cfg.paths.game_dir.as_os_str().is_empty());
    assert!(cfg.paths.shader_replace.as_os_str().is_empty());
    assert_eq!(cfg.paths.larp_exe, play.join("tequila.exe"));
    assert_eq!(cfg.paths.cache_dir, base.join("cache"));
    assert_eq!(cfg.paths.data_dir, base.join("data"));
    assert_eq!(cfg.paths.bindings, base.join("bindings.ini"));
    assert!(cfg.paths.cache_dir.read_dir().unwrap().next().is_none());
    assert!(cfg.paths.data_dir.read_dir().unwrap().next().is_none());
    assert!(bindings::load(&cfg.paths.bindings, false).unwrap().exists);
    assert!(!cfg.discord.enabled);
    assert!(!cfg.launch.use_mfg_unlocker);
    assert_eq!(cfg.launch.engine, "native");
    assert_eq!(cfg.launch.rt, "hardware");
    assert!(updater::REPO.is_empty());
    for (field, path) in [
        ("cacheDir", &cfg.paths.cache_dir), ("dataDir", &cfg.paths.data_dir),
        ("larpExe", &cfg.paths.larp_exe), ("bindings", &cfg.paths.bindings),
    ] {
        validate_path(field, path).unwrap();
    }
}

#[test]
fn public_install_preserves_existing_choices_and_repairs_only_missing_files() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("Play")).unwrap();
    let exe = dir.path().join("Cuba Libre.exe");
    let base = public_profile(&exe).unwrap();
    let mut cfg = Config::load(&base).unwrap();
    cfg.paths.game_dir = dir.path().join("Player's game");
    cfg.launch.private_light = "high".into();
    cfg.save(&base).unwrap();
    let save = cfg.paths.data_dir.join("sample.save");
    fs::write(&save, b"preserve").unwrap();
    fs::write(&cfg.paths.bindings, b"MoveUp = Up\n").unwrap();
    assert_eq!(public_profile(&exe).unwrap(), base);
    let restored = Config::load(&base).unwrap();
    assert_eq!(restored.paths.game_dir, cfg.paths.game_dir);
    assert_eq!(restored.launch.private_light, "high");
    assert_eq!(fs::read(&cfg.paths.bindings).unwrap(), b"MoveUp = Up\n");
    fs::remove_file(&cfg.paths.bindings).unwrap();
    public_profile(&exe).unwrap();
    assert!(bindings::load(&cfg.paths.bindings, false).unwrap().exists);
    assert_eq!(fs::read(save).unwrap(), b"preserve");
    assert_eq!(Config::load(&base).unwrap().launch.private_light, "high");
}

#[test]
fn public_install_refuses_to_write_above_a_loose_executable() {
    let dir = tempfile::tempdir().unwrap();
    assert!(public_profile(&dir.path().join("Cuba Libre.exe")).is_err());
    assert!(!dir.path().join("Profile").exists());
}

// No launcher commands or profile initialization until this Windows user has
// accepted the exact terms in the extracted package.
#[tauri::command]
fn runtime_terms(app: AppHandle, accepted_revision: Option<String>) -> Reply<Option<runtime_terms::Review>> {
    reply((|| {
        if app.try_state::<Launcher>().is_some() {
            return Ok(None);
        }
        let exe = std::env::current_exe()?;
        let root = exe.parent().context("Missing Cuba Libre installation folder")?;
        let receipts = app.path().local_data_dir()?.join("Cuba Libre").join("RuntimeTerms");
        let review = runtime_terms::load(&root.join("Play"))?;
        if !review.admitted(&receipts, accepted_revision.as_deref())? {
            return Ok(Some(review));
        }
        app.manage(Launcher {
            base: public_profile(&exe)?,
            operations: Arc::default(),
            settings_io: Arc::default(),
            runner: process::Runner::default(),
            discord: discord_rpc::DiscordRpcService::inert(),
        });
        Ok(None)
    })())
}

type Request = tauri::ipc::Invoke<tauri::Wry>;

fn after_terms(handler: impl Fn(Request) -> bool) -> impl Fn(Request) -> bool {
    move |invoke| {
        let ready = invoke.message.webview_ref().try_state::<Launcher>().is_some();
        if !runtime_terms::allows(invoke.message.command(), ready) {
            invoke.resolver.reject("Review the Microsoft runtime terms before continuing.");
            return true;
        }
        handler(invoke)
    }
}

fn main() {
    #[cfg(windows)]
    platform::dll_search::restrict();
    std::hint::black_box(BUILD_ID);
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let exe = std::env::current_exe()?;
            let root = exe.parent().context("Missing Cuba Libre installation folder")?;
            if !root.join("Play").is_dir() {
                return Err("Extract Cuba Libre.exe and the entire Play folder together.".into());
            }
            // A fresh laptop install needs Profile to be absent until the
            // preset is seeded. Declining must not create a partial profile.
            let profile = config::writable_dir(&root.join("Profile"))?;
            let webview_data = if profile.try_exists()? {
                let path = profile.join("webview");
                fs::create_dir_all(&path)?;
                path
            } else {
                let fresh = tempfile::Builder::new().prefix("cuba-first-run-").tempdir()?;
                let path = fresh.path().to_owned();
                app.manage(fresh);
                path
            };
            let window = &app.config().app.windows[0];
            let win = tauri::WebviewWindowBuilder::from_config(app, window)?
                .data_directory(webview_data)
                .center()
                .build()?;
            let _ = win.center();
            Ok(())
        })
        .on_window_event(|window, event| {
            if matches!(event, WindowEvent::CloseRequested { .. }) {
                let Some(state) = window.try_state::<Launcher>() else { return };
                state.discord.shutdown();
                let _ = state.runner.stop();
            }
        })
        .invoke_handler(after_terms(tauri::generate_handler![
            runtime_terms,
            bootstrap,
            hardware_info,
            check_path,
            save_config,
            load_settings,
            save_settings,
            export_settings,
            ps5_pro_preset_values,
            import_settings,
            has_settings_backup,
            apply_ps5_pro_preset,
            apply_console_preset,
            restore_settings_backup,
            load_bindings,
            save_bindings,
            reset_bindings,
            start_process,
            stop_process,
            native_progress_action,
            runtime_status,
            install_runtimes,
            import_runtime,
            check_update,
            install_update,
            open_logs,
            support_bundle,
            open_link,
            discord_rpc_status,
            open_discord_regions,
            pc_checks,
            check_game_folder,
            pc_fix,
            native_state,
            clean_native,
            game_running,
            mfg_status,
            find_saves,
            import_saves,
            discover_external_saves,
            import_external_save,
            list_save_backups,
            restore_save_backup,
            open_saves_folder,
            inspect_tequila_install,
            import_from_tequila,
            inspect_vodka_profile,
            import_from_vodka,
            mods::list_mods,
            mods::set_mod_enabled,
            mods::install_mods,
            mods::remove_mod,
            mods::move_mod,
            mods::set_mods_off,
            mods::open_mods_folder,
            trophies::list_trophies,
            benchmark::benchmark_available,
            benchmark::open_benchmark_results,
            benchmark::latest_benchmark_result,
        ]))
        .run(tauri::generate_context!())
        .expect("Cuba Libre failed to start");
}
