//! What the layout editor offers, for the desktop settings and Big Picture alike.

use client::{Control, LayoutDocument, Output};
use i18n::t;
use vdf::steam_input::editor::{self, Command, Set};

const KEYS_LETTERS: &[u16] = &[
    b'W' as u16, b'A' as u16, b'S' as u16, b'D' as u16,
    b'E' as u16, b'R' as u16, b'F' as u16, b'Q' as u16,
    b'C' as u16, b'V' as u16, b'G' as u16, b'X' as u16,
    b'Z' as u16, b'T' as u16, b'I' as u16, b'M' as u16,
];

const KEYS_MODIFIERS: &[u16] = &[
    0x20, 0x10, 0x11, 0x12, 0x09, 0x0D, 0x1B, 0x08,
    0x26, 0x28, 0x25, 0x27,
];

const KEYS_NUMBERS: &[u16] = &[
    b'1' as u16, b'2' as u16, b'3' as u16, b'4' as u16, b'5' as u16,
    b'6' as u16, b'7' as u16, b'8' as u16, b'9' as u16, b'0' as u16,
];

const KEYS_FUNCTION: &[u16] = &[
    0x70, 0x71, 0x72, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7A, 0x7B,
];

pub struct Slot {
    pub source: &'static str,
    pub input: String,
    pub name: String,
}

fn slot(source: &'static str, input: impl Into<String>, name: impl Into<String>) -> Slot {
    Slot { source, input: input.into(), name: name.into() }
}

/// The inputs a stick, trackpad or the d-pad has in the mode it is in.
fn movement_slots(doc: &LayoutDocument, set: usize, source: &'static str, short: &str, directions: bool) -> Vec<Slot> {
    let mode = editor::source_mode(doc, set, source).unwrap_or_default();
    let mut slots = Vec::new();
    match mode.as_str() {
        "radial_menu" | "touch_menu" | "hotbar" => {
            let bound = (0..21).rev().find(|i| !editor::presses(doc, set, source, &format!("touch_menu_button_{i}")).is_empty());
            let count = editor::source_number(doc, set, source, "touch_menu_button_count")
                .map_or(bound.map_or(0, |i| i + 1), |n| n.clamp(0.0, 21.0) as usize);
            // A radial menu's first entry is its middle, and the ring counts from one.
            let radial = mode == "radial_menu";
            slots.extend((0..count).map(|i| {
                let name = if radial && i == 0 {
                    t!("{control} center", control = short)
                } else {
                    t!("{control} entry {n}", control = short, n = i + usize::from(!radial))
                };
                slot(source, format!("touch_menu_button_{i}"), name)
            }));
        }
        "scrollwheel" => {
            slots.push(slot(source, "scroll_clockwise", format!("{short} ↻")));
            slots.push(slot(source, "scroll_counterclockwise", format!("{short} ↺")));
            slots.extend((0..10).map(|i| {
                slot(source, format!("scroll_wheel_list_{i}"), t!("{control} list {n}", control = short, n = i + 1))
            }));
        }
        _ if mode == "dpad" || directions => {
            for (input, arrow) in [("dpad_north", "↑"), ("dpad_south", "↓"), ("dpad_west", "←"), ("dpad_east", "→")] {
                slots.push(slot(source, input, format!("{short} {arrow}")));
            }
        }
        _ => {}
    }
    slots
}

pub fn sections(doc: &LayoutDocument, set: usize) -> Vec<(&'static str, Vec<Slot>)> {
    let button = |source, input: &str, control: Control| slot(source, input, control.name());
    let mut sections = vec![
        (t!("Face buttons"), vec![
            button("button_diamond", "button_a", Control::A),
            button("button_diamond", "button_b", Control::B),
            button("button_diamond", "button_x", Control::X),
            button("button_diamond", "button_y", Control::Y),
        ]),
        (t!("Bumpers & Triggers"), vec![
            button("switch", "left_bumper", Control::LB),
            button("switch", "right_bumper", Control::RB),
            button("left_trigger", "click", Control::LT),
            slot("left_trigger", "edge", t!("LT soft pull")),
            button("right_trigger", "click", Control::RT),
            slot("right_trigger", "edge", t!("RT soft pull")),
        ]),
    ];
    let mode = editor::source_mode(doc, set, "dpad");
    let mut menu = movement_slots(doc, set, "dpad", "D-pad", mode.is_none());
    menu.push(button("switch", "button_escape", Control::Start));
    menu.push(button("switch", "button_menu", Control::Back));
    sections.push((t!("D-pad & Menu"), menu));
    for (heading, source, short, click, ring) in [
        (t!("Left stick"), "joystick", "LS", Control::L3, t!("LS outer ring")),
        (t!("Right stick"), "right_joystick", "RS", Control::R3, t!("RS outer ring")),
    ] {
        let mut slots = vec![button(source, "click", click), slot(source, "edge", ring)];
        slots.extend(movement_slots(doc, set, source, short, false));
        sections.push((heading, slots));
    }
    sections.push((t!("Back paddles & Gyro"), vec![
        button("switch", "button_back_left", Control::L4),
        button("switch", "button_back_right", Control::R4),
        button("switch", "button_back_left2", Control::L5),
        button("switch", "button_back_right2", Control::R5),
        slot("gyro", "", Control::Gyro.name()),
    ]));
    for (heading, source, short) in [
        (t!("Left trackpad"), "left_trackpad", "LP"),
        (t!("Right trackpad"), "right_trackpad", "RP"),
        (t!("Trackpad"), "center_trackpad", "TP"),
    ] {
        if editor::source_mode(doc, set, source).is_some() {
            let mut slots = vec![slot(source, "click", t!("{control} click", control = short))];
            slots.extend(movement_slots(doc, set, source, short, false));
            sections.push((heading, slots));
        }
    }
    sections
}

pub fn kind_label(kind: &str) -> String {
    match kind {
        "Full_Press" => t!("Regular press").into(),
        "Long_Press" => t!("Long press").into(),
        "Double_Press" => t!("Double press").into(),
        "Start_Press" => t!("Start press").into(),
        "release" => t!("Release press").into(),
        "Soft_Press" => t!("Soft press").into(),
        "chord" => t!("Chorded press").into(),
        other => other.to_string(),
    }
}

pub fn describe(command: &Command, sets: &[Set]) -> String {
    let title = |at: &usize| sets.get(*at).map_or_else(|| (at + 1).to_string(), |s| s.title.clone());
    match command {
        Command::Output(Output::Unassigned) => t!("Unassigned").into(),
        Command::Output(output) => output.display_label(),
        Command::Screenshot => t!("Screenshot").into(),
        Command::Keyboard => t!("Show keyboard").into(),
        Command::QuitGame => t!("Quit game").into(),
        Command::HoldLayer(at) => t!("Hold {name}", name = title(at)),
        Command::AddLayer(at) => t!("Add {name}", name = title(at)),
        Command::RemoveLayer(at) => t!("Remove {name}", name = title(at)),
        Command::ChangeSet(at) => t!("Switch to {name}", name = title(at)),
        Command::NextSet => t!("Next action set").into(),
        Command::PreviousSet => t!("Previous action set").into(),
        Command::Other(raw) if raw.starts_with("mode_shift") => t!("Mode shift").into(),
        Command::Other(raw) => command_name(raw).map_or_else(|| raw.clone(), str::to_string),
    }
}

/// A plain name for a command the editor can show but not set up.
fn command_name(raw: &str) -> Option<&'static str> {
    let mut words = raw.split_whitespace();
    if !words.next()?.eq_ignore_ascii_case("controller_action") {
        return None;
    }
    Some(match words.next()?.to_ascii_lowercase().as_str() {
        "mouse_position" => t!("Move cursor to a spot"),
        "mouse_delta" => t!("Move cursor by an amount"),
        "camera_reset" => t!("Reset camera"),
        "dots_per_360_calibration_spin" => t!("Turn camera"),
        "set_led" => t!("Light colour"),
        "toggle_rumble" => t!("Toggle vibration"),
        _ => return None,
    })
}

/// Buttons a chord can be made with, by their bit in Steam's button masks.
pub const PARTNERS: [(u32, &str); 18] = [
    (7, "A"), (5, "B"), (6, "X"), (4, "Y"), (3, "LB"), (2, "RB"), (1, "LT"), (0, "RT"), (22, "L3"), (26, "R3"),
    (14, "Start"), (12, "Back"), (8, "D-pad ↑"), (11, "D-pad ↓"), (10, "D-pad ←"), (9, "D-pad →"), (41, "L4"), (42, "R4"),
];

/// Modes a stick can be switched to.
pub fn modes() -> [(&'static str, &'static str); 10] {
    [
        ("joystick_move", t!("Joystick")),
        ("joystick_mouse", t!("Mouse")),
        ("flickstick", t!("Flick stick")),
        ("mouse_region", t!("Mouse region")),
        ("dpad", t!("D-pad")),
        ("radial_menu", t!("Radial menu")),
        ("touch_menu", t!("Touch menu")),
        ("hotbar", t!("Hotbar menu")),
        ("scrollwheel", t!("Scroll wheel")),
        ("none", t!("Off")),
    ]
}

pub fn mode_name(mode: Option<&str>) -> String {
    match mode {
        None => t!("Unchanged").into(),
        Some("joystick_camera" | "mouse_joystick") => t!("Joystick camera").into(),
        Some("absolute_mouse" | "relative_mouse") => t!("Mouse").into(),
        Some("" | "disabled") => t!("Off").into(),
        Some(mode) => modes().iter().find(|(id, _)| *id == mode).map_or_else(|| mode.replace('_', " "), |(_, name)| name.to_string()),
    }
}

/// The values of each named setting, as Steam stores them.
pub fn stick_outputs() -> [(&'static str, &'static str); 3] {
    [("0", t!("Left stick")), ("1", t!("Right stick")), ("2", t!("Mouse"))]
}

pub fn output_axes() -> [(&'static str, &'static str); 3] {
    [("2", t!("Both")), ("1", t!("Horizontal only")), ("0", t!("Vertical only"))]
}

/// Whose layout an editor has open. A saved copy keeps the title of the layout
/// it came from, so the name alone doesn't tell.
pub fn showing(choice: &client::BindingChoice, source: &str) -> Option<&'static str> {
    match choice {
        client::BindingChoice::Custom(_) => Some(t!("Showing your saved layout.")),
        // Steam's picks are filed as the player's ("User configuration", "User Workshop").
        client::BindingChoice::Auto if source.starts_with("User ") => Some(t!("Showing your layout from Steam.")),
        _ => None,
    }
}

pub fn curves() -> [(&'static str, &'static str); 6] {
    [("0", t!("Linear")), ("1", t!("Aggressive")), ("2", t!("Relaxed")), ("3", t!("Wide")), ("4", t!("Extra wide")), ("5", t!("Custom"))]
}

pub fn deadzones() -> [(&'static str, &'static str); 3] {
    [("1", t!("Controller setting")), ("2", t!("Custom")), ("0", t!("None"))]
}

pub fn shapes() -> [(&'static str, &'static str); 3] {
    [("0", t!("Cross")), ("1", t!("Circle")), ("2", t!("Square"))]
}

pub fn trigger_styles() -> [(&'static str, &'static str); 6] {
    [
        ("0", t!("Simple threshold")),
        ("1", t!("Hair trigger")),
        ("2", t!("Hip fire, aggressive")),
        ("3", t!("Hip fire")),
        ("4", t!("Hip fire, relaxed")),
        ("5", t!("Hip fire, exclusive")),
    ]
}

pub fn snap_angles() -> [(&'static str, &'static str); 6] {
    [
        ("0", t!("No snapping")),
        ("1", t!("180 degrees")),
        ("2", t!("90 degrees")),
        ("3", t!("Sixths")),
        ("4", t!("Eighths")),
        ("5", t!("Forward only")),
    ]
}

/// Which trigger pulls quieten a stick's movement.
pub fn dampening() -> [(&'static str, &'static str); 7] {
    [
        ("0", t!("Off")),
        ("1", t!("Right trigger, soft pull")),
        ("2", t!("Left trigger, soft pull")),
        ("3", t!("Both triggers, soft pull")),
        ("4", t!("Right trigger, soft or full pull")),
        ("5", t!("Left trigger, soft or full pull")),
        ("6", t!("Both triggers, soft or full pull")),
    ]
}

pub fn trigger_outputs() -> [(&'static str, &'static str); 3] {
    [("1", t!("Left trigger")), ("2", t!("Right trigger")), ("0", t!("Off"))]
}

pub fn fire_types() -> [(&'static str, &'static str); 4] {
    [("0", t!("Click")), ("1", t!("Click release")), ("2", t!("Release")), ("3", t!("Always"))]
}

/// Which of [`deadzones`] a part uses, filling in what a layout leaves unsaid.
pub fn deadzone_in_use(doc: &LayoutDocument, set: usize, part: editor::Part) -> usize {
    let has_radii = ["deadzone_inner_radius", "deadzone_outer_radius", "deadzone"]
        .iter()
        .any(|key| editor::text(doc, set, part, key).is_some());
    match editor::number(doc, set, part, "deadzone_enable_type") {
        Some(1.0) => 0,
        Some(2.0) => 1,
        Some(0.0) => 2,
        _ if has_radii => 1,
        _ if part.is_stick() => 0,
        _ => 2,
    }
}

/// Everything a command can be, under headings.
pub fn targets(doc: &LayoutDocument, sets: &[Set]) -> Vec<(&'static str, Vec<(Command, String)>)> {
    let named = |command: Command| {
        let label = describe(&command, sets);
        (command, label)
    };
    let pad = Control::ALL.iter().filter(|c| c.pad_output() && !c.vector())
        .map(|&c| (Command::Output(Output::Pad(c)), c.name().to_string())).collect();
    let mouse = [
        Output::MouseButton(1), Output::MouseButton(2), Output::MouseButton(3), Output::MouseButton(4), Output::MouseButton(5),
        Output::Wheel(1), Output::Wheel(-1),
    ]
    .into_iter().map(|o| named(Command::Output(o))).collect();
    let mut targets = vec![(t!("Gamepad button / trigger"), pad), (t!("Mouse"), mouse)];
    for (heading, keys) in [
        (t!("Letters"), KEYS_LETTERS),
        (t!("Modifiers & Navigation"), KEYS_MODIFIERS),
        (t!("Numbers"), KEYS_NUMBERS),
        (t!("Function keys"), KEYS_FUNCTION),
    ] {
        targets.push((heading, keys.iter().map(|&vk| (Command::Output(Output::Key(vk)), client::controller_key_name(vk))).collect()));
    }
    targets.push((t!("System"), [Command::Screenshot, Command::Keyboard, Command::QuitGame].into_iter().map(named).collect()));
    if sets.len() > 1 {
        let mut moves = Vec::new();
        for (at, set) in sets.iter().enumerate() {
            if set.layer {
                moves.extend([Command::HoldLayer(at), Command::AddLayer(at), Command::RemoveLayer(at)].into_iter().map(named));
            } else {
                moves.push(named(Command::ChangeSet(at)));
            }
        }
        if sets.iter().filter(|s| !s.layer).count() > 1 {
            moves.extend([Command::NextSet, Command::PreviousSet].into_iter().map(named));
        }
        targets.push((t!("Action sets & layers"), moves));
    }
    let actions: Vec<_> = doc.native_actions().into_iter().take(32)
        .map(|(set, action)| {
            let label = format!("{set} · {action}");
            (Command::Output(Output::Native(set, action)), label)
        }).collect();
    if !actions.is_empty() {
        targets.push((t!("Game actions"), actions));
    }
    targets
}
