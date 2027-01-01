//! winit 0.30 ignores window icons on Wayland. Give the compositor the
//! pixels directly, including when a portable build has no desktop entry.

use crate::wayland_activate::State;
use std::io::Write;
use std::os::fd::AsFd;
use std::sync::{Arc, Weak};
use wayland_backend::client::ObjectId;
use wayland_client::globals::GlobalList;
use wayland_client::protocol::{
    wl_buffer::WlBuffer,
    wl_shm::{Format, WlShm},
    wl_shm_pool::WlShmPool,
};
use wayland_client::{Connection, Proxy, QueueHandle, delegate_noop};
use wayland_protocols::xdg::shell::client::xdg_toplevel::XdgToplevel;
use wayland_protocols::xdg::toplevel_icon::v1::client::{
    xdg_toplevel_icon_manager_v1::XdgToplevelIconManagerV1, xdg_toplevel_icon_v1::XdgToplevelIconV1,
};
use winit::platform::wayland::WindowExtWayland;
use winit::window::Window;

delegate_noop!(State: ignore WlShm);
delegate_noop!(State: ignore WlShmPool);
delegate_noop!(State: ignore WlBuffer);
delegate_noop!(State: ignore XdgToplevelIconManagerV1);
delegate_noop!(State: ignore XdgToplevelIconV1);

pub struct WindowIcon {
    manager: XdgToplevelIconManagerV1,
    icon: XdgToplevelIconV1,
    buffer: WlBuffer,
    applied: Weak<Window>,
}

/// wl_shm ARGB8888 is a native-endian word with premultiplied channels.
fn argb8888(rgba: &[u8]) -> Vec<u8> {
    rgba.chunks_exact(4)
        .flat_map(|p| {
            let a = u32::from(p[3]);
            let channel = |c: u8| (u32::from(c) * a + 127) / 255;
            (a << 24 | channel(p[0]) << 16 | channel(p[1]) << 8 | channel(p[2])).to_ne_bytes()
        })
        .collect()
}

impl WindowIcon {
    pub fn new(globals: &GlobalList, qh: &QueueHandle<State>) -> Option<Self> {
        let manager: XdgToplevelIconManagerV1 = globals.bind(qh, 1..=1, ()).ok()?;
        let shm: WlShm = globals.bind(qh, 1..=1, ()).ok()?;
        let image = crate::water_icon();
        let pixels = argb8888(&image.rgba);
        let file = tempfile::tempfile()
            .and_then(|mut file| {
                file.write_all(&pixels)?;
                Ok(file)
            })
            .map_err(|e| tracing::warn!("Cannot prepare Wayland taskbar icon: {e}"))
            .ok()?;
        let pool = shm.create_pool(file.as_fd(), pixels.len() as i32, qh, ());
        let side = image.width as i32;
        let buffer = pool.create_buffer(0, side, side, side * 4, Format::Argb8888, qh, ());
        pool.destroy();
        let icon = manager.create_icon(qh, ());
        icon.add_buffer(&buffer, 1);
        Some(Self {
            manager,
            icon,
            buffer,
            applied: Weak::new(),
        })
    }

    pub fn apply(&mut self, conn: &Connection, window: &Arc<Window>) {
        // Tray restore creates a new window. A weak reference tracks that
        // change without keeping the old surface alive or relying on reused IDs.
        if self.applied.as_ptr() == Arc::as_ptr(window) {
            return;
        }
        let Some(ptr) = window.xdg_toplevel() else { return };
        // SAFETY: the live winit window owns this xdg_toplevel on the same
        // display as the activation connection. We only borrow the proxy.
        let Ok(id) = (unsafe { ObjectId::from_ptr(XdgToplevel::interface(), ptr.as_ptr().cast()) }) else {
            return;
        };
        let Ok(toplevel) = XdgToplevel::from_id(conn, id) else { return };
        self.manager.set_icon(&toplevel, Some(&self.icon));
        // The next frame commits the surface and its icon together.
        self.applied = Arc::downgrade(window);
    }
}

impl Drop for WindowIcon {
    fn drop(&mut self) {
        // The buffer must outlive the icon, even after set_icon.
        self.icon.destroy();
        self.buffer.destroy();
        self.manager.destroy();
    }
}

#[test]
fn wayland_icon_uses_premultiplied_native_argb() {
    let pixels = argb8888(&[255, 128, 64, 128, 12, 34, 56, 0, 1, 2, 3, 255]);
    assert_eq!(pixels, [0x80804020_u32, 0, 0xff010203].map(u32::to_ne_bytes).concat());
}
