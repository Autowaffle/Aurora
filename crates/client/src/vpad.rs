//! A host-side virtual Xbox 360 pad. Both sticks use the XInput convention (+Y up).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct VirtualPadState {
    pub buttons: u16,
    pub lx: i16,
    pub ly: i16,
    pub rx: i16,
    pub ry: i16,
    pub lt: u8,
    pub rt: u8,
}

pub const XBOX_360: (u16, u16) = (0x045e, 0x028e);
/// Steam's own virtual pad, which games and SDL know as an Xbox 360 pad too.
/// For when the real one is an Xbox 360 pad and has to be hidden by its id.
pub const STEAM_VIRTUAL: (u16, u16) = (0x28de, 0x11ff);

#[cfg(target_os = "linux")]
#[path = "vpad_linux.rs"]
pub(crate) mod linux;

#[cfg(target_os = "linux")]
pub use linux::{VirtualXboxPad, is_available};

pub fn backend_name() -> &'static str {
    "uinput"
}

pub fn unavailable_hint() -> &'static str {
    "Load the uinput module and grant your user read/write access to /dev/uinput."
}
