//! Keyboard and mouse for games on native Wayland.
//!
//! The game's own connection to the compositor is used, with a second event
//! queue on it, so only what the compositor sends to this game's windows is
//! ever seen (MangoHud reads its hotkeys the same way). The game's threads
//! read the socket; this only handles what lands in its own queue.
//!
//! While the overlay is open a see-through surface lies over the game and
//! takes the mouse. Wayland has no way to take the keyboard from a game's own
//! window, so the game hears keys too.
//!
//! A game can lock the pointer where it is, and only the game can let go of
//! it. The compositor still says how the mouse moves, so the overlay's pointer
//! is moved by that. The game hears the mouse too for as long as it holds it.
//!
//! The game's connection is shared with code that doesn't know about this
//! layer. Compositors name a client's outputs in events on its surfaces
//! (`wl_surface.enter`), so an output bound here would reach the game's own
//! handlers, and one that takes it for its own writes into our memory and
//! crashes the game later. Outputs are only ever bound on a connection of the
//! layer's own.

use crate::input::{HeldInputs, keysym_to_vk, push_event};
use crate::net::shared;
use crate::wire::{Input, MOD_ALT, MOD_CTRL, MOD_SHIFT};
use std::ffi::{CStr, c_char, c_int, c_void};
use std::ptr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

type Proxy = *mut c_void;

unsafe extern "C" {
    fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    fn mmap(addr: *mut c_void, len: usize, prot: c_int, flags: c_int, fd: c_int, offset: i64) -> *mut c_void;
    fn munmap(addr: *mut c_void, len: usize) -> c_int;
    fn close(fd: c_int) -> c_int;
    fn memfd_create(name: *const c_char, flags: u32) -> c_int;
    fn ftruncate(fd: c_int, len: i64) -> c_int;
}

/// `struct wl_interface` and `struct wl_message`, for the one extension that
/// libwayland doesn't describe itself.
#[repr(C)]
struct Interface {
    name: *const c_char,
    version: c_int,
    request_count: c_int,
    requests: *const Message,
    event_count: c_int,
    events: *const Message,
}

#[repr(C)]
struct Message {
    name: *const c_char,
    signature: *const c_char,
    types: *const *const Interface,
}

struct Types<const N: usize>([*const Interface; N]);
unsafe impl<const N: usize> Sync for Types<N> {}
unsafe impl Sync for Interface {}
unsafe impl Sync for Message {}

static NO_TYPES: Types<2> = Types([ptr::null(); 2]);

const fn message(name: &'static CStr, signature: &'static CStr, types: *const *const Interface) -> Message {
    Message { name: name.as_ptr(), signature: signature.as_ptr(), types }
}

/// `xdg-output-unstable-v1`: the size of an output as surfaces measure it,
/// which with its size in pixels gives the desktop's scale.
static XDG_OUTPUT_REQUESTS: [Message; 1] = [message(c"destroy", c"", NO_TYPES.0.as_ptr())];
static XDG_OUTPUT_EVENTS: [Message; 5] = [
    message(c"logical_position", c"ii", NO_TYPES.0.as_ptr()),
    message(c"logical_size", c"ii", NO_TYPES.0.as_ptr()),
    message(c"done", c"", NO_TYPES.0.as_ptr()),
    message(c"name", c"2s", NO_TYPES.0.as_ptr()),
    message(c"description", c"2s", NO_TYPES.0.as_ptr()),
];
static XDG_OUTPUT: Interface = Interface {
    name: c"zxdg_output_v1".as_ptr(),
    version: 3,
    request_count: 1,
    requests: XDG_OUTPUT_REQUESTS.as_ptr(),
    event_count: 5,
    events: XDG_OUTPUT_EVENTS.as_ptr(),
};
// The new object's interface; the output is checked by the compositor.
static GET_XDG_OUTPUT_TYPES: Types<2> = Types([&XDG_OUTPUT, ptr::null()]);
static XDG_MANAGER_REQUESTS: [Message; 2] = [
    message(c"destroy", c"", NO_TYPES.0.as_ptr()),
    message(c"get_xdg_output", c"no", GET_XDG_OUTPUT_TYPES.0.as_ptr()),
];
static XDG_MANAGER: Interface = Interface {
    name: c"zxdg_output_manager_v1".as_ptr(),
    version: 3,
    request_count: 2,
    requests: XDG_MANAGER_REQUESTS.as_ptr(),
    event_count: 0,
    events: ptr::null(),
};

/// `relative-pointer-unstable-v1`: how the mouse moves, also while the pointer
/// itself is held in place.
static RELATIVE_POINTER_REQUESTS: [Message; 1] = [message(c"destroy", c"", NO_TYPES.0.as_ptr())];
static RELATIVE_POINTER_EVENTS: [Message; 1] = [message(c"relative_motion", c"uuffff", NO_MORE_TYPES.0.as_ptr())];
static NO_MORE_TYPES: Types<6> = Types([ptr::null(); 6]);
static RELATIVE_POINTER: Interface = Interface {
    name: c"zwp_relative_pointer_v1".as_ptr(),
    version: 1,
    request_count: 1,
    requests: RELATIVE_POINTER_REQUESTS.as_ptr(),
    event_count: 1,
    events: RELATIVE_POINTER_EVENTS.as_ptr(),
};
// The new object's interface; the pointer is checked by the compositor.
static GET_RELATIVE_POINTER_TYPES: Types<2> = Types([&RELATIVE_POINTER, ptr::null()]);
static RELATIVE_MANAGER_REQUESTS: [Message; 2] = [
    message(c"destroy", c"", NO_TYPES.0.as_ptr()),
    message(c"get_relative_pointer", c"no", GET_RELATIVE_POINTER_TYPES.0.as_ptr()),
];
static RELATIVE_MANAGER: Interface = Interface {
    name: c"zwp_relative_pointer_manager_v1".as_ptr(),
    version: 1,
    request_count: 2,
    requests: RELATIVE_MANAGER_REQUESTS.as_ptr(),
    event_count: 0,
    events: ptr::null(),
};

/// What's used of libwayland-client and libxkbcommon.
struct Lib {
    connect: unsafe extern "C" fn(*const c_char) -> Proxy,
    disconnect: unsafe extern "C" fn(Proxy),
    create_queue: unsafe extern "C" fn(Proxy) -> *mut c_void,
    destroy_queue: unsafe extern "C" fn(*mut c_void),
    create_wrapper: unsafe extern "C" fn(Proxy) -> Proxy,
    destroy_wrapper: unsafe extern "C" fn(Proxy),
    set_queue: unsafe extern "C" fn(Proxy, *mut c_void),
    marshal: unsafe extern "C" fn(Proxy, u32, *const c_void, u32, u32, ...) -> Proxy,
    add_listener: unsafe extern "C" fn(Proxy, *const c_void, *mut c_void) -> c_int,
    destroy: unsafe extern "C" fn(Proxy),
    version: unsafe extern "C" fn(Proxy) -> u32,
    roundtrip: unsafe extern "C" fn(Proxy, *mut c_void) -> c_int,
    roundtrip_default: unsafe extern "C" fn(Proxy) -> c_int,
    dispatch_pending: unsafe extern "C" fn(Proxy, *mut c_void) -> c_int,
    flush: unsafe extern "C" fn(Proxy) -> c_int,
    registry: *const c_void,
    seat: *const c_void,
    keyboard: *const c_void,
    pointer: *const c_void,
    compositor: *const c_void,
    subcompositor: *const c_void,
    subsurface: *const c_void,
    surface: *const c_void,
    region: *const c_void,
    shm: *const c_void,
    shm_pool: *const c_void,
    buffer: *const c_void,
    output: *const c_void,
    xkb_context_new: unsafe extern "C" fn(c_int) -> *mut c_void,
    xkb_context_unref: unsafe extern "C" fn(*mut c_void),
    xkb_keymap_new_from_string: unsafe extern "C" fn(*mut c_void, *const c_char, c_int, c_int) -> *mut c_void,
    xkb_keymap_unref: unsafe extern "C" fn(*mut c_void),
    xkb_keymap_key_get_syms_by_level: unsafe extern "C" fn(*mut c_void, u32, u32, u32, *mut *const u32) -> c_int,
    xkb_keymap_key_repeats: unsafe extern "C" fn(*mut c_void, u32) -> c_int,
    xkb_state_new: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
    xkb_state_unref: unsafe extern "C" fn(*mut c_void),
    xkb_state_update_mask: unsafe extern "C" fn(*mut c_void, u32, u32, u32, u32, u32, u32) -> c_int,
    xkb_state_key_get_layout: unsafe extern "C" fn(*mut c_void, u32) -> u32,
    xkb_state_key_get_one_sym: unsafe extern "C" fn(*mut c_void, u32) -> u32,
    xkb_state_key_get_utf8: unsafe extern "C" fn(*mut c_void, u32, *mut c_char, usize) -> c_int,
    xkb_state_mod_name_is_active: unsafe extern "C" fn(*mut c_void, *const c_char, c_int) -> c_int,
}

unsafe impl Send for Lib {}
unsafe impl Sync for Lib {}

unsafe fn symbol<T>(lib: *mut c_void, name: &CStr) -> Option<T> {
    let p = unsafe { dlsym(lib, name.as_ptr()) };
    (!p.is_null()).then(|| unsafe { std::mem::transmute_copy(&p) })
}

impl Lib {
    unsafe fn load() -> Option<Lib> {
        const NOW: c_int = 2;
        let wl = unsafe { dlopen(c"libwayland-client.so.0".as_ptr(), NOW) };
        let xkb = unsafe { dlopen(c"libxkbcommon.so.0".as_ptr(), NOW) };
        if wl.is_null() || xkb.is_null() {
            return None;
        }
        unsafe {
            Some(Lib {
                connect: symbol(wl, c"wl_display_connect")?,
                disconnect: symbol(wl, c"wl_display_disconnect")?,
                create_queue: symbol(wl, c"wl_display_create_queue")?,
                destroy_queue: symbol(wl, c"wl_event_queue_destroy")?,
                create_wrapper: symbol(wl, c"wl_proxy_create_wrapper")?,
                destroy_wrapper: symbol(wl, c"wl_proxy_wrapper_destroy")?,
                set_queue: symbol(wl, c"wl_proxy_set_queue")?,
                marshal: symbol(wl, c"wl_proxy_marshal_flags")?,
                add_listener: symbol(wl, c"wl_proxy_add_listener")?,
                destroy: symbol(wl, c"wl_proxy_destroy")?,
                version: symbol(wl, c"wl_proxy_get_version")?,
                roundtrip: symbol(wl, c"wl_display_roundtrip_queue")?,
                roundtrip_default: symbol(wl, c"wl_display_roundtrip")?,
                dispatch_pending: symbol(wl, c"wl_display_dispatch_queue_pending")?,
                flush: symbol(wl, c"wl_display_flush")?,
                registry: symbol(wl, c"wl_registry_interface")?,
                seat: symbol(wl, c"wl_seat_interface")?,
                keyboard: symbol(wl, c"wl_keyboard_interface")?,
                pointer: symbol(wl, c"wl_pointer_interface")?,
                compositor: symbol(wl, c"wl_compositor_interface")?,
                subcompositor: symbol(wl, c"wl_subcompositor_interface")?,
                subsurface: symbol(wl, c"wl_subsurface_interface")?,
                surface: symbol(wl, c"wl_surface_interface")?,
                region: symbol(wl, c"wl_region_interface")?,
                shm: symbol(wl, c"wl_shm_interface")?,
                shm_pool: symbol(wl, c"wl_shm_pool_interface")?,
                buffer: symbol(wl, c"wl_buffer_interface")?,
                output: symbol(wl, c"wl_output_interface")?,
                xkb_context_new: symbol(xkb, c"xkb_context_new")?,
                xkb_context_unref: symbol(xkb, c"xkb_context_unref")?,
                xkb_keymap_new_from_string: symbol(xkb, c"xkb_keymap_new_from_string")?,
                xkb_keymap_unref: symbol(xkb, c"xkb_keymap_unref")?,
                xkb_keymap_key_get_syms_by_level: symbol(xkb, c"xkb_keymap_key_get_syms_by_level")?,
                xkb_keymap_key_repeats: symbol(xkb, c"xkb_keymap_key_repeats")?,
                xkb_state_new: symbol(xkb, c"xkb_state_new")?,
                xkb_state_unref: symbol(xkb, c"xkb_state_unref")?,
                xkb_state_update_mask: symbol(xkb, c"xkb_state_update_mask")?,
                xkb_state_key_get_layout: symbol(xkb, c"xkb_state_key_get_layout")?,
                xkb_state_key_get_one_sym: symbol(xkb, c"xkb_state_key_get_one_sym")?,
                xkb_state_key_get_utf8: symbol(xkb, c"xkb_state_key_get_utf8")?,
                xkb_state_mod_name_is_active: symbol(xkb, c"xkb_state_mod_name_is_active")?,
            })
        }
    }

    /// A request that makes a new object.
    unsafe fn make(&self, on: Proxy, opcode: u32, interface: *const c_void) -> Proxy {
        unsafe { (self.marshal)(on, opcode, interface, (self.version)(on), 0, ptr::null_mut::<c_void>()) }
    }

    /// A request that ends an object.
    unsafe fn end(&self, on: Proxy, opcode: u32) {
        if !on.is_null() {
            unsafe { (self.marshal)(on, opcode, ptr::null(), (self.version)(on), 1) };
        }
    }
}

#[derive(Default)]
struct Output {
    proxy: usize,
    xdg: usize,
    pixels: (i32, i32),
    logical: (i32, i32),
}

/// Outputs can be rotated, so the long sides are compared.
fn scale_of(pixels: (i32, i32), logical: (i32, i32)) -> f32 {
    let (pixels, logical) = (pixels.0.max(pixels.1), logical.0.max(logical.1));
    if pixels > 0 && logical > 0 { pixels as f32 / logical as f32 } else { 1.0 }
}

/// What a connection of the layer's own is told about the outputs.
struct Outputs {
    lib: &'static Lib,
    manager: Proxy,
    /// Boxed: the listeners hold a pointer to each one.
    #[allow(clippy::vec_box)]
    list: Vec<Box<Output>>,
}

/// Buffer pixels per surface unit on the desktop, or 1 if it can't be told.
unsafe fn desktop_scale(lib: &'static Lib) -> f32 {
    unsafe {
        let display = (lib.connect)(ptr::null());
        if display.is_null() {
            return 1.0;
        }
        let mut outputs = Outputs { lib, manager: ptr::null_mut(), list: Vec::new() };
        let registry = lib.make(display, 1, lib.registry);
        (lib.add_listener)(registry, (&raw const OUTPUTS).cast(), (&raw mut outputs).cast());
        // The outputs, then their sizes in pixels and as surfaces measure them.
        if (lib.roundtrip_default)(display) >= 0 {
            for output in &mut outputs.list {
                if outputs.manager.is_null() {
                    break;
                }
                let xdg = (lib.marshal)(outputs.manager, 1, (&raw const XDG_OUTPUT).cast(), (lib.version)(outputs.manager), 0, ptr::null_mut::<c_void>(), output.proxy as Proxy);
                output.xdg = xdg as usize;
                (lib.add_listener)(xdg, (&raw const XDG).cast(), (&mut **output as *mut Output).cast());
            }
            (lib.roundtrip_default)(display);
        }
        let scale = outputs.list.first().map_or(1.0, |o| scale_of(o.pixels, o.logical));
        for output in &outputs.list {
            if output.xdg != 0 {
                (lib.destroy)(output.xdg as Proxy);
            }
            (lib.destroy)(output.proxy as Proxy);
        }
        if !outputs.manager.is_null() {
            (lib.destroy)(outputs.manager);
        }
        (lib.destroy)(registry);
        (lib.disconnect)(display);
        scale
    }
}

/// The surface over the game while the overlay is open.
struct Shield {
    surface: Proxy,
    subsurface: Proxy,
    buffer: Proxy,
    size: (u32, u32),
}

struct Held {
    key: u32,
    next: Instant,
}

/// Everything made on one game window's connection.
struct Window {
    lib: &'static Lib,
    display: Proxy,
    /// The surface the game draws to.
    game: Proxy,
    queue: *mut c_void,
    registry: Proxy,
    seat: Proxy,
    keyboard: Proxy,
    pointer: Proxy,
    compositor: Proxy,
    subcompositor: Proxy,
    shm: Proxy,
    relative_manager: Proxy,
    relative: Proxy,
    /// Buffer pixels per surface unit, as of when the overlay last opened.
    scale: f32,
    xkb: *mut c_void,
    keymap: *mut c_void,
    state: *mut c_void,
    repeat_delay: Duration,
    repeat_every: Option<Duration>,
    repeating: Option<Held>,
    shield: Option<Shield>,
    /// Where the overlay's pointer is, in surface units.
    at: Option<(f32, f32)>,
    /// How far the mouse has moved without the pointer saying where it is.
    moved_by: (f32, f32),
    /// The pointer said where it is, so `moved_by` is already counted.
    placed: bool,
    events: Vec<Input>,
    held: HeldInputs,
    was_open: bool,
}

unsafe impl Send for Window {}

/// The one window being listened to. Held while anything touches Wayland, so
/// the game can't destroy its window in the middle.
static WINDOW: Mutex<Option<Box<Window>>> = Mutex::new(None);

fn window() -> std::sync::MutexGuard<'static, Option<Box<Window>>> {
    WINDOW.lock().unwrap_or_else(|e| e.into_inner())
}

/// Listen to the game's window until `current` says it's no longer the one.
pub fn run(current: impl Fn() -> Option<(usize, usize)>) {
    static LIB: std::sync::OnceLock<Option<Lib>> = std::sync::OnceLock::new();
    let Some(lib) = LIB.get_or_init(|| unsafe { Lib::load() }) else {
        eprintln!("[water-vk-overlay] surface=wayland: no libwayland-client or libxkbcommon, so no keyboard or mouse");
        while !shared().is_shutdown() && current().is_some() {
            std::thread::sleep(Duration::from_millis(200));
        }
        return;
    };
    while !shared().is_shutdown() {
        let Some((display, surface)) = current() else { break };
        let open = {
            let mut slot = window();
            if slot.as_ref().is_none_or(|w| (w.display as usize, w.game as usize) != (display, surface)) {
                *slot = None;
                // Checked again under the lock: it may have just been destroyed.
                if current() == Some((display, surface)) {
                    *slot = unsafe { Window::listen(lib, display as Proxy, surface as Proxy) };
                    eprintln!("[water-vk-overlay] surface=wayland: listening={}", slot.is_some());
                }
            }
            if let Some(w) = slot.as_mut() {
                unsafe { w.pump() };
            }
            shared().is_open()
        };
        std::thread::sleep(Duration::from_millis(if open { 8 } else { 16 }));
    }
    *window() = None;
}

/// The game is about to destroy `surface` (or everything, for 0).
pub fn surface_destroyed(surface: usize) {
    let mut slot = window();
    if slot.as_ref().is_some_and(|w| surface == 0 || w.game as usize == surface) {
        *slot = None;
    }
}

impl Window {
    unsafe fn listen(lib: &'static Lib, display: Proxy, game: Proxy) -> Option<Box<Window>> {
        let queue = unsafe { (lib.create_queue)(display) };
        if queue.is_null() {
            return None;
        }
        let mut w = Box::new(Window {
            lib,
            display,
            game,
            queue,
            registry: ptr::null_mut(),
            seat: ptr::null_mut(),
            keyboard: ptr::null_mut(),
            pointer: ptr::null_mut(),
            compositor: ptr::null_mut(),
            subcompositor: ptr::null_mut(),
            shm: ptr::null_mut(),
            relative_manager: ptr::null_mut(),
            relative: ptr::null_mut(),
            scale: 1.0,
            xkb: unsafe { (lib.xkb_context_new)(0) },
            keymap: ptr::null_mut(),
            state: ptr::null_mut(),
            repeat_delay: Duration::from_millis(600),
            repeat_every: Some(Duration::from_millis(40)),
            repeating: None,
            shield: None,
            at: None,
            moved_by: (0.0, 0.0),
            placed: false,
            events: Vec::new(),
            held: HeldInputs::default(),
            was_open: false,
        });
        unsafe {
            // A wrapper, so the registry and all that comes from it use our queue.
            let wrapper = (lib.create_wrapper)(display);
            if wrapper.is_null() {
                return None;
            }
            (lib.set_queue)(wrapper, queue);
            w.registry = lib.make(wrapper, 1, lib.registry);
            (lib.destroy_wrapper)(wrapper);
            if w.registry.is_null() {
                return None;
            }
            let data: *mut Window = &mut *w;
            (lib.add_listener)(w.registry, (&raw const REGISTRY).cast(), data.cast());
            // Globals, then the seat's devices, then their details.
            for _ in 0..3 {
                if (lib.roundtrip)(display, queue) < 0 {
                    return None;
                }
            }
        }
        Some(w)
    }

    unsafe fn drop_keyboard(&mut self) {
        let keyboard = std::mem::replace(&mut self.keyboard, ptr::null_mut());
        if !keyboard.is_null() {
            unsafe {
                if (self.lib.version)(keyboard) >= 3 { self.lib.end(keyboard, 0) } else { (self.lib.destroy)(keyboard) }
            }
        }
    }

    unsafe fn drop_pointer(&mut self) {
        let relative = std::mem::replace(&mut self.relative, ptr::null_mut());
        unsafe { self.lib.end(relative, 0) };
        let pointer = std::mem::replace(&mut self.pointer, ptr::null_mut());
        if !pointer.is_null() {
            unsafe {
                if (self.lib.version)(pointer) >= 3 { self.lib.end(pointer, 1) } else { (self.lib.destroy)(pointer) }
            }
        }
    }

    unsafe fn pump(&mut self) {
        unsafe {
            self.watch_movement();
            (self.lib.dispatch_pending)(self.display, self.queue);
        }
        self.settle();
        self.placed = false;
        let open = shared().is_open();
        if open {
            unsafe { self.raise_shield() };
        } else if self.shield.is_some() || self.was_open {
            unsafe { self.lower_shield() };
            // Let the overlay forget anything still held.
            let (x, y) = self.position(self.place());
            self.events.extend(self.held.release_all(x, y));
            self.repeating = None;
        }
        self.was_open = open;
        if open
            && let Some(held) = &mut self.repeating
            && Instant::now() >= held.next
            && let Some(every) = self.repeat_every
        {
            held.next = Instant::now() + every;
            let key = held.key;
            unsafe { self.type_key(key, true, true) };
        }
        unsafe {
            self.send();
            (self.lib.flush)(self.display);
        }
    }

    unsafe fn send(&mut self) {
        if !self.events.is_empty() {
            let mods = unsafe { self.mods() };
            shared().send_input(mods, std::mem::take(&mut self.events));
        }
    }

    /// Ask how the mouse moves, once there is a mouse.
    unsafe fn watch_movement(&mut self) {
        if !self.relative.is_null() || self.pointer.is_null() || self.relative_manager.is_null() {
            return;
        }
        let (lib, manager) = (self.lib, self.relative_manager);
        unsafe {
            self.relative =
                (lib.marshal)(manager, 1, (&raw const RELATIVE_POINTER).cast(), (lib.version)(manager), 0, ptr::null_mut::<c_void>(), self.pointer);
            (lib.add_listener)(self.relative, (&raw const RELATIVE).cast(), (self as *mut Window).cast());
        }
    }

    /// The overlay's pointer, in the middle until the mouse has been seen.
    fn place(&self) -> (f32, f32) {
        self.at.unwrap_or_else(|| {
            let (w, h) = self.extent();
            (w / 2.0, h / 2.0)
        })
    }

    /// The game's window in surface units.
    fn extent(&self) -> (f32, f32) {
        let (w, h) = *shared().size.lock().unwrap_or_else(|e| e.into_inner());
        (w as f32 / self.scale, h as f32 / self.scale)
    }

    /// Move the overlay's pointer by what the mouse did, if the real one
    /// didn't move with it: a game is holding it.
    fn settle(&mut self) {
        let (dx, dy) = std::mem::take(&mut self.moved_by);
        if self.placed || (dx, dy) == (0.0, 0.0) || !shared().is_open() {
            return;
        }
        let (at, extent) = (self.place(), self.extent());
        let at = moved(at, (dx, dy), extent);
        self.at = Some(at);
        let (x, y) = self.position(at);
        push_event(&mut self.events, &mut self.held, Input::Move { x, y });
    }

    /// Surface units to the game's buffer pixels.
    fn position(&self, at: (f32, f32)) -> (f32, f32) {
        (at.0 * self.scale, at.1 * self.scale)
    }

    unsafe fn raise_shield(&mut self) {
        let size = *shared().size.lock().unwrap_or_else(|e| e.into_inner());
        if self.shield.as_ref().is_some_and(|s| s.size == size) || size.0 == 0 || size.1 == 0 {
            return;
        }
        unsafe { self.lower_shield() };
        if self.compositor.is_null() || self.subcompositor.is_null() || self.shm.is_null() {
            return;
        }
        let lib = self.lib;
        let (w, h) = (size.0.min(16384) as i32, size.1.min(16384) as i32);
        unsafe {
            self.scale = desktop_scale(lib);
            // All zeroes: fully transparent.
            let fd = memfd_create(c"water-overlay".as_ptr(), 1);
            if fd < 0 {
                return;
            }
            let bytes = i64::from(w) * 4 * i64::from(h);
            if bytes > i64::from(i32::MAX) || ftruncate(fd, bytes) != 0 {
                close(fd);
                return;
            }
            let pool = (lib.marshal)(self.shm, 0, lib.shm_pool, 1, 0, ptr::null_mut::<c_void>(), fd, bytes as i32);
            let buffer = (lib.marshal)(pool, 0, lib.buffer, 1, 0, ptr::null_mut::<c_void>(), 0i32, w, h, w * 4, 0u32);
            lib.end(pool, 1);
            close(fd);
            let surface = lib.make(self.compositor, 0, lib.surface);
            let subsurface = (lib.marshal)(self.subcompositor, 1, lib.subsurface, 1, 0, ptr::null_mut::<c_void>(), surface, self.game);
            // Its own commits apply without waiting for the game's.
            (lib.marshal)(subsurface, 5, ptr::null(), 1, 0);
            // Only the game's part of the screen takes the mouse.
            let region = lib.make(self.compositor, 1, lib.region);
            let scale = self.scale;
            (lib.marshal)(region, 1, ptr::null(), 1, 0, 0i32, 0i32, (w as f32 / scale) as i32, (h as f32 / scale) as i32);
            let version = (lib.version)(surface);
            (lib.marshal)(surface, 5, ptr::null(), version, 0, region);
            lib.end(region, 0);
            (lib.marshal)(surface, 1, ptr::null(), version, 0, buffer, 0i32, 0i32);
            (lib.marshal)(surface, 2, ptr::null(), version, 0, 0i32, 0i32, i32::MAX, i32::MAX);
            (lib.marshal)(surface, 6, ptr::null(), version, 0);
            self.shield = Some(Shield { surface, subsurface, buffer, size });
        }
    }

    unsafe fn lower_shield(&mut self) {
        if let Some(shield) = self.shield.take() {
            unsafe {
                self.lib.end(shield.subsurface, 0);
                self.lib.end(shield.surface, 0);
                self.lib.end(shield.buffer, 0);
            }
        }
    }

    unsafe fn mods(&self) -> u8 {
        if self.state.is_null() {
            return 0;
        }
        const EFFECTIVE: c_int = 1 << 3;
        let active = |name: &CStr| unsafe { (self.lib.xkb_state_mod_name_is_active)(self.state, name.as_ptr(), EFFECTIVE) } > 0;
        (if active(c"Shift") { MOD_SHIFT } else { 0 }) | (if active(c"Control") { MOD_CTRL } else { 0 }) | (if active(c"Mod1") { MOD_ALT } else { 0 })
    }

    /// The key's Windows code, without what Shift and the like do to it.
    unsafe fn vk(&self, code: u32) -> Option<u32> {
        unsafe {
            let layout = (self.lib.xkb_state_key_get_layout)(self.state, code);
            let mut syms = ptr::null();
            let n = (self.lib.xkb_keymap_key_get_syms_by_level)(self.keymap, code, layout, 0, &mut syms);
            let base = (n > 0 && !syms.is_null()).then(|| *syms);
            base.and_then(|s| keysym_to_vk(s.into())).or_else(|| keysym_to_vk((self.lib.xkb_state_key_get_one_sym)(self.state, code).into()))
        }
    }

    unsafe fn type_key(&mut self, code: u32, down: bool, repeat: bool) {
        let mods = unsafe { self.mods() };
        if let Some(vk) = unsafe { self.vk(code) } {
            push_event(&mut self.events, &mut self.held, Input::Key { vk, down, repeat });
        }
        if down && mods & (MOD_CTRL | MOD_ALT) == 0 {
            let mut buf = [0u8; 32];
            unsafe { (self.lib.xkb_state_key_get_utf8)(self.state, code, buf.as_mut_ptr().cast(), buf.len()) };
            let text = CStr::from_bytes_until_nul(&buf).ok().and_then(|s| s.to_str().ok()).unwrap_or_default();
            let text: String = text.chars().filter(|c| !c.is_control()).collect();
            if !text.is_empty() {
                push_event(&mut self.events, &mut self.held, Input::Text(text));
            }
        }
    }

    unsafe fn key(&mut self, code: u32, down: bool) {
        if self.state.is_null() || self.keymap.is_null() {
            return;
        }
        if !down {
            if self.repeating.as_ref().is_some_and(|h| h.key == code) {
                self.repeating = None;
            }
            if shared().is_open() {
                unsafe { self.type_key(code, false, false) };
            }
            return;
        }
        let (mods, vk) = unsafe { (self.mods(), self.vk(code)) };
        let pressed = |(wanted, key): (u8, u32)| vk == Some(key) && mods == wanted;
        if pressed(shared().screenshot_hotkey()) {
            shared().request_screenshot();
            return;
        }
        let toggle = pressed(shared().overlay_hotkey());
        if shared().is_open() {
            // Esc or the overlay's own keys close it.
            if toggle || vk == Some(0x1B) {
                shared().notify_opened(false);
                return;
            }
            unsafe { self.type_key(code, true, false) };
            if unsafe { (self.lib.xkb_keymap_key_repeats)(self.keymap, code) } != 0 {
                self.repeating = Some(Held { key: code, next: Instant::now() + self.repeat_delay });
            }
        } else if toggle {
            shared().notify_opened(true);
        }
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        let lib = self.lib;
        unsafe {
            self.lower_shield();
            self.drop_keyboard();
            self.drop_pointer();
            if !self.seat.is_null() {
                if (lib.version)(self.seat) >= 5 { lib.end(self.seat, 3) } else { (lib.destroy)(self.seat) }
            }
            if !self.relative_manager.is_null() {
                lib.end(self.relative_manager, 0);
            }
            if !self.subcompositor.is_null() {
                lib.end(self.subcompositor, 0);
            }
            for proxy in [self.shm, self.compositor, self.registry] {
                if !proxy.is_null() {
                    (lib.destroy)(proxy);
                }
            }
            (lib.flush)(self.display);
            (lib.destroy_queue)(self.queue);
            if !self.state.is_null() {
                (lib.xkb_state_unref)(self.state);
            }
            if !self.keymap.is_null() {
                (lib.xkb_keymap_unref)(self.keymap);
            }
            if !self.xkb.is_null() {
                (lib.xkb_context_unref)(self.xkb);
            }
        }
    }
}

// ---- Listeners ------------------------------------------------------------
// Each gets the `Window` as its data, and runs inside `dispatch_pending` or
// `roundtrip`, with the lock held.

unsafe fn me<'a>(data: *mut c_void) -> &'a mut Window {
    unsafe { &mut *data.cast::<Window>() }
}

fn fixed(v: i32) -> f32 {
    v as f32 / 256.0
}

#[repr(C)]
struct RegistryListener {
    global: unsafe extern "C" fn(*mut c_void, Proxy, u32, *const c_char, u32),
    global_remove: unsafe extern "C" fn(*mut c_void, Proxy, u32),
}

static REGISTRY: RegistryListener = RegistryListener { global, global_remove };

unsafe extern "C" fn global(data: *mut c_void, registry: Proxy, name: u32, interface: *const c_char, version: u32) {
    let w = unsafe { me(data) };
    let lib = w.lib;
    let interface_name = unsafe { CStr::from_ptr(interface) };
    let bind = |kind: *const c_void, version: u32| unsafe {
        (lib.marshal)(registry, 0, kind, version, 0, name, interface, version, ptr::null_mut::<c_void>())
    };
    match interface_name.to_bytes() {
        b"wl_seat" if w.seat.is_null() => {
            w.seat = bind(lib.seat, version.min(5));
            unsafe { (lib.add_listener)(w.seat, (&raw const SEAT).cast(), data) };
        }
        b"wl_compositor" => w.compositor = bind(lib.compositor, version.min(4)),
        b"wl_subcompositor" => w.subcompositor = bind(lib.subcompositor, 1),
        b"wl_shm" => w.shm = bind(lib.shm, 1),
        b"zwp_relative_pointer_manager_v1" => w.relative_manager = bind((&raw const RELATIVE_MANAGER).cast(), 1),
        _ => {}
    }
}

unsafe extern "C" fn global_remove(_: *mut c_void, _: Proxy, _: u32) {}

static OUTPUTS: RegistryListener = RegistryListener { global: output_global, global_remove };

/// The registry of the layer's own connection: outputs only.
unsafe extern "C" fn output_global(data: *mut c_void, registry: Proxy, name: u32, interface: *const c_char, version: u32) {
    let outputs = unsafe { &mut *data.cast::<Outputs>() };
    let lib = outputs.lib;
    let bind = |kind: *const c_void, version: u32| unsafe {
        (lib.marshal)(registry, 0, kind, version, 0, name, interface, version, ptr::null_mut::<c_void>())
    };
    match unsafe { CStr::from_ptr(interface) }.to_bytes() {
        b"wl_output" => {
            let proxy = bind(lib.output, version.min(2));
            let mut output = Box::new(Output { proxy: proxy as usize, ..Output::default() });
            unsafe { (lib.add_listener)(proxy, (&raw const OUTPUT).cast(), (&mut *output as *mut Output).cast()) };
            outputs.list.push(output);
        }
        b"zxdg_output_manager_v1" => outputs.manager = bind((&raw const XDG_MANAGER).cast(), version.min(3)),
        _ => {}
    }
}

#[repr(C)]
struct OutputListener {
    geometry: unsafe extern "C" fn(*mut c_void, Proxy, i32, i32, i32, i32, i32, *const c_char, *const c_char, i32),
    mode: unsafe extern "C" fn(*mut c_void, Proxy, u32, i32, i32, i32),
    done: unsafe extern "C" fn(*mut c_void, Proxy),
    scale: unsafe extern "C" fn(*mut c_void, Proxy, i32),
}

static OUTPUT: OutputListener = OutputListener { geometry: output_geometry, mode: output_mode, done: ignore, scale: output_scale };

unsafe extern "C" fn output_geometry(_: *mut c_void, _: Proxy, _: i32, _: i32, _: i32, _: i32, _: i32, _: *const c_char, _: *const c_char, _: i32) {}
unsafe extern "C" fn output_scale(_: *mut c_void, _: Proxy, _: i32) {}
unsafe extern "C" fn ignore(_: *mut c_void, _: Proxy) {}

unsafe extern "C" fn output_mode(data: *mut c_void, _: Proxy, flags: u32, width: i32, height: i32, _: i32) {
    // Bit 0: the current mode.
    if flags & 1 != 0 {
        unsafe { (*data.cast::<Output>()).pixels = (width, height) };
    }
}

#[repr(C)]
struct XdgOutputListener {
    logical_position: unsafe extern "C" fn(*mut c_void, Proxy, i32, i32),
    logical_size: unsafe extern "C" fn(*mut c_void, Proxy, i32, i32),
    done: unsafe extern "C" fn(*mut c_void, Proxy),
    name: unsafe extern "C" fn(*mut c_void, Proxy, *const c_char),
    description: unsafe extern "C" fn(*mut c_void, Proxy, *const c_char),
}

static XDG: XdgOutputListener = XdgOutputListener { logical_position: xdg_position, logical_size: xdg_size, done: ignore, name: xdg_text, description: xdg_text };

unsafe extern "C" fn xdg_position(_: *mut c_void, _: Proxy, _: i32, _: i32) {}
unsafe extern "C" fn xdg_text(_: *mut c_void, _: Proxy, _: *const c_char) {}

unsafe extern "C" fn xdg_size(data: *mut c_void, _: Proxy, width: i32, height: i32) {
    unsafe { (*data.cast::<Output>()).logical = (width, height) };
}

#[repr(C)]
struct SeatListener {
    capabilities: unsafe extern "C" fn(*mut c_void, Proxy, u32),
    name: unsafe extern "C" fn(*mut c_void, Proxy, *const c_char),
}

static SEAT: SeatListener = SeatListener { capabilities, name: xdg_text };

unsafe extern "C" fn capabilities(data: *mut c_void, seat: Proxy, caps: u32) {
    let w = unsafe { me(data) };
    let lib = w.lib;
    // 1 pointer, 2 keyboard. A device can be unplugged and come back.
    if caps & 1 == 0 {
        unsafe { w.drop_pointer() };
    }
    if caps & 2 == 0 {
        unsafe { w.drop_keyboard() };
        w.repeating = None;
    }
    if caps & 1 != 0 && w.pointer.is_null() {
        unsafe {
            w.pointer = lib.make(seat, 0, lib.pointer);
            (lib.add_listener)(w.pointer, (&raw const POINTER).cast(), data);
        }
    }
    if caps & 2 != 0 && w.keyboard.is_null() {
        unsafe {
            w.keyboard = lib.make(seat, 1, lib.keyboard);
            (lib.add_listener)(w.keyboard, (&raw const KEYBOARD).cast(), data);
        }
    }
}

#[repr(C)]
struct KeyboardListener {
    keymap: unsafe extern "C" fn(*mut c_void, Proxy, u32, c_int, u32),
    enter: unsafe extern "C" fn(*mut c_void, Proxy, u32, Proxy, *mut c_void),
    leave: unsafe extern "C" fn(*mut c_void, Proxy, u32, Proxy),
    key: unsafe extern "C" fn(*mut c_void, Proxy, u32, u32, u32, u32),
    modifiers: unsafe extern "C" fn(*mut c_void, Proxy, u32, u32, u32, u32, u32),
    repeat_info: unsafe extern "C" fn(*mut c_void, Proxy, i32, i32),
}

static KEYBOARD: KeyboardListener = KeyboardListener { keymap, enter: key_enter, leave: key_leave, key, modifiers, repeat_info };

unsafe extern "C" fn keymap(data: *mut c_void, _: Proxy, format: u32, fd: c_int, size: u32) {
    let w = unsafe { me(data) };
    let lib = w.lib;
    // Format 1: an xkb keymap as text, ending in a zero.
    if format == 1 && size > 0 {
        unsafe {
            let map = mmap(ptr::null_mut(), size as usize, 1, 2, fd, 0);
            if map as isize != -1 {
                if std::slice::from_raw_parts(map.cast::<u8>(), size as usize).contains(&0) {
                    let keymap = (lib.xkb_keymap_new_from_string)(w.xkb, map.cast(), 1, 0);
                    if !keymap.is_null() {
                        if !w.state.is_null() {
                            (lib.xkb_state_unref)(w.state);
                        }
                        if !w.keymap.is_null() {
                            (lib.xkb_keymap_unref)(w.keymap);
                        }
                        w.keymap = keymap;
                        w.state = (lib.xkb_state_new)(keymap);
                    }
                }
                munmap(map, size as usize);
            }
        }
    }
    unsafe { close(fd) };
}

unsafe extern "C" fn key_enter(_: *mut c_void, _: Proxy, _: u32, _: Proxy, _: *mut c_void) {}

unsafe extern "C" fn key_leave(data: *mut c_void, _: Proxy, _: u32, _: Proxy) {
    let w = unsafe { me(data) };
    w.repeating = None;
    // Switched away from the game.
    if shared().is_open() {
        shared().notify_opened(false);
    }
}

unsafe extern "C" fn key(data: *mut c_void, _: Proxy, _: u32, _: u32, key: u32, state: u32) {
    // Wayland counts keys as the kernel does; xkb starts 8 higher.
    unsafe { me(data).key(key + 8, state == 1) };
}

unsafe extern "C" fn modifiers(data: *mut c_void, _: Proxy, _: u32, depressed: u32, latched: u32, locked: u32, group: u32) {
    let w = unsafe { me(data) };
    // What's queued happened under the old modifiers.
    unsafe { w.send() };
    if !w.state.is_null() {
        unsafe { (w.lib.xkb_state_update_mask)(w.state, depressed, latched, locked, 0, 0, group) };
    }
}

unsafe extern "C" fn repeat_info(data: *mut c_void, _: Proxy, rate: i32, delay: i32) {
    let w = unsafe { me(data) };
    w.repeat_every = (rate > 0).then(|| Duration::from_secs(1) / rate as u32);
    w.repeat_delay = Duration::from_millis(delay.max(0) as u64);
}

#[repr(C)]
struct PointerListener {
    enter: unsafe extern "C" fn(*mut c_void, Proxy, u32, Proxy, i32, i32),
    leave: unsafe extern "C" fn(*mut c_void, Proxy, u32, Proxy),
    motion: unsafe extern "C" fn(*mut c_void, Proxy, u32, i32, i32),
    button: unsafe extern "C" fn(*mut c_void, Proxy, u32, u32, u32, u32),
    axis: unsafe extern "C" fn(*mut c_void, Proxy, u32, u32, i32),
    frame: unsafe extern "C" fn(*mut c_void, Proxy),
    axis_source: unsafe extern "C" fn(*mut c_void, Proxy, u32),
    axis_stop: unsafe extern "C" fn(*mut c_void, Proxy, u32, u32),
    axis_discrete: unsafe extern "C" fn(*mut c_void, Proxy, u32, i32),
}

static POINTER: PointerListener = PointerListener {
    enter: pointer_enter,
    leave: pointer_leave,
    motion,
    button,
    axis,
    frame: ignore,
    axis_source,
    axis_stop,
    axis_discrete,
};

// Every surface the pointer can be on here is the game's or the overlay's. One
// that holds the pointer keeps it on the game's, under the see-through one.

unsafe extern "C" fn pointer_enter(data: *mut c_void, pointer: Proxy, serial: u32, surface: Proxy, x: i32, y: i32) {
    let w = unsafe { me(data) };
    if w.shield.as_ref().is_some_and(|s| s.surface == surface) {
        // The overlay draws its own pointer. Leaving the shield, the game
        // sets its own again.
        unsafe {
            let version = (w.lib.version)(pointer);
            (w.lib.marshal)(pointer, 0, ptr::null(), version, 0, serial, ptr::null_mut::<c_void>(), 0i32, 0i32);
        }
    }
    w.put(fixed(x), fixed(y));
}

unsafe extern "C" fn pointer_leave(data: *mut c_void, _: Proxy, _: u32, surface: Proxy) {
    let w = unsafe { me(data) };
    if w.shield.as_ref().is_some_and(|s| s.surface == surface) {
        w.events.push(Input::Leave);
    }
}

unsafe extern "C" fn motion(data: *mut c_void, _: Proxy, _: u32, x: i32, y: i32) {
    unsafe { me(data) }.put(fixed(x), fixed(y));
}

impl Window {
    /// The pointer says where it is.
    fn put(&mut self, x: f32, y: f32) {
        self.at = Some((x, y));
        self.placed = true;
        if shared().is_open() {
            let (x, y) = self.position((x, y));
            push_event(&mut self.events, &mut self.held, Input::Move { x, y });
        }
    }
}

#[repr(C)]
struct RelativeListener {
    motion: unsafe extern "C" fn(*mut c_void, Proxy, u32, u32, i32, i32, i32, i32),
}

static RELATIVE: RelativeListener = RelativeListener { motion: relative_motion };

unsafe extern "C" fn relative_motion(data: *mut c_void, _: Proxy, _: u32, _: u32, dx: i32, dy: i32, _: i32, _: i32) {
    let w = unsafe { me(data) };
    w.moved_by.0 += fixed(dx);
    w.moved_by.1 += fixed(dy);
}

/// `at` moved by `by`, kept inside the window.
fn moved(at: (f32, f32), by: (f32, f32), extent: (f32, f32)) -> (f32, f32) {
    let keep = |v: f32, edge: f32| v.min(edge - 1.0).max(0.0);
    (keep(at.0 + by.0, extent.0), keep(at.1 + by.1, extent.1))
}

unsafe extern "C" fn button(data: *mut c_void, _: Proxy, _: u32, _: u32, button: u32, state: u32) {
    let w = unsafe { me(data) };
    if !shared().is_open() {
        return;
    }
    // Count movement that came before the click.
    w.settle();
    let (x, y) = w.position(w.place());
    // The kernel's codes: left, right, middle, side, extra.
    let button = match button {
        0x110 => 0,
        0x111 => 1,
        0x112 => 2,
        0x113 => 3,
        0x114 => 4,
        _ => return,
    };
    push_event(&mut w.events, &mut w.held, Input::Button { button, down: state == 1, x, y });
}

/// Compositors send 15 for one notch of a wheel.
const NOTCH: f32 = 15.0;

unsafe extern "C" fn axis(data: *mut c_void, _: Proxy, _: u32, axis: u32, value: i32) {
    let w = unsafe { me(data) };
    if !shared().is_open() {
        return;
    }
    // Wayland counts down and right as positive; the overlay counts up.
    let notches = fixed(value) / NOTCH;
    let (x, y) = if axis == 0 { (0.0, -notches) } else { (notches, 0.0) };
    push_event(&mut w.events, &mut w.held, Input::Wheel { x, y });
}

unsafe extern "C" fn axis_source(_: *mut c_void, _: Proxy, _: u32) {}
unsafe extern "C" fn axis_stop(_: *mut c_void, _: Proxy, _: u32, _: u32) {}
unsafe extern "C" fn axis_discrete(_: *mut c_void, _: Proxy, _: u32, _: i32) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scale_is_pixels_per_surface_unit() {
        assert_eq!(scale_of((2560, 1440), (2560, 1440)), 1.0);
        assert_eq!(scale_of((3840, 2160), (2560, 1440)), 1.5);
        // Rotated.
        assert_eq!(scale_of((2560, 1440), (1440, 2560)), 1.0);
        assert_eq!(scale_of((2560, 1440), (0, 0)), 1.0);
    }

    #[test]
    fn a_held_pointer_moves_inside_the_window() {
        assert_eq!(moved((10.0, 10.0), (5.0, -3.0), (100.0, 50.0)), (15.0, 7.0));
        assert_eq!(moved((10.0, 10.0), (-30.0, 90.0), (100.0, 50.0)), (0.0, 49.0));
    }
}
