//! A virtual keyboard and mouse for controller layouts that press keys.
#[cfg(target_os = "linux")]
pub use linux::VirtualKeyboardMouse;

#[cfg(target_os = "linux")]
mod linux {
    use crate::vpad::linux::{checked, open, write_records};
    use libc::{_IO, _IOW, input_event, uinput_user_dev};
    use std::collections::BTreeSet;
    use std::fs::File;
    use std::io;
    use std::os::fd::AsRawFd;
    use vdf::steam_input::PadOutput;

    const U: u32 = b'U' as u32;
    const EV_KEY: u16 = 1;
    const EV_REL: u16 = 2;
    const EV_ABS: u16 = 3;
    const ABS_X: u16 = 0;
    const ABS_Y: u16 = 1;
    /// The pointer device's range each way.
    const ACROSS: i32 = 32767;
    const REL_X: u16 = 0;
    const REL_Y: u16 = 1;
    const REL_WHEEL: u16 = 8;
    /// BTN_LEFT, and right, middle, side and extra after it.
    const BTN_MOUSE: u16 = 0x110;

    /// Windows virtual-key code, evdev key code.
    const KEYS: &[(u16, u16)] = &[
        (0x08, 14), (0x09, 15), (0x0d, 28), (0x10, 42), (0x11, 29), (0x12, 56), (0x14, 58), (0x1b, 1), (0x20, 57),
        (0x21, 104), (0x22, 109), (0x23, 107), (0x24, 102), (0x25, 105), (0x26, 103), (0x27, 106), (0x28, 108),
        (0x2d, 110), (0x2e, 111),
        (0x30, 11), (0x31, 2), (0x32, 3), (0x33, 4), (0x34, 5), (0x35, 6), (0x36, 7), (0x37, 8), (0x38, 9), (0x39, 10),
        (0x41, 30), (0x42, 48), (0x43, 46), (0x44, 32), (0x45, 18), (0x46, 33), (0x47, 34), (0x48, 35), (0x49, 23),
        (0x4a, 36), (0x4b, 37), (0x4c, 38), (0x4d, 50), (0x4e, 49), (0x4f, 24), (0x50, 25), (0x51, 16), (0x52, 19),
        (0x53, 31), (0x54, 20), (0x55, 22), (0x56, 47), (0x57, 17), (0x58, 45), (0x59, 21), (0x5a, 44),
        (0x60, 82), (0x61, 79), (0x62, 80), (0x63, 81), (0x64, 75), (0x65, 76), (0x66, 77), (0x67, 71), (0x68, 72), (0x69, 73),
        (0x6a, 55), (0x6b, 78), (0x6d, 74), (0x6e, 83), (0x6f, 98),
        (0x70, 59), (0x71, 60), (0x72, 61), (0x73, 62), (0x74, 63), (0x75, 64), (0x76, 65), (0x77, 66), (0x78, 67), (0x79, 68),
        (0x7a, 87), (0x7b, 88), (0x7c, 183), (0x7d, 184), (0x7e, 185), (0x7f, 186), (0x80, 187), (0x81, 188), (0x82, 189),
        (0x83, 190), (0x84, 191), (0x85, 192), (0x86, 193), (0x87, 194),
        (0xa0, 42), (0xa1, 54), (0xa2, 29), (0xa3, 97), (0xa4, 56), (0xa5, 100),
        (0xad, 113), (0xae, 114), (0xaf, 115), (0xb0, 163), (0xb1, 165), (0xb2, 166), (0xb3, 164),
        (0xba, 39), (0xbb, 13), (0xbc, 51), (0xbd, 12), (0xbe, 52), (0xbf, 53), (0xc0, 41),
        (0xdb, 26), (0xdc, 43), (0xdd, 27), (0xde, 40),
    ];

    fn evdev_key(vk: u16) -> Option<u16> {
        KEYS.iter().find(|(from, _)| *from == vk).map(|(_, to)| *to)
    }

    pub struct VirtualKeyboardMouse {
        file: File,
        held: BTreeSet<u16>,
        /// Movement smaller than a pixel, kept for the next step.
        remainder: [f32; 2],
        /// A device of its own for putting the pointer at a place, and where it last did.
        pointer: Option<(File, Option<[f32; 2]>)>,
    }

    impl VirtualKeyboardMouse {
        /// `points` adds the device for layouts that put the pointer at places.
        pub fn create(points: bool) -> io::Result<Self> {
            let file = open()?;
            let fd = file.as_raw_fd();
            // Marked like the virtual pads, so no reader takes it for a real device.
            let phys = c"water-vpad/keyboard-mouse";
            checked(unsafe { libc::ioctl(fd, _IOW::<*const libc::c_char>(U, 108), phys.as_ptr()) })?;
            let enable = |nr, bit: u16| checked(unsafe { libc::ioctl(fd, _IOW::<i32>(U, nr), libc::c_int::from(bit)) });
            enable(100, EV_KEY)?;
            enable(100, EV_REL)?;
            for key in KEYS.iter().map(|(_, key)| *key).chain((0..5).map(|i| BTN_MOUSE + i)) {
                enable(101, key)?;
            }
            for axis in [REL_X, REL_Y, REL_WHEEL] {
                enable(102, axis)?;
            }
            let mut dev: uinput_user_dev = unsafe { std::mem::zeroed() };
            dev.id = libc::input_id { bustype: 6, vendor: 0, product: 0, version: 1 };
            for (dst, src) in dev.name.iter_mut().zip(b"Water controller keyboard and mouse") {
                *dst = *src as _;
            }
            write_records(&file, std::slice::from_ref(&dev))?;
            checked(unsafe { libc::ioctl(fd, _IO(U, 1)) })?;
            let pointer = if points { Some((pointer()?, None)) } else { None };
            Ok(Self { file, held: BTreeSet::new(), remainder: [0.0; 2], pointer })
        }

        pub fn update(&mut self, out: &PadOutput) -> io::Result<()> {
            let (events, held, remainder) = events(&self.held, self.remainder, out);
            if !events.is_empty() {
                write_records(&self.file, &events)?;
            }
            (self.held, self.remainder) = (held, remainder);
            if let Some((file, last)) = &mut self.pointer {
                if out.pointer != *last
                    && let Some(at) = out.pointer
                {
                    write_records(file, &placed(at))?;
                }
                *last = out.pointer;
            }
            Ok(())
        }
    }

    impl Drop for VirtualKeyboardMouse {
        fn drop(&mut self) {
            // The kernel lets go of held keys with the device.
            unsafe { libc::ioctl(self.file.as_raw_fd(), _IO(U, 2)) };
            if let Some((file, _)) = &self.pointer {
                unsafe { libc::ioctl(file.as_raw_fd(), _IO(U, 2)) };
            }
        }
    }

    /// An absolute pointer, as virtual machines have: two axes and a button,
    /// which is what makes the desktop take it for a mouse.
    fn pointer() -> io::Result<File> {
        let file = open()?;
        let fd = file.as_raw_fd();
        let phys = c"water-vpad/pointer";
        checked(unsafe { libc::ioctl(fd, _IOW::<*const libc::c_char>(U, 108), phys.as_ptr()) })?;
        let enable = |nr, bit: u16| checked(unsafe { libc::ioctl(fd, _IOW::<i32>(U, nr), libc::c_int::from(bit)) });
        enable(100, EV_KEY)?;
        enable(100, EV_ABS)?;
        enable(101, BTN_MOUSE)?;
        enable(103, ABS_X)?;
        enable(103, ABS_Y)?;
        let mut dev: uinput_user_dev = unsafe { std::mem::zeroed() };
        dev.id = libc::input_id { bustype: 6, vendor: 0, product: 0, version: 1 };
        for (dst, src) in dev.name.iter_mut().zip(b"Water controller pointer") {
            *dst = *src as _;
        }
        dev.absmax[usize::from(ABS_X)] = ACROSS;
        dev.absmax[usize::from(ABS_Y)] = ACROSS;
        write_records(&file, std::slice::from_ref(&dev))?;
        checked(unsafe { libc::ioctl(fd, _IO(U, 1)) })?;
        Ok(file)
    }

    /// The events that move the pointer to `at`. The kernel drops an axis that
    /// has not changed, though a real mouse may have moved since, so it steps
    /// aside first.
    fn placed(at: [f32; 2]) -> Vec<input_event> {
        let [x, y] = at.map(|v| (v.clamp(0.0, 1.0) * ACROSS as f32).round() as i32);
        let aside = |v: i32| if v > 0 { v - 1 } else { 1 };
        [(aside(x), aside(y)), (x, y)].into_iter().flat_map(|(x, y)| {
            [(EV_ABS, ABS_X, x), (EV_ABS, ABS_Y, y), (0, 0, 0)]
        })
        .map(|(kind, code, value)| {
            let mut event = unsafe { std::mem::zeroed::<input_event>() };
            (event.type_, event.code, event.value) = (kind, code, value);
            event
        })
        .collect()
    }

    fn events(held: &BTreeSet<u16>, remainder: [f32; 2], out: &PadOutput) -> (Vec<input_event>, BTreeSet<u16>, [f32; 2]) {
        let now: BTreeSet<u16> = out.keys.iter().filter_map(|vk| evdev_key(*vk))
            .chain(out.mouse_buttons.iter().filter(|b| (1..=5).contains(*b)).map(|b| BTN_MOUSE + u16::from(*b) - 1))
            .collect();
        let mut events = Vec::new();
        let mut emit = |kind, code, value| {
            let mut event = unsafe { std::mem::zeroed::<input_event>() };
            (event.type_, event.code, event.value) = (kind, code, value);
            events.push(event);
        };
        held.difference(&now).for_each(|key| emit(EV_KEY, *key, 0));
        now.difference(held).for_each(|key| emit(EV_KEY, *key, 1));
        let total = [remainder[0] + out.motion[0], remainder[1] + out.motion[1]];
        for (axis, value) in [(REL_X, total[0].trunc() as i32), (REL_Y, total[1].trunc() as i32), (REL_WHEEL, out.wheel)] {
            if value != 0 {
                emit(EV_REL, axis, value);
            }
        }
        if !events.is_empty() {
            events.push(unsafe { std::mem::zeroed() });
        }
        (events, now, total.map(f32::fract))
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn brief(events: &[input_event]) -> Vec<(u16, u16, i32)> {
            events.iter().map(|e| (e.type_, e.code, e.value)).collect()
        }

        #[test]
        fn presses_releases_and_slow_movement() {
            let out = PadOutput { keys: [0x57].into(), mouse_buttons: [2].into(), motion: [0.6, -1.5], ..Default::default() };
            let (first, held, rest) = events(&BTreeSet::new(), [0.0; 2], &out);
            assert_eq!(brief(&first), [(1, 17, 1), (1, 0x111, 1), (2, 1, -1), (0, 0, 0)]);
            // Still held: only the part of a pixel that has added up.
            let (second, held, rest) = events(&held, rest, &out);
            assert_eq!(brief(&second), [(2, 0, 1), (2, 1, -2), (0, 0, 0)]);
            let (third, held, _) = events(&held, rest, &PadOutput::default());
            assert_eq!(brief(&third), [(1, 17, 0), (1, 0x111, 0), (0, 0, 0)]);
            assert!(held.is_empty());
        }

        #[test]
        fn a_place_is_sent_even_when_it_repeats() {
            assert_eq!(brief(&placed([0.0, 1.0])), [(3, 0, 1), (3, 1, 32766), (0, 0, 0), (3, 0, 0), (3, 1, 32767), (0, 0, 0)]);
        }

        #[test]
        fn every_key_a_layout_can_name_exists() {
            for name in ["A", "Z", "0", "9", "F1", "F12", "F24", "LEFT_SHIFT", "RIGHT_ALT", "UP_ARROW", "KEYPAD_5", "VOLUME_UP", "SPACE", "ESCAPE", "APOSTROPHE"] {
                let vk = vdf::controller::key_code(name).unwrap_or_else(|| panic!("{name}"));
                assert!(evdev_key(vk).is_some(), "{name}");
            }
        }
    }
}
