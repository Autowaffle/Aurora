//! Controller setup taken from the installed Steam: which layout the player
//! picked per game and controller, the controller's own calibration, and
//! whether Steam Input is on for a game. Read-only; Steam's files stay Steam's.
//!
//! Also holds a game's controller session: the virtual pads and the layout
//! they run, for as long as the game does.

use crate::input_config::{self, BindingChoice, ResolvedLayout};
use crate::pads::{self, ControllerFamily, PadId};
use model::AppId;
use net::Connection;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use vdf::controller::LayoutDocument;
use vdf::steam_input::Layout;

/// Calibration Steam stores for one controller. `None` means Steam's default.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SteamCalibration {
    pub left_deadzone: Option<f32>,
    pub right_deadzone: Option<f32>,
    pub rumble: Option<bool>,
    /// A and B, and X and Y, swapped.
    pub nintendo_layout: Option<bool>,
}

/// The layout Steam has selected for a game on one controller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SteamLayout {
    File(PathBuf),
    Workshop(u64),
}

/// Steam's per-game controller switches, in Water's terms.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct AppControls {
    /// 0 default, 1 enable, 2 disable.
    mode: u8,
    rumble: Option<bool>,
}

#[derive(Default)]
struct Source {
    root: PathBuf,
    account: u32,
    apps: HashMap<AppId, AppControls>,
}

static SOURCE: OnceLock<Mutex<Source>> = OnceLock::new();

fn source() -> std::sync::MutexGuard<'static, Source> {
    SOURCE.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

fn enabled() -> bool {
    cfg!(target_os = "linux") && pads::settings().steam_import
}

/// Read Steam's per-game switches again. Steam may have changed them since.
pub fn refresh(steam_root: &Path, account: u32) {
    let apps = if steam_root.as_os_str().is_empty() || account == 0 { HashMap::new() } else { read_apps(steam_root, account) };
    *source() = Source { root: steam_root.to_path_buf(), account, apps };
}

/// Read them again from the same Steam install.
pub(crate) fn reload() {
    let (root, account) = { let s = source(); (s.root.clone(), s.account) };
    refresh(&root, account);
}

/// What a non-Steam game is called in Steam, which its layouts are filed under.
pub(crate) fn shortcut_name(steam_app_id: Option<AppId>) -> Option<String> {
    let id = steam_app_id.filter(|id| *id != 0)?;
    let (root, account) = { let s = source(); (s.root.clone(), s.account) };
    local::shortcuts::load(&root, Some(account)).into_iter().find(|s| s.app_id == id).map(|s| s.name)
}

fn read_apps(steam_root: &Path, account: u32) -> HashMap<AppId, AppControls> {
    let path = steam_root.join("userdata").join(account.to_string()).join("config").join("localconfig.vdf");
    let Some(doc) = std::fs::read_to_string(path).ok().and_then(|text| vdf::parse(&text).ok()) else { return HashMap::new() };
    let Some(apps) = doc.path(&["UserLocalConfigStore", "apps"]) else { return HashMap::new() };
    apps.iter()
        .filter_map(|(id, app)| {
            let app = app.as_obj()?;
            // Steam counts 0 off, 1 default, 2 on.
            let mode = match app.str("UseSteamControllerConfig") {
                Some("0") => 2,
                Some("2") => 1,
                _ => 0,
            };
            let rumble = match app.str("SteamControllerRumble").and_then(|v| v.parse::<i32>().ok()) {
                Some(0) => Some(false),
                Some(1..) => Some(true),
                _ => None,
            };
            let controls = AppControls { mode, rumble };
            (controls != AppControls::default()).then_some((id.parse().ok()?, controls))
        })
        .collect()
}

/// Steam's switch for a game, unless the player turned the import off.
fn app_mode(app_id: AppId) -> u8 {
    if enabled() { source().apps.get(&app_id).map_or(0, |a| a.mode) } else { 0 }
}

fn config_dir(steam_root: &Path, account: u32) -> PathBuf {
    steam_root.join("steamapps").join("common").join("Steam Controller Configs").join(account.to_string()).join("config")
}

/// Regular files directly in the config folder whose name passes `keep`, newest first.
fn config_files(dir: &Path, keep: impl Fn(&str) -> bool) -> Vec<PathBuf> {
    let mut files: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().take(1024).flatten()
        .filter(|e| e.file_name().to_str().is_some_and(|n| keep(&n.to_ascii_lowercase())))
        .filter_map(|e| Some((e.metadata().ok().filter(|m| m.is_file())?.modified().ok()?, e.path())))
        .collect();
    files.sort_by(|a, b| b.cmp(a));
    files.into_iter().map(|(_, path)| path).collect()
}

fn device_prefix(kind: &str, pad: PadId) -> String {
    // Steam writes the ids without leading zeros.
    format!("{kind}_{:x}-{:x}-", pad.vendor, pad.product)
}

/// Steam's calibration for a controller. The file of the last used
/// controller of this model wins, value by value, because Steam keeps
/// several for one that connects in more than one way.
pub(crate) fn calibration(steam_root: &Path, account: u32, pad: PadId) -> SteamCalibration {
    let prefix = device_prefix("preferences", pad);
    let mut found = SteamCalibration::default();
    let files = config_files(&config_dir(steam_root, account), |name| {
        name.ends_with(".vdf")
            && (name.starts_with(&prefix)
                // PlayStation pads are filed under their serial number.
                || pad.family == ControllerFamily::PlayStation && name.starts_with("preferences_ds"))
    });
    for path in files {
        let Some(doc) = std::fs::read_to_string(path).ok().and_then(|text| vdf::parse(&text).ok()) else { continue };
        let Some(values) = doc.obj("ControllerPersonalization") else { continue };
        let number = |key| values.str(key).and_then(|v| v.parse::<i32>().ok()).filter(|v| *v >= 0);
        let radius = |key| number(key).map(|v| (v as f32 / 32767.0).min(0.95));
        found.left_deadzone = found.left_deadzone.or_else(|| radius("stick_left_deadzone"));
        found.right_deadzone = found.right_deadzone.or_else(|| radius("stick_right_deadzone"));
        found.rumble = found.rumble.or_else(|| number("rumble").map(|v| v != 0));
        found.nintendo_layout = found.nintendo_layout.or_else(|| number("reverse_button_diamond_layout_v2").map(|v| v != 0));
    }
    found
}

/// Steam's names for controllers like this one, best first.
fn controller_types(pad: PadId) -> &'static [&'static str] {
    match pad.family {
        ControllerFamily::PlayStation if matches!(pad.product, 0x05c4 | 0x09cc | 0x0ba0) => &["ps4", "ps5"],
        ControllerFamily::PlayStation => &["ps5", "ps4"],
        ControllerFamily::SwitchPro => &["switch_pro", "generic"],
        ControllerFamily::Xbox => &["xboxone", "xbox360", "xboxelite", "generic"],
        ControllerFamily::Generic => &["generic", "xboxone", "xbox360"],
    }
}

/// The layout Steam has selected for `game` on this controller: the exact
/// controller first, then its type. `game` is the app id, or the name of a
/// non-Steam game.
pub(crate) fn selected_layout(steam_root: &Path, account: u32, game: &str, pad: PadId) -> Option<SteamLayout> {
    let dir = config_dir(steam_root, account);
    let prefix = device_prefix("configset", pad);
    let mut sets = config_files(&dir, |name| name.starts_with(&prefix) && name.ends_with(".vdf"));
    sets.extend(controller_types(pad).iter().map(|kind| dir.join(format!("configset_controller_{kind}.vdf"))));
    // Folders of non-Steam games are named after them, and so are their entries.
    let game = game.to_lowercase();
    if game.is_empty() || game.contains(['/', '\\']) || game.starts_with('.') {
        return None;
    }
    sets.into_iter().find_map(|path| {
        let doc = vdf::parse(&std::fs::read_to_string(&path).ok()?).ok()?;
        let entry = doc.obj("controller_config")?.obj(&game)?;
        if let Some(id) = entry.u64("workshop").filter(|id| *id != 0) {
            return Some(SteamLayout::Workshop(id));
        }
        if let Some(name) = entry.str("template").filter(|n| !n.is_empty() && !n.contains(['/', '\\'])) {
            let file = steam_root.join("controller_base").join("templates").join(name);
            return file.is_file().then_some(SteamLayout::File(file));
        }
        entry.get("autosave")?;
        let file = path.file_name()?.to_str()?.split_once('_')?.1.to_string();
        let path = dir.join(&game).join(file);
        path.is_file().then_some(SteamLayout::File(path))
    })
}

/// Whether Steam has a layout chosen for `game` on any controller.
fn has_layout(steam_root: &Path, account: u32, game: &str) -> bool {
    let game = game.to_lowercase();
    let sets = config_files(&config_dir(steam_root, account), |name| name.starts_with("configset_") && name.ends_with(".vdf"));
    !game.is_empty()
        && sets.into_iter().any(|path| {
            std::fs::read_to_string(path).ok().and_then(|text| vdf::parse(&text).ok())
                .is_some_and(|doc| doc.obj("controller_config").and_then(|c| c.obj(&game)).is_some())
        })
}

/// What the settings page shows for a connected controller.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SteamControllerStatus {
    pub calibration: SteamCalibration,
    /// Games with a layout of their own for this controller.
    pub layouts: usize,
}

/// What Steam has stored for a controller, or `None` without a usable Steam install.
pub fn status(vendor: u16, product: u16, family: ControllerFamily) -> Option<SteamControllerStatus> {
    let pad = PadId { vendor, product, family };
    let (root, account) = { let s = source(); (s.root.clone(), s.account) };
    let dir = config_dir(&root, account);
    if !cfg!(target_os = "linux") || account == 0 || !dir.is_dir() {
        return None;
    }
    let prefix = device_prefix("configset", pad);
    let mut sets = config_files(&dir, |name| name.starts_with(&prefix) && name.ends_with(".vdf"));
    sets.extend(controller_types(pad).iter().map(|kind| dir.join(format!("configset_controller_{kind}.vdf"))));
    let games: std::collections::BTreeSet<String> = sets.iter()
        .filter_map(|p| vdf::parse(&std::fs::read_to_string(p).ok()?).ok())
        .filter_map(|doc| Some(doc.obj("controller_config")?.iter().map(|(game, _)| game.to_string()).collect::<Vec<_>>()))
        .flatten()
        .filter(|game| selected_layout(&root, account, game, pad).is_some())
        .collect();
    Some(SteamControllerStatus { calibration: calibration(&root, account, pad), layouts: games.len() })
}

/// Water's calibration, with what Steam has stored for the first controller on top.
pub(crate) fn with_steam_calibration(mut calibration: pads::PadCalibration) -> pads::PadCalibration {
    if let Some(pad) = first_pad() {
        let (root, account) = { let s = source(); (s.root.clone(), s.account) };
        let steam = self::calibration(&root, account, pad);
        calibration.left_deadzone = steam.left_deadzone.unwrap_or(calibration.left_deadzone);
        calibration.right_deadzone = steam.right_deadzone.unwrap_or(calibration.right_deadzone);
        calibration.nintendo_layout = steam.nintendo_layout.unwrap_or(calibration.nintendo_layout);
    }
    calibration
}

/// The controller that looks up a layout where only one can be shown.
pub(crate) fn first_pad() -> Option<PadId> {
    if enabled() { pads::connected_summary().pads.first().copied() } else { None }
}

// ------------------------------------------------------------------ a game's session

/// The game a controller session is for.
pub(crate) struct Game {
    /// Water's id, which its own layout choice is stored under.
    pub app_id: AppId,
    /// Steam's id: the app's, or the one of the shortcut.
    pub steam_app_id: AppId,
    /// What Steam files its layouts under (see [`selected_layout`]).
    pub steam_name: String,
    pub install_dir: PathBuf,
    pub launch_mode: u8,
    /// Our steamclient serves the game, so it can answer the game's own Steam Input actions.
    pub native_actions: bool,
}

/// Virtual pads running a layout, until dropped.
pub(crate) struct ControllerSession {
    id: u64,
    include_xbox: bool,
    stop: Arc<AtomicBool>,
}

impl Drop for ControllerSession {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        pads::clear_layouts(self.id);
        pads::stop_virtual_pads(self.include_xbox);
    }
}

/// Translate the controllers for a game, if it needs that. Returns `None`
/// when the game should see the controllers as they are.
pub(crate) fn begin(game: Game, conn: Option<Connection>, applied: impl Fn(String) + Send + Sync + 'static) -> Option<ControllerSession> {
    let mode = effective_mode(game.app_id, game.steam_app_id, game.launch_mode);
    let settings = pads::settings();
    if !pads::resolve_steam_input(mode, &settings.families).enabled {
        return None;
    }
    let summary = pads::ready_summary();
    let custom = input_config::app_binding(game.app_id) != BindingChoice::Auto;
    let (root, account) = { let s = source(); (s.root.clone(), s.account) };
    let from_steam = enabled()
        && if summary.pads.is_empty() {
            // The controller may be switched on after the game.
            has_layout(&root, account, &game.steam_name)
        } else {
            summary.pads.iter().any(|pad| selected_layout(&root, account, &game.steam_name, *pad).is_some())
        };
    let include_xbox = mode == 1 || custom || from_steam;
    if !include_xbox && summary.non_xbox_enabled == 0 {
        return None;
    }
    if cfg!(target_os = "linux") && !summary.sdl_active {
        tracing::warn!("controllers: this game needs controller translation, but SDL3 isn't available");
        return None;
    }
    if !pads::start_virtual_pads(include_xbox) {
        tracing::warn!("controllers: this game needs controller translation, but {} is unavailable ({})", pads::virtual_pad_backend(), pads::virtual_pad_hint());
        return None;
    }
    tracing::info!("controllers: translating through a virtual Xbox 360 pad ({})", pads::virtual_pad_backend());
    let stop = Arc::new(AtomicBool::new(false));
    static NEXT_ID: AtomicU64 = AtomicU64::new(1);
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let session = ControllerSession { id, include_xbox, stop: stop.clone() };
    if cfg!(target_os = "linux") {
        // Controller calibration applies from the start, the layout as soon as it's found.
        publish(id, &game, &root, account, &HashMap::new(), &HashMap::new());
        let run = follow(id, game, root, account, conn, stop, applied);
        match tokio::runtime::Handle::try_current() {
            Ok(runtime) => drop(runtime.spawn(run)),
            Err(_) => {
                let spawned = std::thread::Builder::new().name("controller-layout".into()).spawn(move || {
                    if let Ok(runtime) = tokio::runtime::Builder::new_current_thread().enable_all().build() {
                        runtime.block_on(run);
                    }
                });
                if let Err(e) = spawned {
                    tracing::warn!("controllers: couldn't watch the layout: {e}");
                }
            }
        }
    }
    Some(session)
}

/// The per-game controller switch: Water's own first, then Steam's.
pub(crate) fn effective_mode(app_id: AppId, steam_app_id: AppId, launch_mode: u8) -> u8 {
    match pads::effective_controller_override(app_id, launch_mode) {
        0 => app_mode(steam_app_id),
        mode => mode,
    }
}

/// The app id Steam files its guide button chord layout under.
const CHORDS: &str = "443510";

/// What the guide button chords with: the layout chosen in Steam, or else
/// Steam's own default.
async fn chord_layout(conn: Option<&Connection>, account: u32, root: &Path, pad: PadId) -> Option<Arc<Layout>> {
    let chosen = match selected_layout(root, account, CHORDS, pad) {
        Some(SteamLayout::File(path)) => std::fs::read_to_string(path).ok(),
        Some(SteamLayout::Workshop(id)) => match conn {
            Some(conn) => input_config::workshop_file(conn, CHORDS.parse().unwrap_or_default(), id).await,
            None => None,
        },
        None => None,
    };
    let text = chosen.or_else(|| {
        controller_types(pad).iter().chain(&["xboxone"])
            .find_map(|kind| std::fs::read_to_string(root.join("controller_base").join(format!("chord_{kind}.vdf"))).ok())
    })?;
    let doc = LayoutDocument::parse(&text).ok()?;
    // A file without any sets would turn into a plain gamepad.
    doc.mappings().obj("preset")?;
    Some(Arc::new(Layout::compile(&doc)))
}

/// Keep the layouts current: the player can switch them, and connect another controller.
async fn follow(
    id: u64, game: Game, root: PathBuf, account: u32, conn: Option<Connection>, stop: Arc<AtomicBool>, applied: impl Fn(String) + Send + Sync,
) {
    let mut current = None;
    while !stop.load(Ordering::Acquire) {
        let (revision, choice) = input_config::selection(game.app_id);
        let connected = pads::connected_summary().pads;
        if current.as_ref() != Some(&(revision, connected.clone())) {
            let mut layouts = HashMap::new();
            let mut chords = HashMap::new();
            let mut sources: Vec<String> = Vec::new();
            for pad in &connected {
                if enabled() && let Some(layout) = chord_layout(conn.as_ref(), account, &root, *pad).await {
                    chords.insert(*pad, layout);
                }
                let steam = enabled().then_some((game.steam_name.as_str(), *pad));
                let resolved = input_config::resolve_layout(
                    conn.as_ref(), game.app_id, account, &root, &game.install_dir, &choice, None, steam,
                ).await;
                let compiled = compile(&resolved, choice != BindingChoice::Auto);
                if compiled.as_ref().is_some_and(|c| c.native) && !game.native_actions {
                    tracing::info!("controllers: {} is made of the game's own actions, which this launch can't use", resolved.source);
                } else if let Some(layout) = compiled {
                    if !sources.contains(&resolved.source) {
                        sources.push(resolved.source.clone());
                    }
                    layouts.insert(*pad, layout);
                }
            }
            if stop.load(Ordering::Acquire) {
                return;
            }
            publish(id, &game, &root, account, &layouts, &chords);
            for source in &sources {
                tracing::info!("controllers: using layout {source}");
            }
            applied(sources.join(", "));
            current = Some((revision, connected));
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

/// A layout with the game's own actions, which only our steamclient can answer.
struct Compiled {
    layout: Arc<Layout>,
    native: bool,
}

/// Controllers with the parts of a normal gamepad, by Steam's names.
const GAMEPADS: [&str; 7] = ["xboxone", "xbox360", "xboxelite", "generic", "ps4", "ps5", "switch_pro"];

fn compile(resolved: &ResolvedLayout, chosen: bool) -> Option<Compiled> {
    let doc = LayoutDocument::parse(&resolved.text).ok()?;
    let native = !doc.native_actions().is_empty();
    // An official layout for a controller with other parts (trackpads instead of a stick) would leave sticks dead.
    let kind = doc.mappings().str("controller_type").unwrap_or_default().trim_start_matches("controller_").to_string();
    if !chosen && !resolved.from_player() && !GAMEPADS.contains(&kind.as_str()) {
        tracing::info!("controllers: skipping {}, it is for another kind of controller ({kind})", resolved.source);
        return None;
    }
    let layout = Layout::compile(&doc);
    let missing: Vec<&str> = layout.unsupported().collect();
    if !missing.is_empty() && !native {
        tracing::warn!("controllers: {} uses features Water doesn't have yet: {}", resolved.source, missing.join("; "));
    }
    Some(Compiled { layout: Arc::new(layout), native })
}

fn publish(
    id: u64, game: &Game, root: &Path, account: u32, layouts: &HashMap<PadId, Compiled>, chords: &HashMap<PadId, Arc<Layout>>,
) {
    let import = enabled();
    let app_rumble = if import { source().apps.get(&game.steam_app_id).and_then(|a| a.rumble) } else { None };
    let mut pads_out = HashMap::new();
    for pad in pads::connected_summary().pads {
        let steam = if import { calibration(root, account, pad) } else { SteamCalibration::default() };
        let compiled = layouts.get(&pad);
        pads_out.insert(pad, pads::HostPad {
            chords: chords.get(&pad).cloned(),
            // The game's own actions are answered on the other side, from an untouched pad.
            raw: game.native_actions && compiled.is_some_and(|c| c.native),
            layout: compiled.filter(|c| !c.native).map(|c| c.layout.clone()),
            // The layout's own choice comes first, then Steam's for the game.
            calibration: SteamCalibration {
                rumble: compiled.and_then(|c| c.layout.rumble()).or(app_rumble).or(steam.rumble),
                ..steam
            },
        });
    }
    pads::set_layouts(id, pads_out);
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAD: PadId = PadId { vendor: 0x2dc8, product: 0x310a, family: ControllerFamily::Xbox };
    const DUALSENSE: PadId = PadId { vendor: 0x054c, product: 0x0ce6, family: ControllerFamily::PlayStation };
    const ACCOUNT: u32 = 42;

    /// A Steam folder with `files`, relative to the account's controller configs.
    struct Steam(PathBuf);

    impl Steam {
        fn new(name: &str, files: &[(&str, &str)]) -> Self {
            let steam = Self(std::env::temp_dir().join(format!("water-steam-controls-{name}-{}", std::process::id())));
            let _ = std::fs::remove_dir_all(&steam.0);
            for (file, text) in files {
                steam.write(&format!("steamapps/common/Steam Controller Configs/{ACCOUNT}/config/{file}"), text);
            }
            steam
        }

        fn write(&self, file: &str, text: &str) {
            let path = self.0.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }

        fn layout(&self, game: &str, pad: PadId) -> Option<SteamLayout> {
            selected_layout(&self.0, ACCOUNT, game, pad)
        }
    }

    impl Drop for Steam {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn knows_a_layout_before_the_controller_is_on() {
        let steam = Steam::new("any-layout", &[("configset_controller_xbox360.vdf", r#""controller_config" { "252950" { "workshop" "7" } }"#)]);
        assert!(has_layout(&steam.0, ACCOUNT, "252950"));
        assert!(!has_layout(&steam.0, ACCOUNT, "730"));
        assert!(!has_layout(&steam.0, ACCOUNT, ""));
    }

    #[test]
    fn finds_the_layout_steam_uses_for_each_controller() {
        let steam = Steam::new("layouts", &[
            ("configset_2dc8-310a-123.vdf", r#""controller_config" { "10" { "autosave" "1" } }"#),
            ("configset_controller_xboxone.vdf", r#""controller_config" { "10" { "autosave" "1" } "20" { "workshop" "777" } "my old game" { "autosave" "1" } "30" { "template" "pad.vdf" } "40" { "autosave" "1" } }"#),
            ("configset_controller_ps5.vdf", r#""controller_config" { "20" { "workshop" "888" } }"#),
            ("10/2dc8-310a-123.vdf", "exact"),
            ("10/controller_xboxone.vdf", "by type"),
            ("my old game/controller_xboxone.vdf", "shortcut"),
        ]);
        steam.write("controller_base/templates/pad.vdf", "template");
        let file = |layout: Option<SteamLayout>| match layout {
            Some(SteamLayout::File(path)) => std::fs::read_to_string(path).unwrap(),
            other => panic!("{other:?}"),
        };
        assert_eq!(file(steam.layout("10", PAD)), "exact");
        assert_eq!(file(steam.layout("10", PadId { product: 1, ..PAD })), "by type");
        assert_eq!(file(steam.layout("30", PAD)), "template");
        // Non-Steam games go by their name, in lower case.
        assert_eq!(file(steam.layout("My Old Game", PAD)), "shortcut");
        assert_eq!(steam.layout("20", PAD), Some(SteamLayout::Workshop(777)));
        assert_eq!(steam.layout("20", DUALSENSE), Some(SteamLayout::Workshop(888)));
        assert_eq!(steam.layout("10", DUALSENSE), None);
        // Listed, but the file is gone.
        assert_eq!(steam.layout("40", PAD), None);
        for name in ["", "..", "../10", "a/b"] {
            assert_eq!(steam.layout(name, PAD), None);
        }
    }

    #[test]
    fn reads_the_controllers_own_calibration() {
        let steam = Steam::new("calibration", &[
            ("preferences_2dc8-310a-123.vdf", r#""ControllerPersonalization" { "rumble" "0" "stick_left_deadzone" "3277" "stick_right_deadzone" "-1" "reverse_button_diamond_layout_v2" "1" }"#),
            ("preferences_DS4abc.vdf", r#""ControllerPersonalization" { "rumble" "-1" "stick_left_deadzone" "-1" "stick_right_deadzone" "6553" "reverse_button_diamond_layout_v2" "-1" }"#),
        ]);
        let own = calibration(&steam.0, ACCOUNT, PAD);
        assert!((own.left_deadzone.unwrap() - 0.1).abs() < 0.001);
        assert_eq!((own.right_deadzone, own.rumble, own.nintendo_layout), (None, Some(false), Some(true)));
        let dualsense = calibration(&steam.0, ACCOUNT, DUALSENSE);
        assert!((dualsense.right_deadzone.unwrap() - 0.2).abs() < 0.001);
        assert_eq!((dualsense.left_deadzone, dualsense.rumble, dualsense.nintendo_layout), (None, None, None));
        assert_eq!(calibration(&steam.0, 7, PAD), SteamCalibration::default());
    }

    #[test]
    fn translates_steams_per_game_switch() {
        let steam = Steam::new("switch", &[]);
        steam.write(&format!("userdata/{ACCOUNT}/config/localconfig.vdf"), r#""UserLocalConfigStore" { "apps" {
            "10" { "UseSteamControllerConfig" "0" "SteamControllerRumble" "-1" }
            "20" { "UseSteamControllerConfig" "1" }
            "30" { "UseSteamControllerConfig" "2" "SteamControllerRumble" "0" }
            "3708373195" { "UseSteamControllerConfig" "2" } } }"#);
        let apps = read_apps(&steam.0, ACCOUNT);
        assert_eq!(apps[&10], AppControls { mode: 2, rumble: None });
        assert!(!apps.contains_key(&20));
        assert_eq!(apps[&30], AppControls { mode: 1, rumble: Some(false) });
        assert_eq!(apps[&3708373195].mode, 1);
    }

    #[test]
    fn a_layout_for_other_hardware_needs_to_be_the_players_choice() {
        let layout = |kind: &str, source: &str| ResolvedLayout::sample(
            &format!(r#""controller_mappings" {{ "controller_type" "controller_{kind}" "preset" {{ "id" "0" }} }}"#), source);
        assert!(compile(&layout("steamcontroller_gordon", "Official Workshop #1"), false).is_none());
        assert!(compile(&layout("xbox360", "Official Workshop #1"), false).is_some());
        assert!(compile(&layout("steamcontroller_gordon", "User Workshop #1"), false).is_some());
        assert!(compile(&layout("steamcontroller_gordon", "Workshop #1"), true).is_some());
    }
}
