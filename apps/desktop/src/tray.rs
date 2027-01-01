//! StatusNotifierItem tray integration and Wayland activation.
use crate::app::SteamApp;
use model::PersonaState;
use std::sync::mpsc;

#[derive(Debug, Clone, Copy)]
pub enum TrayCmd {
    Show,
    Page(&'static str),
    Friends,
    Status(PersonaState),
    Exit,
}

pub struct TrayEvent {
    pub command: TrayCmd,
    pub activation_token: Option<String>,
}

impl From<TrayCmd> for TrayEvent {
    fn from(command: TrayCmd) -> Self {
        Self { command, activation_token: None }
    }
}

pub struct Tray {
    linux: Option<crate::tray_linux::LinuxTray>,
    activator: Option<crate::wayland_activate::Activator>,
    wayland: bool,
    rx: mpsc::Receiver<TrayEvent>,
}

impl Tray {
    pub fn new(cc: &eframe::CreationContext) -> Self {
        let ctx = &cc.egui_ctx;
        let (tx, rx) = mpsc::channel();
        let (linux, activator, wayland) = {
            use raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
            let wayland = cc.display_handle().is_ok_and(|d| matches!(d.as_raw(), RawDisplayHandle::Wayland(_)));
            let activator = wayland.then(|| crate::wayland_activate::Activator::new(cc)).flatten();
            (crate::tray_linux::LinuxTray::spawn(tx, ctx.clone(), wayland), activator, wayland)
        };
        Self { linux, activator, wayland, rx }
    }

    /// A tray icon is showing, so the window can go to the tray.
    pub fn available(&self) -> bool {
        self.linux.as_ref().is_some_and(|l| l.available())
    }

    /// The main window is a Wayland window.
    pub fn wayland(&self) -> bool {
        self.wayland
    }

    pub fn update_window_icon(&mut self, frame: &eframe::Frame) {
        if let Some(activator) = &mut self.activator {
            activator.update_icon(frame);
        }
    }

    pub fn activate_window(&self, frame: &mut eframe::Frame, token: Option<String>) {
        if self.wayland && let Some(token) = token {
            if frame.is_window_attached() {
                if let Some(activator) = &self.activator {
                    activator.activate(frame, &token);
                }
            } else {
                frame.set_window_activation_token(token);
            }
        }
    }

    pub fn poll(&self) -> Vec<TrayEvent> {
        self.rx.try_iter().collect()
    }
}

pub fn show(app: &mut SteamApp) {
    let Some(tray) = &mut app.tray.linux else { return };
    let me = app.state.persona(app.state.steam_id);
    tray.set_info(crate::tray_linux::MenuInfo {
        signed_in: app.state.steam_id != 0,
        name: if app.state.persona_name.is_empty() { me.name.clone() } else { app.state.persona_name.clone() },
        state: me.state,
        online: app.state.online_friend_count(),
        download: app.state.downloads.values().find(|d| !matches!(d.phase, model::DownloadPhase::Done | model::DownloadPhase::Failed)).map(|d| {
            let pct = d.disk_done as f64 * 100.0 / d.disk_total.max(1) as f64;
            format!("{pct:.0}%")
        }),
        language: format!("{:?}", i18n::language()),
    });
}
