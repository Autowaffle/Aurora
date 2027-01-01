//! Runs a Steam Input layout: physical controller state in, gamepad, keyboard
//! and mouse state out.
//!
//! The layout is compiled once ([`Layout`]) and stepped at the poll rate
//! ([`Engine`]). Nothing here touches a device, so the behaviour is testable
//! without a controller.
use crate::Obj;
use crate::controller::{Control, LayoutDocument, Output};
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::sync::Arc;
use std::time::Duration;

const FULL_SCALE: f32 = 32767.0;
/// How long a one-shot activator (tap, start press, release) holds its output.
/// Measured from Steam, and long enough for a game polling at 30 Hz to see it.
const PULSE: Duration = Duration::from_millis(34);
/// How often turbo repeats where the layout doesn't say.
const REPEAT: Duration = Duration::from_millis(100);
/// Where a trigger's full and soft pull start where a layout doesn't say, and
/// where a soft pull lets go, as a share of where it started. Measured.
const TRIGGER_FULL_PULL: f32 = 0.945;
const TRIGGER_SOFT_PULL: f32 = 0.38;
const TRIGGER_RELEASE: f32 = 0.6;
/// How long a long and a double press take where a layout doesn't say. The
/// double press counts from the first press. Measured.
const LONG_PRESS: Duration = Duration::from_millis(450);
const DOUBLE_PRESS: Duration = Duration::from_millis(193);
const STICK_EDGE: f32 = 25000.0 / FULL_SCALE;
/// How far out a stick presses a direction where the layout names no deadzone,
/// and how much further in it lets go. Measured.
const DIRECTION_DEADZONE: f32 = 0.37;
const DIRECTION_SLACK: f32 = 0.04;
/// Mouse speed of a fully deflected stick at 100% sensitivity, in pixels per second.
const STICK_MOUSE_SPEED: f32 = 1500.0;
/// The same in a Steam layout: with no sensitivity named, and for each unit
/// of one. Measured, the second at 25, 50, 100, 200 and 400.
const LAYOUT_MOUSE_SPEED: f32 = 4515.0;
const MOUSE_SPEED_PER_SENSITIVITY: f32 = 16.44;
/// Unless a layout names a curve, its stick moves the mouse by each axis's
/// deflection raised to this. Measured.
const LAYOUT_MOUSE_POWER: f32 = 1.5;
/// Pixels per radian of controller rotation at 100% sensitivity.
const GYRO_MOUSE_SPEED: f32 = 300.0;
/// Rotation speed (rad/s) that pushes a gyro-driven stick to its edge.
const GYRO_STICK_FULL: f32 = 5.0;
/// Pixels for a swipe across a whole trackpad at 100% sensitivity.
const PAD_MOUSE_SPEED: f32 = 1200.0;
// Trackpad and dampening behaviour. All estimates until measured.
/// Finger speed, in pad widths a second, that holds a camera stick all the way over.
const PAD_CAMERA_FULL: f32 = 1.5;
/// Finger speed is averaged over about this long, in seconds.
const PAD_SPEED_SMOOTHING: f32 = 0.02;
/// A lift this fast is a swipe, held for these times at swipe duration low, medium and high.
const SWIPE_SPEED: f32 = 2.0;
const SWIPE_HOLD: [Duration; 3] = [Duration::from_millis(50), Duration::from_millis(100), Duration::from_millis(200)];
/// How long a smoothed stick takes to spring back, in seconds.
const SPRING_TIME: f32 = 0.1;
/// How long a trackball takes to slow by about two thirds at low, medium and high friction.
const GLIDE_TIME: [f32; 3] = [1.0, 0.4, 0.15];
/// Adaptive centering's range where the layout names none, as a share of the pad's radius.
const ADAPTIVE_RANGE: f32 = 0.6;
/// The screen's shape, which mouse region needs to draw a circle.
const SCREEN_ASPECT: f32 = 16.0 / 9.0;
/// A mouse region's radius at size 100, as a share of the screen's height.
/// Measured. The size is Steam's default.
const REGION_RADIUS: f32 = 1.275;
const REGION_SIZE: f32 = 80.0;
/// Milliseconds between a camera reset's look down and its way back, for each
/// square root of the command's middle number. Fits what was measured at 0,
/// 200 and 1000.
const CAMERA_PAUSE_MS: f32 = 2.05;
/// The longest a camera command may take, whatever a layout says.
const LONGEST_TURN: Duration = Duration::from_secs(5);
/// How much trigger dampening takes off where the layout names no amount, in percent.
const DAMPENING_AMOUNT: f32 = 50.0;
/// The guide button among [`PadInput::buttons`].
const GUIDE: u16 = 0x0400;
const CHANGE_PRESET_PREVIOUS: usize = 32765;
const CHANGE_PRESET_NEXT: usize = 32766;

pub mod editor;

// ------------------------------------------------------------------ in and out

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Touch {
    pub down: bool,
    pub click: bool,
    /// `0.0..=1.0`, from the top left.
    pub x: f32,
    pub y: f32,
}

/// One uncalibrated reading of the physical controller.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PadInput {
    /// XInput button bits.
    pub buttons: u16,
    /// Bits 0..4: R4, L4, R5, L5.
    pub paddles: u8,
    pub capture: bool,
    /// `-1.0..=1.0`, +Y up.
    pub left: [f32; 2],
    pub right: [f32; 2],
    pub triggers: [f32; 2],
    /// Pitch, yaw, roll in rad/s.
    pub gyro: Option<[f32; 3]>,
    pub touch: [Touch; 2],
    /// `touch` is a left and a right pad rather than one pad in the middle.
    pub two_trackpads: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PadOutput {
    /// Where to put the mouse pointer, as shares of the screen from its top left.
    pub pointer: Option<[f32; 2]>,
    /// The colour to give the controller's light.
    pub led: Option<[u8; 3]>,
    pub buttons: u16,
    pub left: [f32; 2],
    pub right: [f32; 2],
    pub triggers: [f32; 2],
    /// Held Windows virtual-key codes.
    pub keys: BTreeSet<u16>,
    /// Held mouse buttons, 1 to 5.
    pub mouse_buttons: BTreeSet<u8>,
    /// Wheel notches in this step, up is positive.
    pub wheel: i32,
    /// Mouse movement in this step, in pixels, +Y down.
    pub motion: [f32; 2],
    /// Things for Water itself to do, each asked for once in the step it was pressed.
    pub commands: Vec<System>,
    /// The on-screen menu in use.
    pub menu: Option<Menu>,
}

/// What Steam's system commands ask of the client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum System {
    Screenshot,
    Keyboard,
    QuitGame,
    ToggleRumble,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuKind {
    Radial,
    /// A touch menu's grid.
    Grid,
    Hotbar,
    /// The on-screen keyboard: rows of ten, then five keys twice as wide
    /// ([`KEYBOARD_SPECIAL`]).
    Keyboard,
}

/// An on-screen menu, for the client to draw.
#[derive(Debug, Clone, PartialEq)]
pub struct Menu {
    pub kind: MenuKind,
    /// The label of every place, empty where nothing is bound.
    pub items: Vec<String>,
    pub selected: Option<usize>,
    /// Where its middle is, as a share of the screen from the top left.
    pub position: [f32; 2],
    /// 1.0 is the normal size.
    pub scale: f32,
    pub opacity: f32,
}

/// The controller's own calibration, which layouts refer to as "controller preference".
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Preferences {
    pub left_deadzone: f32,
    pub right_deadzone: f32,
    pub trigger_threshold: f32,
}

// ------------------------------------------------------------------ analog response

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DeadzoneSource {
    Off,
    Preference,
    Custom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
    /// Each axis on its own.
    Cross,
    Circle,
    /// Cross, with the round stick stretched towards a square.
    Square,
}

/// How a stick or trigger turns into output: deadzones, curve, scale and axes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Response {
    source: DeadzoneSource,
    shape: Shape,
    inner: f32,
    outer: f32,
    bend: f32,
    /// What a trigger's travel is raised to.
    power: f32,
    /// The curve follows the distance from the centre instead of each axis.
    circular: bool,
    anti_deadzone: f32,
    anti_deadzone_buffer: f32,
    scale: [f32; 2],
    axes: [bool; 2],
    rotation: f32,
    /// The least an axis that moves at all sends, to get over a game's own deadzone.
    minimum: [f32; 2],
}

/// How far each of Steam's response curves bends (see [`curve`]): Linear,
/// Aggressive, Relaxed, Wide, Extra Wide. Steam names them without publishing
/// numbers; these were measured from the official client's virtual pad.
const CURVES: [f32; 5] = [1.0, 0.35, 2.0, 7.0 / 3.0, 3.0];
const CUSTOM_CURVE: usize = 5;

fn curve_bend(settings: &Settings) -> f32 {
    match settings.number("curve_exponent") {
        // The custom slider runs the other way: 200 is a straight line.
        Some(n) if n == CUSTOM_CURVE as f32 => settings
            .number("custom_curve_exponent")
            .map_or(1.0, |v| 200.0 / v.clamp(1.0, 2000.0)),
        Some(n) if n >= 0.0 => CURVES.get(n as usize).copied().unwrap_or(1.0),
        _ => 1.0,
    }
}

/// Triggers follow other curves than sticks: the travel raised to a power, for
/// Linear, Aggressive, Relaxed, Wide and Extra Wide. Measured.
const TRIGGER_CURVES: [f32; 5] = [1.0, 0.35, 1.5, 2.0, 3.0];
/// The part of that left unused at each end where a layout names no deadzone. Measured.
const TRIGGER_INNER: f32 = 0.04;
const TRIGGER_OUTER: f32 = 0.97;

fn trigger_power(settings: &Settings) -> f32 {
    match settings.number("curve_exponent") {
        // Custom: the number in thousandths, as measured at 150 and 290.
        Some(n) if n == CUSTOM_CURVE as f32 => settings
            .number("custom_curve_exponent")
            .map_or(1.0, |v| v.clamp(1.0, 2000.0) / 1000.0),
        Some(n) if n >= 0.0 => TRIGGER_CURVES.get(n as usize).copied().unwrap_or(1.0),
        _ => 1.0,
    }
}

/// Steam's response curve for sticks. Despite the setting's name it is no power curve,
/// and it applies to the controller's own value, before the deadzones.
fn curve(value: f32, bend: f32) -> f32 {
    let value = value.clamp(0.0, 1.0);
    value / (value + bend * (1.0 - value))
}

/// Where a stick sent on as a stick is at its edge with the controller's own
/// deadzone. Measured on one controller: 0.86 on one stick, 0.87 on the other.
const PREFERENCE_OUTER: f32 = 0.865;

/// How far a square deadzone stretches an axis, by the angle between that axis
/// and where the stick points. Measured every 22.5 degrees, straight lines between.
const SQUARE_STRETCH: [f32; 5] = [1.0, 1.01, std::f32::consts::SQRT_2, 1.27, 1.27];

fn square_stretch(along: f32, across: f32) -> f32 {
    let step = across.abs().atan2(along.abs()).to_degrees() / 22.5;
    let at = (step as usize).min(SQUARE_STRETCH.len() - 2);
    let part = (step - at as f32).clamp(0.0, 1.0);
    SQUARE_STRETCH[at] + (SQUARE_STRETCH[at + 1] - SQUARE_STRETCH[at]) * part
}

/// Stretch `inner..outer` to `0..1`.
fn remap(value: f32, inner: f32, outer: f32) -> f32 {
    if value <= inner { 0.0 } else { ((value - inner) / (outer - inner).max(0.001)).min(1.0) }
}

impl Response {
    fn from_settings(settings: &Settings) -> Self {
        let radius = |key, default: f32| settings.number(key).map_or(default, |v| (v / FULL_SCALE).clamp(0.0, 1.0));
        let has_radii = ["deadzone_inner_radius", "deadzone_outer_radius", "deadzone"].iter().any(|k| settings.text(k).is_some());
        let scale = |key, invert| {
            let percent = settings.number(key).unwrap_or(100.0).clamp(0.0, 1000.0) / 100.0;
            if settings.flag(invert) { -percent } else { percent }
        };
        let axes = match settings.number("output_axis") {
            Some(0.0) => [false, true],
            Some(1.0) => [true, false],
            _ => [true, true],
        };
        Self {
            source: match settings.number("deadzone_enable_type") {
                Some(0.0) => DeadzoneSource::Off,
                Some(1.0) => DeadzoneSource::Preference,
                Some(2.0) => DeadzoneSource::Custom,
                // Layouts from before the option existed always used their radii.
                _ if has_radii => DeadzoneSource::Custom,
                _ => DeadzoneSource::Preference,
            },
            shape: match settings.number("deadzone_shape") {
                Some(0.0) => Shape::Cross,
                Some(2.0) => Shape::Square,
                _ => Shape::Circle,
            },
            inner: radius("deadzone_inner_radius", radius("deadzone", 0.0)),
            outer: radius("deadzone_outer_radius", 1.0),
            bend: curve_bend(settings),
            power: trigger_power(settings),
            circular: settings.number("acceleration_axis_style") == Some(1.0),
            anti_deadzone: radius("anti_deadzone", 0.0),
            anti_deadzone_buffer: radius("anti_deadzone_buffer", 0.0),
            scale: [scale("sensitivity_horiz_scale", "invert_x"), scale("sensitivity_vert_scale", "invert_y")],
            axes,
            rotation: rotation(settings).to_radians(),
            minimum: [radius("mousejoystick_deadzone_x", 0.0), radius("mousejoystick_deadzone_y", 0.0)],
        }
    }

    fn radii(&self, preference: f32) -> (f32, f32) {
        match self.source {
            DeadzoneSource::Off => (0.0, 1.0),
            DeadzoneSource::Preference => (preference, 1.0),
            DeadzoneSource::Custom => (self.inner, self.outer.max(self.inner)),
        }
    }

    /// A trigger's response: a layout that says nothing about deadzones still
    /// has a little at both ends.
    fn for_trigger(settings: &Settings) -> Self {
        let response = Self::from_settings(settings);
        if settings.0.iter().any(|(k, _)| k.starts_with("deadzone")) {
            return response;
        }
        Self { source: DeadzoneSource::Custom, inner: TRIGGER_INNER, outer: TRIGGER_OUTER, ..response }
    }

    pub fn stick(&self, v: [f32; 2], preference: f32) -> [f32; 2] {
        self.shaped(v, self.radii(preference))
    }

    /// The same for a stick that stays a stick, which is at its edge a little
    /// early where the deadzone is the controller's own.
    pub fn joystick(&self, v: [f32; 2], preference: f32) -> [f32; 2] {
        let (inner, outer) = self.radii(preference);
        let own = self.source == DeadzoneSource::Preference && preference > 0.0;
        self.shaped(v, (inner, if own { PREFERENCE_OUTER } else { outer }))
    }

    fn shaped(&self, [x, y]: [f32; 2], (inner, outer): (f32, f32)) -> [f32; 2] {
        let (sin, cos) = self.rotation.sin_cos();
        let v = [x * cos + y * sin, y * cos - x * sin];
        let shape = if self.source == DeadzoneSource::Custom { self.shape } else { Shape::Circle };
        let radial = |v: [f32; 2], length: &dyn Fn(f32) -> f32| {
            let distance = v[0].hypot(v[1]);
            let length = if distance > 0.0 { length(distance) } else { 0.0 };
            if length == 0.0 { [0.0; 2] } else { v.map(|a| a / distance * length) }
        };
        let pointed = v;
        // Anti-deadzone comes before everything else, in the deadzone's own shape,
        // once the stick is further out than the buffer.
        let lift = |a: f32| self.anti_deadzone + a.min(1.0) * (1.0 - self.anti_deadzone);
        let v = if self.anti_deadzone > 0.0 && v[0].hypot(v[1]) > self.anti_deadzone_buffer {
            if shape == Shape::Circle { radial(v, &lift) } else { v.map(|a| if a == 0.0 { a } else { lift(a.abs()).copysign(a) }) }
        } else {
            v
        };
        // Then the curve: along the radius where the player asked for that or the
        // deadzone is a circle, else per axis.
        let round = self.circular || shape == Shape::Circle && self.source != DeadzoneSource::Off;
        let v = if round { radial(v, &|d| curve(d, self.bend)) } else { v.map(|a| curve(a.abs(), self.bend).copysign(a)) };
        let mut v = if shape == Shape::Circle {
            radial(v, &|d| remap(d, inner, outer))
        } else {
            v.map(|a| remap(a.abs(), inner, outer).copysign(a))
        };
        if shape == Shape::Square {
            v = [0, 1].map(|i| (v[i] * square_stretch(pointed[i], pointed[1 - i])).clamp(-1.0, 1.0));
        }
        std::array::from_fn(|i| {
            let out = if self.axes[i] { (v[i] * self.scale[i]).clamp(-1.0, 1.0) } else { 0.0 };
            if out.abs() > 0.001 { (self.minimum[i] + out.abs() * (1.0 - self.minimum[i])).copysign(out) } else { out }
        })
    }

    pub fn trigger(&self, value: f32, preference: f32) -> f32 {
        let (inner, outer) = self.radii(preference);
        remap(value.clamp(0.0, 1.0).powf(self.power), inner, outer)
    }

    /// The stick response of a Steam group, for readers that only want the analog part.
    pub fn of_group(group: &Obj) -> Self {
        Self::from_settings(&Settings::of(group))
    }

    /// Whether the group leaves the deadzone to the controller's own calibration.
    pub fn uses_preference(&self) -> bool {
        self.source == DeadzoneSource::Preference
    }
}

// ------------------------------------------------------------------ names

macro_rules! names {
    ($name:ident { $($id:ident => $first:literal $(| $more:literal)*),+ $(,)? } $($numbered:ident => $prefix:literal)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        enum $name { $($id,)+ $($numbered(u8))? }
        impl $name {
            fn parse(text: &str) -> Option<Self> {
                let text = text.to_ascii_lowercase();
                $(if let Some(number) = text.strip_prefix($prefix) {
                    return number.parse().ok().map(Self::$numbered);
                })?
                match text.as_str() { $($first $(| $more)* => Some(Self::$id),)+ _ => None }
            }
        }
    };
}

names!(Source {
    Diamond => "button_diamond",
    Dpad => "dpad",
    Switch => "switch" | "switches",
    LeftStick => "joystick" | "left_joystick",
    RightStick => "right_joystick",
    LeftTrigger => "left_trigger",
    RightTrigger => "right_trigger",
    LeftPad => "left_trackpad",
    RightPad => "right_trackpad",
    CenterPad => "center_trackpad",
    Gyro => "gyro",
});

names!(Input {
    A => "button_a",
    B => "button_b",
    X => "button_x",
    Y => "button_y",
    North => "dpad_north",
    South => "dpad_south",
    East => "dpad_east",
    West => "dpad_west",
    Click => "click",
    Edge => "edge",
    Touch => "touch",
    LeftBumper => "left_bumper",
    RightBumper => "right_bumper",
    Start => "button_escape",
    Back => "button_menu",
    BackLeft => "button_back_left",
    BackRight => "button_back_right",
    BackLeft2 => "button_back_left2",
    BackRight2 => "button_back_right2",
    BackLeftUpper => "button_back_left_upper",
    BackRightUpper => "button_back_right_upper",
    Capture => "button_capture",
    Clockwise => "scroll_clockwise",
    CounterClockwise => "scroll_counterclockwise",
    Item0 => "scroll_wheel_list_0",
    Item1 => "scroll_wheel_list_1",
    Item2 => "scroll_wheel_list_2",
    Item3 => "scroll_wheel_list_3",
    Item4 => "scroll_wheel_list_4",
    Item5 => "scroll_wheel_list_5",
    Item6 => "scroll_wheel_list_6",
    Item7 => "scroll_wheel_list_7",
    Item8 => "scroll_wheel_list_8",
    Item9 => "scroll_wheel_list_9",
} Entry => "touch_menu_button_");

/// The items a scroll wheel can step through.
const LIST: [Input; 10] = [
    Input::Item0, Input::Item1, Input::Item2, Input::Item3, Input::Item4,
    Input::Item5, Input::Item6, Input::Item7, Input::Item8, Input::Item9,
];

impl Source {
    fn label(self) -> &'static str {
        match self {
            Self::Diamond => "the face buttons",
            Self::Dpad => "the d-pad",
            Self::Switch => "the menu buttons and bumpers",
            Self::LeftStick => "the left stick",
            Self::RightStick => "the right stick",
            Self::LeftTrigger => "the left trigger",
            Self::RightTrigger => "the right trigger",
            Self::LeftPad => "the left trackpad",
            Self::RightPad => "the right trackpad",
            Self::CenterPad => "the trackpad",
            Self::Gyro => "the gyro",
        }
    }

    fn trigger_side(self) -> Option<usize> {
        match self {
            Self::LeftTrigger => Some(0),
            Self::RightTrigger => Some(1),
            _ => None,
        }
    }

    fn is_pad(self) -> bool {
        matches!(self, Self::LeftPad | Self::RightPad | Self::CenterPad)
    }

    fn is_stick(self) -> bool {
        matches!(self, Self::LeftStick | Self::RightStick)
    }
}

/// Buttons that exist whatever the layout makes of them. Their presses are
/// followed at all times, so one that was already held when the layout changed
/// isn't taken for a new press.
const BUTTONS: &[(Source, Input)] = &[
    (Source::Diamond, Input::A), (Source::Diamond, Input::B), (Source::Diamond, Input::X), (Source::Diamond, Input::Y),
    (Source::Dpad, Input::North), (Source::Dpad, Input::South), (Source::Dpad, Input::East), (Source::Dpad, Input::West),
    (Source::Switch, Input::LeftBumper), (Source::Switch, Input::RightBumper), (Source::Switch, Input::Start), (Source::Switch, Input::Back),
    (Source::Switch, Input::BackLeft), (Source::Switch, Input::BackRight), (Source::Switch, Input::BackLeft2), (Source::Switch, Input::BackRight2),
    (Source::Switch, Input::Capture),
    (Source::LeftStick, Input::Click), (Source::RightStick, Input::Click),
    (Source::LeftTrigger, Input::Click), (Source::RightTrigger, Input::Click),
    (Source::LeftPad, Input::Click), (Source::RightPad, Input::Click), (Source::CenterPad, Input::Click),
    (Source::LeftPad, Input::Touch), (Source::RightPad, Input::Touch), (Source::CenterPad, Input::Touch),
];

#[derive(Debug, Clone, Default, PartialEq)]
struct Settings(Vec<(String, String)>);

impl Settings {
    fn of(node: &Obj) -> Self {
        Self(node.obj("settings").into_iter().flat_map(Obj::iter)
            .filter_map(|(k, v)| Some((k.to_ascii_lowercase(), v.as_str()?.to_string()))).collect())
    }

    fn text(&self, key: &str) -> Option<&str> {
        self.0.iter().rev().find(|(k, _)| k == key).map(|(_, v)| v.trim())
    }

    fn number(&self, key: &str) -> Option<f32> {
        self.text(key)?.parse().ok().filter(|v: &f32| v.is_finite())
    }

    fn millis(&self, key: &str) -> Option<Duration> {
        self.number(key).map(|v| Duration::from_millis(v.clamp(0.0, 10_000.0) as u64))
    }

    fn flag(&self, key: &str) -> bool {
        self.number(key).is_some_and(|v| v != 0.0)
    }

    /// This group's settings over those of the group below it.
    fn over(&self, below: &Self) -> Self {
        Self(below.0.iter().chain(&self.0).cloned().collect())
    }
}

/// Buttons named by `gyro_ratchet_button_mask`, for gyro activation and chords.
fn mask_pressed(mask: u64, all: bool, pad: &PadInput) -> bool {
    let touch = |source| pad.touch_on(source).is_some_and(|t| t.down);
    let button = |control: Control| pad.buttons & control.button() != 0;
    let bit = |bit: u32| match bit {
        0 => pad.triggers[1] >= TRIGGER_FULL_PULL,
        1 => pad.triggers[0] >= TRIGGER_FULL_PULL,
        2 => button(Control::RB),
        3 => button(Control::LB),
        4 => button(Control::Y),
        5 => button(Control::B),
        6 => button(Control::X),
        7 => button(Control::A),
        8 => button(Control::Up),
        9 => button(Control::Right),
        10 => button(Control::Left),
        11 => button(Control::Down),
        12 => button(Control::Back),
        14 => button(Control::Start),
        15 => pad.paddles & 8 != 0,
        16 => pad.paddles & 4 != 0,
        17 => pad.pressed(Source::LeftPad, Input::Click),
        18 => pad.pressed(Source::RightPad, Input::Click),
        19 => touch(Source::LeftPad),
        20 => touch(Source::RightPad),
        22 => button(Control::L3),
        24 => pad.triggers[1] >= TRIGGER_SOFT_PULL,
        25 => pad.triggers[0] >= TRIGGER_SOFT_PULL,
        26 => button(Control::R3),
        41 => pad.paddles & 2 != 0,
        42 => pad.paddles & 1 != 0,
        _ => false,
    };
    let mut wanted = (0..64).filter(|b| mask >> b & 1 != 0).peekable();
    if wanted.peek().is_none() {
        return false;
    }
    if all { wanted.all(bit) } else { wanted.any(bit) }
}

impl PadInput {
    fn touch_on(&self, source: Source) -> Option<Touch> {
        let [first, second] = self.touch;
        match (source, self.two_trackpads) {
            (Source::LeftPad, true) => Some(first),
            (Source::RightPad, true) => Some(second),
            (Source::CenterPad, false) => Some(first),
            // One wide pad also counts as two halves.
            (Source::LeftPad | Source::RightPad, false) => {
                let here = first.down && (first.x < 0.5) == (source == Source::LeftPad);
                let x = if source == Source::LeftPad { first.x * 2.0 } else { first.x * 2.0 - 1.0 };
                Some(if here { Touch { x, ..first } } else { Touch::default() })
            }
            _ => None,
        }
    }

    /// The source as a direction, +Y up.
    fn vector(&self, source: Source) -> [f32; 2] {
        match source {
            Source::LeftStick => self.left,
            Source::RightStick => self.right,
            Source::Dpad => {
                let bit = |control: Control| f32::from(u8::from(self.buttons & control.button() != 0));
                let v = [bit(Control::Right) - bit(Control::Left), bit(Control::Up) - bit(Control::Down)];
                let length = v[0].hypot(v[1]).max(1.0);
                v.map(|a| a / length)
            }
            _ if source.is_pad() => self.touch_on(source).filter(|t| t.down)
                .map_or([0.0; 2], |t| [t.x * 2.0 - 1.0, 1.0 - t.y * 2.0]),
            _ => [0.0; 2],
        }
    }

    /// Buttons that need no interpretation by the layout.
    fn pressed(&self, source: Source, input: Input) -> bool {
        use Input as I;
        let button = |control: Control| self.buttons & control.button() != 0;
        match (source, input) {
            (Source::Diamond, I::A) => button(Control::A),
            (Source::Diamond, I::B) => button(Control::B),
            (Source::Diamond, I::X) => button(Control::X),
            (Source::Diamond, I::Y) => button(Control::Y),
            (Source::Dpad, I::North) => button(Control::Up),
            (Source::Dpad, I::South) => button(Control::Down),
            (Source::Dpad, I::East) => button(Control::Right),
            (Source::Dpad, I::West) => button(Control::Left),
            (Source::Switch, I::LeftBumper) => button(Control::LB),
            (Source::Switch, I::RightBumper) => button(Control::RB),
            (Source::Switch, I::Start) => button(Control::Start),
            (Source::Switch, I::Back) => button(Control::Back),
            (Source::Switch, I::BackRight) => self.paddles & 1 != 0,
            (Source::Switch, I::BackLeft) => self.paddles & 2 != 0,
            (Source::Switch, I::BackRight2) => self.paddles & 4 != 0,
            (Source::Switch, I::BackLeft2) => self.paddles & 8 != 0,
            (Source::Switch, I::Capture) => self.capture,
            (Source::LeftStick, I::Click) => button(Control::L3),
            (Source::RightStick, I::Click) => button(Control::R3),
            (Source::LeftTrigger, I::Click) => self.triggers[0] >= TRIGGER_FULL_PULL,
            (Source::RightTrigger, I::Click) => self.triggers[1] >= TRIGGER_FULL_PULL,
            (_, I::Click) if source.is_pad() => self.touch_on(source).is_some_and(|t| t.click),
            (_, I::Touch) if source.is_pad() => self.touch_on(source).is_some_and(|t| t.down),
            _ => false,
        }
    }
}

// ------------------------------------------------------------------ compiled layout

#[derive(Debug, Clone, PartialEq)]
enum Action {
    Nothing,
    Button(u16),
    /// Full pull of the left (0) or right (1) trigger.
    Trigger(usize),
    Key(u16),
    Mouse(u8),
    Wheel(i8),
    System(System),
    ModeShift(Source, usize),
    HoldLayer(usize),
    AddLayer(usize),
    RemoveLayer(usize),
    ChangeSet(usize),
    NextSet,
    PreviousSet,
    /// Put the pointer somewhere. Going back afterwards needs to know where it
    /// was, which nothing outside the desktop can ask.
    MoveTo { at: [f32; 2], returns: bool },
    /// Move the mouse by a number of pixels.
    MoveBy([f32; 2]),
    /// Look all the way up or down by `dip` degrees, wait, then come back by `level`.
    CameraReset { dip: f32, pause: Duration, level: f32 },
    /// Turn the camera by so many degrees over a time.
    Spin { degrees: f32, time: Duration },
    /// Turn the camera to face the way `from` points, over a time.
    Face { from: Source, time: Duration },
    Light([u8; 3]),
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Press {
    Full,
    Start,
    Release,
    Long(Duration),
    Double(Duration),
    Chord { mask: u64, all: bool },
    /// Fires part of the way into an analog pull or push, at its own threshold.
    Soft(SoftPress),
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct SoftPress {
    threshold: f32,
    /// The same styles a trigger's soft pull has: `soft_press_sytle`, as Steam spells it.
    style: TriggerStyle,
    /// On below the threshold instead of above it.
    invert: bool,
}

#[derive(Debug, Clone, PartialEq)]
struct Activator<A = Action> {
    press: Press,
    actions: Vec<A>,
    interruptable: bool,
    toggle: bool,
    cycle: bool,
    repeat: Option<Duration>,
    delay_start: Duration,
    delay_end: Duration,
    /// How long a one-shot press holds its output.
    pulse: Duration,
}

impl Activator {
    fn plain(action: Action) -> Self {
        Self {
            press: Press::Full, actions: vec![action], interruptable: true, toggle: false, cycle: false,
            repeat: None, delay_start: Duration::ZERO, delay_end: Duration::ZERO, pulse: PULSE,
        }
    }
}

impl<A> Activator<A> {
    /// The activator called `name`, around the commands already read from it.
    fn new(name: &str, node: &Obj, actions: Vec<A>, unsupported: &mut BTreeSet<String>) -> Option<Self> {
        let settings = Settings::of(node);
        let delay_start = settings.millis("delay_start");
        let delay_end = settings.millis("delay_end");
        let press = match name.to_ascii_lowercase().as_str() {
            "full_press" => Press::Full,
            "soft_press" => Press::Soft(SoftPress {
                threshold: settings.number("activation_threshold").map_or(SOFT_PRESS_THRESHOLD, |v| v / FULL_SCALE),
                style: TriggerStyle::from_number(settings.number("soft_press_sytle")),
                invert: settings.flag("edge_binding_invert"),
            }),
            "start_press" => Press::Start,
            "release" | "release_press" => Press::Release,
            // Some layouts give the hold as the start delay.
            "long_press" => Press::Long(settings.millis("long_press_time").or(delay_start).unwrap_or(LONG_PRESS)),
            "double_press" => Press::Double(settings.millis("double_tap_time")
                .or_else(|| settings.millis("doubetap_max_duration")).unwrap_or(DOUBLE_PRESS)),
            "chord" => match settings.text("gyro_ratchet_button_mask").and_then(|m| m.parse().ok()).filter(|m| *m != 0) {
                Some(mask) => Press::Chord { mask, all: settings.flag("gyro_ratchet_button_requireany_or_all") },
                None => {
                    unsupported.insert("chord without a partner button".into());
                    return None;
                }
            },
            _ => {
                unsupported.insert(format!("activator \"{name}\""));
                return None;
            }
        };
        // A one-shot press holds for its end delay; the others let go that much later.
        let one_shot = matches!(press, Press::Start | Press::Release);
        let pulse = if one_shot { delay_end.filter(|d| !d.is_zero()).unwrap_or(PULSE) } else { PULSE };
        Some(Self {
            interruptable: settings.number("interruptable").map_or(press == Press::Full, |v| v != 0.0),
            toggle: settings.flag("toggle"),
            cycle: settings.flag("cycle"),
            repeat: settings.flag("hold_repeats")
                .then(|| settings.millis("repeat_rate").unwrap_or(REPEAT).max(PULSE)),
            // A long press's start delay is its hold, taken above.
            delay_start: delay_start.filter(|_| !matches!(press, Press::Long(_))).unwrap_or_default(),
            delay_end: delay_end.filter(|_| !one_shot).unwrap_or_default(),
            press,
            actions,
            pulse,
        })
    }

    /// Whether it does anything but follow the input.
    fn timed(&self) -> bool {
        self.press != Press::Full || !self.delay_start.is_zero() || !self.delay_end.is_zero()
            || self.toggle || self.cycle || self.repeat.is_some()
    }
}

type Binding = Vec<Activator>;

// ------------------------------------------------------------------ presses on their own

/// One digital input's activators apart from the engine, timed as the engine
/// times them, for a reader with commands of its own: steamclient answers a
/// game's actions and remaps its pad buttons with this.
#[derive(Debug)]
pub struct Presses<T>(Vec<Activator<T>>);

/// What one controller's input remembers for [`Presses`].
#[derive(Debug, Clone, Default)]
pub struct PressState {
    binding: BindingState,
    /// Where this state's clock starts.
    origin: Option<std::time::Instant>,
}

impl<T> Presses<T> {
    /// The activators of a layout's input whose commands `select` takes.
    pub fn of(input: &Obj, mut select: impl FnMut(Output) -> Option<T>) -> Self {
        let mut unsupported = BTreeSet::new();
        Self(input.obj("activators").into_iter().flat_map(Obj::iter).filter_map(|(name, raw)| {
            let node = raw.as_obj()?;
            let actions: Vec<T> = crate::controller::activator_commands(node)
                .filter_map(Output::parse).filter_map(&mut select).collect();
            if actions.is_empty() {
                return None;
            }
            Activator::new(name, node, actions, &mut unsupported)
        }).collect())
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Whether it does anything but follow the input.
    pub fn timed(&self) -> bool {
        self.0.iter().any(Activator::timed)
    }

    pub fn commands(&self) -> impl Iterator<Item = &T> {
        self.0.iter().flat_map(|activator| &activator.actions)
    }

    /// Advance to `now` with the input `down` or not, and give each command that is on.
    pub fn step(&self, state: &mut PressState, down: bool, now: std::time::Instant, mut on: impl FnMut(&T)) {
        let since = now.saturating_duration_since(*state.origin.get_or_insert(now));
        state.binding.step(&self.0, down, None, since, &PadInput::default(), |action, _| on(action));
    }
}

#[derive(Debug)]
struct Group {
    mode: String,
    settings: Settings,
    inputs: Vec<(Input, usize)>,
}

#[derive(Debug, Default)]
struct Preset {
    layer: bool,
    sources: Vec<(Source, usize)>,
}

/// Where the analog part of a source goes.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Analog {
    None,
    /// To the left (0) or right (1) stick.
    Stick(Response, usize),
    /// Pixels a second at full deflection, and what the deflection is raised to.
    StickMouse(Response, f32, f32),
    Trigger(Response, Option<usize>),
    PadMouse([f32; 2]),
    GyroMouse([f32; 2]),
    GyroStick([f32; 2], usize),
    Flick(FlickStick),
    /// A trackpad that steers a stick by how fast the finger moves.
    PadStick(Response, usize),
    /// Holds the pointer where the stick or finger is within part of the screen.
    Region(Region),
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Region {
    center: [f32; 2],
    /// Across and down, as shares of the screen.
    radius: [f32; 2],
    response: Response,
}

impl Region {
    fn from_settings(settings: &Settings) -> Self {
        let percent = |key, default: f32| settings.number(key).unwrap_or(default).clamp(0.0, 1000.0) / 100.0;
        let radius = REGION_RADIUS * percent("scale", REGION_SIZE);
        let sign = |key| if settings.flag(key) { -1.0 } else { 1.0 };
        let mut response = Response::from_settings(settings);
        // The sizes belong to the region; the response only flips.
        response.scale = [sign("invert_x"), sign("invert_y")];
        Self {
            // Steam counts the height from the bottom of the screen.
            center: [percent("position_x", 50.0).min(1.0), 1.0 - percent("position_y", 50.0).min(1.0)],
            radius: [
                radius / SCREEN_ASPECT * percent("sensitivity_horiz_scale", 100.0),
                radius * percent("sensitivity_vert_scale", 100.0),
            ],
            response,
        }
    }

    fn at(&self, [x, y]: [f32; 2]) -> [f32; 2] {
        let way = [x, -y];
        std::array::from_fn(|i| (self.center[i] + way[i] * self.radius[i]).clamp(0.0, 1.0))
    }
}

/// A layout ready to run.
#[derive(Debug)]
pub struct Layout {
    groups: Vec<Group>,
    bindings: Vec<Binding>,
    /// What an on-screen menu calls each of them.
    labels: Vec<String>,
    presets: Vec<Preset>,
    start: usize,
    /// Water's own per-control bindings, on top of every action set.
    digital_overrides: Vec<(Source, Input, usize)>,
    analog_overrides: Vec<(Source, Analog)>,
    /// Stick directions that an override took away from the stick.
    cut: Vec<(Source, Input)>,
    unsupported: BTreeSet<String>,
    rumble: Option<bool>,
}

/// What a controller does without a layout: itself.
const GAMEPAD: &str = r#"
"controller_mappings" {
    "group" { "id" "0" "mode" "four_buttons" "inputs" {
        "button_a" { "activators" { "Full_Press" { "bindings" { "binding" "xinput_button A" } } } }
        "button_b" { "activators" { "Full_Press" { "bindings" { "binding" "xinput_button B" } } } }
        "button_x" { "activators" { "Full_Press" { "bindings" { "binding" "xinput_button X" } } } }
        "button_y" { "activators" { "Full_Press" { "bindings" { "binding" "xinput_button Y" } } } }
    } }
    "group" { "id" "1" "mode" "dpad" "inputs" {
        "dpad_north" { "activators" { "Full_Press" { "bindings" { "binding" "xinput_button DPAD_UP" } } } }
        "dpad_south" { "activators" { "Full_Press" { "bindings" { "binding" "xinput_button DPAD_DOWN" } } } }
        "dpad_east" { "activators" { "Full_Press" { "bindings" { "binding" "xinput_button DPAD_RIGHT" } } } }
        "dpad_west" { "activators" { "Full_Press" { "bindings" { "binding" "xinput_button DPAD_LEFT" } } } }
    } }
    "group" { "id" "2" "mode" "joystick_move" "inputs" { "click" { "activators" { "Full_Press" { "bindings" { "binding" "xinput_button JOYSTICK_LEFT" } } } } } }
    "group" { "id" "3" "mode" "joystick_move" "inputs" { "click" { "activators" { "Full_Press" { "bindings" { "binding" "xinput_button JOYSTICK_RIGHT" } } } } } }
    "group" { "id" "4" "mode" "trigger" "settings" { "deadzone_enable_type" "1" "adaptive_threshold" "0" } }
    "group" { "id" "5" "mode" "trigger" "settings" { "deadzone_enable_type" "1" "adaptive_threshold" "0" } }
    "group" { "id" "6" "mode" "switches" "inputs" {
        "button_escape" { "activators" { "Full_Press" { "bindings" { "binding" "xinput_button START" } } } }
        "button_menu" { "activators" { "Full_Press" { "bindings" { "binding" "xinput_button SELECT" } } } }
        "left_bumper" { "activators" { "Full_Press" { "bindings" { "binding" "xinput_button SHOULDER_LEFT" } } } }
        "right_bumper" { "activators" { "Full_Press" { "bindings" { "binding" "xinput_button SHOULDER_RIGHT" } } } }
    } }
    "preset" { "id" "0" "name" "Default" "group_source_bindings" {
        "0" "button_diamond active" "1" "dpad active" "2" "joystick active" "3" "right_joystick active"
        "4" "left_trigger active" "5" "right_trigger active" "6" "switch active"
    } }
}"#;

fn blocks<'a>(node: &'a Obj, name: &'a str) -> impl Iterator<Item = &'a Obj> {
    node.iter().filter(move |(k, _)| k.eq_ignore_ascii_case(name)).filter_map(|(_, v)| v.as_obj())
}

/// References to action sets and layers, gathered before the bindings are read.
struct References<'a> {
    groups: HashMap<&'a str, usize>,
    /// Which presets are layers, in the order commands count them.
    layers: Vec<bool>,
    upper_paddles: bool,
}

impl References<'_> {
    fn input(&self, name: &str) -> Option<Input> {
        Some(match Input::parse(name)? {
            // Layouts that tell upper and lower paddles apart call the lower ones plain "back".
            Input::BackLeftUpper => Input::BackLeft,
            Input::BackRightUpper => Input::BackRight,
            Input::BackLeft if self.upper_paddles => Input::BackLeft2,
            Input::BackRight if self.upper_paddles => Input::BackRight2,
            other => other,
        })
    }

    fn action(&self, command: &str) -> Result<Action, String> {
        let raw = command.split(',').next().unwrap_or_default().trim();
        let mut words = raw.split_whitespace();
        let verb = words.next().unwrap_or_default().to_ascii_lowercase();
        let first = words.next().unwrap_or_default().to_ascii_lowercase();
        let second = words.next().unwrap_or_default();
        let unsupported = || format!("command \"{raw}\"");
        match verb.as_str() {
            "mode_shift" => {
                let source = Source::parse(&first).ok_or_else(unsupported)?;
                let group = self.groups.get(second).copied().ok_or_else(unsupported)?;
                Ok(Action::ModeShift(source, group))
            }
            "controller_action" => {
                // Sets and layers are counted together, from 1.
                let number: usize = second.parse().unwrap_or(0);
                let target = |layer: bool| number.checked_sub(1)
                    .filter(|&i| self.layers.get(i) == Some(&layer)).ok_or_else(unsupported);
                match first.as_str() {
                    "empty_binding" | "empty_sub_command" => Ok(Action::Nothing),
                    "screenshot" => Ok(Action::System(System::Screenshot)),
                    "show_keyboard" => Ok(Action::System(System::Keyboard)),
                    "quit_application" => Ok(Action::System(System::QuitGame)),
                    "toggle_rumble" => Ok(Action::System(System::ToggleRumble)),
                    // The input it points with, then the turn's length. A third word
                    // would keep the last direction while the input rests.
                    "turn_to_face_direction" => {
                        let from = Source::parse(second).ok_or_else(unsupported)?;
                        let ms = words.next().and_then(|ms| ms.parse().ok()).unwrap_or(FACE_TIME);
                        Ok(Action::Face { from, time: millis(ms) })
                    }
                    _ if let Some(action) = argument_action(&first, raw) => Ok(action),
                    "change_preset" if number == CHANGE_PRESET_NEXT => Ok(Action::NextSet),
                    "change_preset" if number == CHANGE_PRESET_PREVIOUS => Ok(Action::PreviousSet),
                    "change_preset" => target(false).map(Action::ChangeSet),
                    "add_layer" => target(true).map(Action::AddLayer),
                    "hold_layer" => target(true).map(Action::HoldLayer),
                    "remove_layer" => target(true).map(Action::RemoveLayer),
                    _ => Err(unsupported()),
                }
            }
            _ => match Output::parse(command) {
                Some(output) => digital_action(&output).ok_or_else(unsupported),
                None => Err(unsupported()),
            },
        }
    }

    fn activator(&self, name: &str, node: &Obj, unsupported: &mut BTreeSet<String>) -> Option<Activator> {
        let mut actions = Vec::new();
        for command in blocks(node, "bindings").flat_map(Obj::iter)
            .filter(|(k, _)| k.eq_ignore_ascii_case("binding")).filter_map(|(_, v)| v.as_str())
            .filter(|c| !c.trim().is_empty())
        {
            match self.action(command) {
                Ok(action) => {
                    if matches!(action, Action::MoveTo { returns: true, .. }) {
                        unsupported.insert("returning the cursor after moving it".into());
                    }
                    if matches!(action, Action::Face { .. }) && keeps_direction(command) {
                        unsupported.insert("keeping the last direction while the input rests".into());
                    }
                    actions.push(action);
                }
                Err(what) => { unsupported.insert(what); }
            }
        }
        (!actions.is_empty()).then(|| Activator::new(name, node, actions, unsupported)).flatten()
    }
}

/// The name the player gave an input's first command, or else the command's own words.
fn label(input: &Obj) -> String {
    let commands = input.obj("activators").into_iter().flat_map(Obj::iter)
        .filter_map(|(_, a)| a.as_obj())
        .flat_map(|a| blocks(a, "bindings").flat_map(Obj::iter))
        .filter_map(|(_, v)| v.as_str());
    let mut fallback = String::new();
    for command in commands {
        let mut fields = command.split(',');
        let words = fields.next().unwrap_or_default().trim();
        if let Some(name) = fields.next().map(str::trim).filter(|name| !name.is_empty()) {
            return name.to_string();
        }
        if fallback.is_empty() {
            fallback = words.split_once(' ').map_or(words, |(_, rest)| rest).replace('_', " ");
        }
    }
    fallback
}

/// Whether `controller_action turn_to_face_direction <input> <ms> <1>` asks to
/// keep the last direction.
fn keeps_direction(command: &str) -> bool {
    let words = command.split(',').next().unwrap_or_default();
    words.split_whitespace().nth(4).is_some_and(|word| word != "0")
}

fn millis(ms: f32) -> Duration {
    Duration::from_millis(ms.max(0.0) as u64).min(LONGEST_TURN)
}

/// Commands that come with numbers: `controller_action <name> <numbers...>`.
fn argument_action(name: &str, raw: &str) -> Option<Action> {
    let numbers: Vec<f32> = raw.split_whitespace().skip(2).map_while(|word| word.parse().ok()).collect();
    Some(match (name, numbers.as_slice()) {
        // Across and down as parts of 32767, then whether to go back.
        ("mouse_position", &[x, y, ref rest @ ..]) => Action::MoveTo {
            at: [x, y].map(|v| (v / FULL_SCALE).clamp(0.0, 1.0)),
            returns: rest.first().is_some_and(|r| *r != 0.0),
        },
        ("mouse_delta", &[x, y, ..]) => Action::MoveBy([x, y]),
        // Down angle, how long to stay there, back angle.
        ("camera_reset", &[dip, stay, level, ..]) => Action::CameraReset { dip, pause: millis(CAMERA_PAUSE_MS * stay.max(0.0).sqrt()), level },
        // The angle and the time it takes.
        ("dots_per_360_calibration_spin", &[degrees, ms, ..]) => Action::Spin { degrees, time: millis(ms) },
        // Red, green, blue, brightness, saturation and which kind of colour.
        ("set_led", &[red, green, blue, brightness, saturation, kind]) if kind != 0.0 => {
            let share = |v: f32| (v / 100.0).clamp(0.0, 1.0);
            let top = red.max(green).max(blue);
            Action::Light([red, green, blue].map(|c| {
                ((top - (top - c) * share(saturation)) * share(brightness)).clamp(0.0, 255.0) as u8
            }))
        }
        _ => return None,
    })
}

fn digital_action(output: &Output) -> Option<Action> {
    Some(match output {
        Output::Unassigned => Action::Nothing,
        Output::Pad(Control::LT) => Action::Trigger(0),
        Output::Pad(Control::RT) => Action::Trigger(1),
        Output::Pad(control) if control.button() != 0 => Action::Button(control.button()),
        Output::Key(key) => Action::Key(*key),
        Output::MouseButton(button) => Action::Mouse(*button),
        Output::Wheel(notches) => Action::Wheel(*notches),
        Output::Pad(_) | Output::MouseMove | Output::Native(..) => return None,
    })
}

impl Layout {
    /// The controller as it is, with the controller's own deadzones.
    pub fn gamepad() -> Self {
        Self::compile(&LayoutDocument::parse(GAMEPAD).expect("built-in layout"))
    }

    /// Read a layout. A document with nothing but Water's own bindings gets
    /// them on top of a plain gamepad.
    pub fn compile(doc: &LayoutDocument) -> Self {
        let base = LayoutDocument::parse(GAMEPAD).expect("built-in layout");
        let has_presets = blocks(doc.mappings(), "preset").next().is_some();
        let mut layout = Self::read(if has_presets { doc.mappings() } else { base.mappings() });
        for (control, output) in doc.overrides() {
            layout.set_override(control, &output);
        }
        layout.rumble = editor::rumble(doc);
        layout
    }

    /// Vibration for this layout, where it says.
    pub fn rumble(&self) -> Option<bool> {
        self.rumble
    }

    fn read(m: &Obj) -> Self {
        let mut preset_nodes: Vec<&Obj> = blocks(m, "preset").collect();
        let id = |p: &&Obj| p.str("id").and_then(|id| id.parse::<u32>().ok()).unwrap_or(u32::MAX);
        preset_nodes.sort_by_key(id);
        let layer_names = m.obj("action_layers");
        let group_nodes: Vec<&Obj> = blocks(m, "group").collect();
        let references = References {
            groups: group_nodes.iter().enumerate().filter_map(|(i, g)| Some((g.str("id")?, i))).collect(),
            layers: preset_nodes.iter().map(|p| p.str("name").is_some_and(|n| layer_names.is_some_and(|l| l.get(n).is_some()))).collect(),
            upper_paddles: group_nodes.iter().filter_map(|g| g.obj("inputs")).flat_map(Obj::iter)
                .any(|(name, _)| matches!(Input::parse(name), Some(Input::BackLeftUpper | Input::BackRightUpper))),
        };
        let presets: Vec<Preset> = preset_nodes.iter().zip(&references.layers).map(|(node, &layer)| Preset {
            layer,
            sources: node.obj("group_source_bindings").into_iter().flat_map(Obj::iter).filter_map(|(id, state)| {
                let mut words = state.as_str()?.split_whitespace();
                let source = Source::parse(words.next()?)?;
                let active = words.next()?.eq_ignore_ascii_case("active");
                // Mode shift groups wait for their button.
                (active && words.next().is_none()).then_some((source, *references.groups.get(id)?))
            }).collect(),
        }).collect();
        let mut layout = Self {
            groups: Vec::new(), bindings: Vec::new(), labels: Vec::new(), start: presets.iter().position(|p| !p.layer).unwrap_or(0), presets,
            digital_overrides: Vec::new(), analog_overrides: Vec::new(), cut: Vec::new(), unsupported: BTreeSet::new(), rumble: None,
        };

        let mut skipped = Vec::new();
        for node in &group_nodes {
            let mut lost = BTreeSet::new();
            let mut inputs = Vec::new();
            for (name, raw) in node.obj("inputs").into_iter().flat_map(Obj::iter) {
                let Some(raw) = raw.as_obj() else { continue };
                let activators: Binding = raw.obj("activators").into_iter().flat_map(Obj::iter)
                    .filter_map(|(kind, a)| references.activator(kind, a.as_obj()?, &mut lost)).collect();
                if activators.is_empty() {
                    continue;
                }
                let Some(input) = references.input(name) else {
                    lost.insert(format!("input \"{name}\""));
                    continue;
                };
                inputs.push((input, layout.bindings.len()));
                layout.bindings.push(activators);
                layout.labels.push(label(raw));
            }
            // Turbo can also be switched on for a whole group.
            let settings = Settings::of(node);
            if settings.flag("hold_repeats") {
                // (Valve's spelling.)
                let interval = settings.millis("hold_repeat_inverval").unwrap_or(REPEAT).max(PULSE);
                for &(_, binding) in &inputs {
                    for activator in layout.bindings[binding].iter_mut().filter(|a| a.press == Press::Full) {
                        activator.repeat.get_or_insert(interval);
                    }
                }
            }
            skipped.push(lost);
            layout.groups.push(Group {
                mode: node.str("mode").unwrap_or_default().to_ascii_lowercase(),
                settings,
                inputs,
            });
        }
        let uses = layout.uses();
        // Only what the layout can reach is worth a warning.
        for &(source, group) in &uses {
            layout.unsupported.append(&mut skipped[group]);
            if let Some(what) = layout.unsupported_mode(source, group) {
                layout.unsupported.insert(what);
            }
        }
        // Steam fills an analog trigger to the end on a full pull. Where the
        // same pull already drives that trigger, pressing it as well would
        // only cut off its last tenth.
        let own_pull: Vec<(usize, usize)> = uses.iter()
            .filter_map(|&(source, group)| {
                let Analog::Trigger(_, Some(target)) = layout.analog(source, group, &layout.groups[group].settings) else { return None };
                let click = layout.groups[group].inputs.iter().find(|(input, _)| *input == Input::Click)?.1;
                Some((click, target))
            }).collect();
        for (binding, target) in own_pull {
            for activator in &mut layout.bindings[binding] {
                for action in &mut activator.actions {
                    if *action == Action::Trigger(target) {
                        *action = Action::Nothing;
                    }
                }
            }
        }
        layout
    }

    /// Features of the layout that Water can't reproduce, for the log and the settings page.
    pub fn unsupported(&self) -> impl Iterator<Item = &str> {
        self.unsupported.iter().map(String::as_str)
    }

    /// Whether any part of the layout needs a keyboard or mouse.
    pub fn uses_keyboard_or_mouse(&self) -> bool {
        self.bindings.iter().flatten().flat_map(|a| &a.actions)
            .any(|a| matches!(a, Action::Key(_) | Action::Mouse(_) | Action::Wheel(_) | Action::System(System::Keyboard)
                | Action::MoveTo { .. } | Action::MoveBy(_) | Action::CameraReset { .. } | Action::Spin { .. }
                | Action::Face { .. }))
            || self.analog_overrides.iter().any(|(_, a)| a.moves_mouse())
            || self.uses().iter().any(|&(source, group)| self.analog(source, group, &self.groups[group].settings).moves_mouse())
    }

    /// Whether it puts the pointer at places on the screen, which takes a device of its own.
    pub fn uses_pointer_position(&self) -> bool {
        self.bindings.iter().flatten().flat_map(|a| &a.actions).any(|a| matches!(a, Action::MoveTo { .. }))
            || self.uses().iter().any(|&(source, group)| {
                matches!(self.analog(source, group, &self.groups[group].settings), Analog::Region(_))
            })
    }

    /// Every group the layout can put on a source: from its sets and layers, then through mode shifts.
    fn uses(&self) -> BTreeSet<(Source, usize)> {
        let mut found = BTreeSet::new();
        let mut open: Vec<(Source, usize)> = self.presets.iter().flat_map(|p| p.sources.iter().copied()).collect();
        while let Some(entry) = open.pop() {
            if found.insert(entry) {
                let actions = self.groups[entry.1].inputs.iter().flat_map(|(_, b)| &self.bindings[*b]).flat_map(|a| &a.actions);
                open.extend(actions.filter_map(|a| match a { Action::ModeShift(source, group) => Some((*source, *group)), _ => None }));
            }
        }
        found
    }

    fn set_override(&mut self, control: Control, output: &Output) {
        let (source, input) = control.steam();
        let Some(source) = Source::parse(source) else { return };
        let response = Response::from_settings(&Settings::default());
        let stick = |target: &Control| usize::from(*target == Control::RightStick);
        let analog = match (source, input, output) {
            (_, "", Output::Pad(target @ (Control::LeftStick | Control::RightStick))) if source == Source::Gyro => {
                Some(Analog::GyroStick([1.0; 2], stick(target)))
            }
            (_, "", Output::MouseMove) if source == Source::Gyro => Some(Analog::GyroMouse([1.0; 2])),
            (_, "", Output::Pad(target @ (Control::LeftStick | Control::RightStick))) => Some(Analog::Stick(response, stick(target))),
            (_, "", Output::MouseMove) => Some(Analog::StickMouse(response, STICK_MOUSE_SPEED, 1.0)),
            (_, "", _) => Some(Analog::None),
            _ if source.trigger_side().is_some() => {
                let response = Response { source: DeadzoneSource::Preference, ..response };
                let target = match output {
                    Output::Pad(Control::LT) => Some(0),
                    Output::Pad(Control::RT) => Some(1),
                    _ => None,
                };
                Some(Analog::Trigger(response, target))
            }
            _ => None,
        };
        if let Some(analog) = analog {
            self.analog_overrides.push((source, analog));
            if input.is_empty() || matches!(analog, Analog::Trigger(_, Some(_))) {
                // The soft pull may no longer do what the layout bound to it.
                if !input.is_empty() {
                    self.bind_override(source, Input::Edge, Action::Nothing);
                    self.bind_override(source, Input::Click, Action::Nothing);
                }
                return;
            }
        }
        let Some(input) = Input::parse(input) else { return };
        let Some(action) = digital_action(output) else { return };
        if source.is_stick() && input != Input::Click {
            self.cut.push((source, input));
        }
        if source.trigger_side().is_some() {
            self.bind_override(source, Input::Click, Action::Nothing);
        }
        self.bind_override(source, input, action);
    }

    fn bind_override(&mut self, source: Source, input: Input, action: Action) {
        self.digital_overrides.push((source, input, self.bindings.len()));
        self.bindings.push(vec![Activator::plain(action)]);
        self.labels.push(String::new());
    }

    fn unsupported_mode(&self, source: Source, group: usize) -> Option<String> {
        let group = &self.groups[group];
        let mode = group.mode.as_str();
        let known = match mode {
            "" | "none" | "disabled" | "four_buttons" | "dpad" | "switches" | "single_button" | "buttons" => true,
            "trigger" => source.trigger_side().is_some(),
            "joystick_move" => source.is_stick() || source.is_pad() || source == Source::Dpad,
            "joystick_camera" | "mouse_joystick" => source.is_stick() || source.is_pad() || source == Source::Gyro,
            "joystick_mouse" => source.is_stick() || source == Source::Dpad,
            "scrollwheel" | "flickstick" => source.is_stick() || source.is_pad(),
            "2dscroll" => source.is_pad(),
            "radial_menu" | "touch_menu" | "hotbar" => source.is_stick() || source.is_pad() || source == Source::Dpad,
            "absolute_mouse" | "relative_mouse" => source.is_stick() || source.is_pad() || source == Source::Gyro,
            "gyro_to_mouse" | "gyro_to_joystick" => source == Source::Gyro,
            "mouse_region" => source.is_stick() || source.is_pad(),
            _ => false,
        };
        if known && mode == "mouse_region" && group.settings.flag("teleport_stop") {
            return Some("returning the cursor after a mouse region".into());
        }
        (!known).then(|| format!("mode \"{mode}\" on {}", source.label()))
    }

    fn analog(&self, source: Source, group: usize, settings: &Settings) -> Analog {
        let mode = self.groups[group].mode.as_str();
        let sensitivity = settings.number("sensitivity").unwrap_or(100.0).clamp(0.0, 2000.0) / 100.0;
        let vertical = settings.number("sensitivity_vert_scale").unwrap_or(100.0).clamp(0.0, 1000.0) / 100.0;
        let sign = |key| if settings.flag(key) { -1.0 } else { 1.0 };
        let speed = [sensitivity * sign("invert_x"), sensitivity * vertical * sign("invert_y")];
        let output = settings.text("output_joystick").map(|v| match v.to_ascii_lowercase().as_str() {
            "left" => 0,
            "right" => 1,
            v => v.parse::<i32>().unwrap_or(0),
        });
        let response = || Response::from_settings(settings);
        let own_side = usize::from(matches!(source, Source::RightStick | Source::RightPad));
        let mouse = || {
            let speed = settings.number("sensitivity")
                .map_or(LAYOUT_MOUSE_SPEED, |v| v.clamp(0.0, 2000.0) * MOUSE_SPEED_PER_SENSITIVITY);
            let power = if settings.number("curve_exponent").is_some() { 1.0 } else { LAYOUT_MOUSE_POWER };
            Analog::StickMouse(response(), speed, power)
        };
        match mode {
            "trigger" => match source.trigger_side() {
                Some(side) => Analog::Trigger(
                    Response::for_trigger(settings),
                    match settings.number("output_trigger") {
                        Some(1.0) => Some(0),
                        Some(2.0) => Some(1),
                        Some(_) => None,
                        None => Some(side),
                    },
                ),
                None => Analog::None,
            },
            "joystick_move" | "joystick_camera" | "mouse_joystick" | "gyro_to_joystick" if source == Source::Gyro => {
                Analog::GyroStick(speed, if output == Some(0) { 0 } else { 1 })
            }
            "joystick_move" | "joystick_camera" | "mouse_joystick" if source.is_stick() || source.is_pad() || source == Source::Dpad => {
                let default = if mode == "joystick_move" { own_side } else { 1 };
                let mut response = response();
                // The camera modes have a sensitivity of their own on top.
                if mode != "joystick_move" {
                    response.scale = response.scale.map(|v| v * sensitivity);
                }
                let side = output.map_or(default, |side| usize::from(side == 1));
                match output {
                    Some(2 | 3) if source.is_pad() => Analog::PadMouse(speed),
                    Some(2 | 3) => mouse(),
                    _ if source.is_pad() && mode != "joystick_move" => Analog::PadStick(response, side),
                    _ => Analog::Stick(response, side),
                }
            }
            "joystick_mouse" | "absolute_mouse" | "relative_mouse" if source.is_stick() || source == Source::Dpad => {
                mouse()
            }
            "absolute_mouse" | "relative_mouse" if source.is_pad() => Analog::PadMouse(speed),
            "absolute_mouse" | "relative_mouse" | "gyro_to_mouse" if source == Source::Gyro => Analog::GyroMouse(speed),
            "flickstick" if source.is_stick() || source.is_pad() => Analog::Flick(FlickStick::from_settings(settings)),
            "mouse_region" if source.is_stick() || source.is_pad() => Analog::Region(Region::from_settings(settings)),
            _ => Analog::None,
        }
    }
}

impl Analog {
    fn moves_mouse(self) -> bool {
        matches!(self, Self::StickMouse(..) | Self::PadMouse(_) | Self::GyroMouse(_) | Self::Flick(_) | Self::Region(_))
    }
}

// ------------------------------------------------------------------ trigger styles

/// How long after the soft pull point a pull has to reach the end to count as
/// the full pull alone, for hip fire aggressive, normal, relaxed and
/// exclusive. Measured.
const HIP_FIRE: [Duration; 4] =
    [Duration::from_millis(43), Duration::from_millis(76), Duration::from_millis(106), Duration::from_millis(65)];
/// How far a trigger has to turn around to let go or press again, as a hair
/// trigger and where the layout names no style. Measured.
const HAIR_TRAVEL: f32 = 0.13;
const UNNAMED_TRAVEL: f32 = 0.05;
/// Where a soft press fires when the layout doesn't say. Measured.
const SOFT_PRESS_THRESHOLD: f32 = 0.1;

/// What a trigger's two presses follow: `adaptive_threshold` in the layout.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
enum TriggerStyle {
    #[default]
    Simple,
    Hair { travel: f32 },
    HipFire { window: Duration, exclusive: bool },
}

impl TriggerStyle {
    fn from_number(style: Option<f32>) -> Self {
        match style.map(|v| v as i32) {
            Some(1) => Self::Hair { travel: HAIR_TRAVEL },
            Some(n @ 2..=5) => Self::HipFire { window: HIP_FIRE[(n - 2) as usize], exclusive: n == 5 },
            _ => Self::Simple,
        }
    }

    /// A trigger source's own style. Unnamed, Steam still lets go as the
    /// pull is eased, only sooner than the hair trigger does.
    fn of_trigger(style: Option<f32>) -> Self {
        style.map_or(Self::Hair { travel: UNNAMED_TRAVEL }, |style| Self::from_number(Some(style)))
    }
}

/// One trigger's soft and full pull.
#[derive(Debug, Clone, Copy, Default)]
struct Pull {
    soft: bool,
    /// Hip fire: when the soft pull point was passed, while it is still open which press this is.
    since: Option<Duration>,
    /// Hip fire: the end came first, so the soft pull stays quiet until the trigger is let go.
    skipped: bool,
    /// Hip fire: a pull let go again before it was decided still taps the soft pull.
    tap_until: Option<Duration>,
    /// Hair trigger, past the soft pull point: the furthest point since it last turned around.
    turn: Option<f32>,
}

impl Pull {
    fn step(&mut self, style: TriggerStyle, value: f32, threshold: f32, now: Duration) -> (bool, bool) {
        let full = value >= TRIGGER_FULL_PULL;
        // Don't flicker on the threshold. Hair trigger and hip fire let go well
        // below it, as measured.
        let release = match style {
            TriggerStyle::Simple => threshold - 0.02,
            _ => threshold * TRIGGER_RELEASE,
        };
        let held = self.soft || self.skipped || self.since.is_some() || self.turn.is_some();
        let past = value >= if held { release } else { threshold }.max(0.01);
        match style {
            TriggerStyle::Simple => self.soft = past,
            TriggerStyle::Hair { travel } => match self.turn {
                _ if !past => (self.soft, self.turn) = (false, None),
                None => (self.soft, self.turn) = (true, Some(value)),
                Some(turn) if self.soft && value <= turn - travel => (self.soft, self.turn) = (false, Some(value)),
                Some(turn) if !self.soft && value >= turn + travel => (self.soft, self.turn) = (true, Some(value)),
                Some(turn) => self.turn = Some(if self.soft { turn.max(value) } else { turn.min(value) }),
            },
            TriggerStyle::HipFire { window, exclusive } => {
                if !past {
                    if self.since.take().is_some() {
                        self.tap_until = Some(now + PULSE);
                    }
                    (self.soft, self.skipped) = (false, false);
                } else if full && !self.soft {
                    (self.skipped, self.since) = (true, None);
                } else if !self.soft && !self.skipped && now - *self.since.get_or_insert(now) >= window {
                    (self.soft, self.since) = (true, None);
                }
                self.tap_until = self.tap_until.filter(|end| now < *end);
                return (self.soft || self.tap_until.is_some(), full && !(exclusive && self.soft));
            }
        }
        (self.soft, full)
    }
}

// ------------------------------------------------------------------ flick stick

/// Flick stick where the layout names nothing else: mouse pixels for a full
/// turn, the front angle of "forward only" and the release dampening speed, as
/// Steam's screen shows them.
const FLICK_DOTS: f32 = 6545.0;
/// How long "turn camera to face direction" takes unless the command says, as
/// Steam's screen has it.
const FACE_TIME: f32 = 75.0;
const FRONT_ANGLE: f32 = 7.0;
const DAMPENING_SPEED: f32 = 2.5;
/// How long the speed of a stick coming back is measured over, so that a
/// jittering one isn't taken for a release, in seconds. An estimate.
const DAMPENING_WINDOW: f32 = 0.02;
/// Saved units in what Steam's screen shows as 1x of sweep sensitivity, a
/// degree of the front angle, a tightness of 100% and a stick travel a second
/// of the release dampening speed. Read off the sliders pushed to their ends.
const SWEEP_UNITS: f32 = 8.0;
const FRONT_ANGLE_UNITS: f32 = 4.0;
const TIGHTNESS_FULL: f32 = 80.0;
const DAMPENING_UNITS: f32 = 8.0;
/// How far out the stick starts a flick where the layout doesn't say. Measured.
const FLICK_START: f32 = 0.6;
/// A flick closes on its target exponentially. This is the time constant at
/// the lowest "tightness", in seconds; at the highest the flick is instant.
/// Steam's defaults for flick and sweep tightness follow. Measured.
const FLICK_SMOOTHING: f32 = 0.1;
const FLICK_TIGHTNESS: f32 = 0.8;
const SWEEP_TIGHTNESS: f32 = 0.7;
/// What is left of a flick or a smoothed sweep under this many degrees is turned at once.
const SETTLED: f32 = 0.1;
/// How fast a flick goes with the stick only just past where it starts, as a
/// share of its full rate at the outer deadzone.
const FLICK_SLOWEST: f32 = 0.5;
/// The time constant of sweeping at the lowest "sweep tightness", in seconds.
const SWEEP_SMOOTHING: f32 = 0.1;

/// A flick stick's settings.
#[derive(Debug, Clone, Copy, PartialEq)]
struct FlickStick {
    pixels_per_degree: f32,
    sweep: f32,
    start: f32,
    /// Where the flick reaches its full rate, if the layout says.
    full_rate: Option<f32>,
    /// The time constant of a flick, in seconds.
    time: f32,
    /// Flicks land on multiples of this many degrees; 0 leaves them alone.
    snap: f32,
    /// Pushed this close to straight ahead, in degrees to either side, there is no flick.
    forward: f32,
    /// How long sweeping is smoothed over, in seconds.
    smoothing: f32,
    /// Coming back this fast, in stick travel a second, the stick stops sweeping.
    dampening: Option<f32>,
    on_awake: bool,
    rotation: f32,
    /// Into mouse movement up and down instead of sideways.
    vertical: bool,
}

impl FlickStick {
    fn from_settings(settings: &Settings) -> Self {
        let sweep = settings.number("flickstick_sweep_sensitivity").unwrap_or(SWEEP_UNITS).clamp(0.0, 10.0 * SWEEP_UNITS) / SWEEP_UNITS;
        let sign = if settings.flag("invert_x") { -1.0 } else { 1.0 };
        let snap_mode = settings.number("flickstick_snap_mode").map_or(0, |v| v as i32);
        // Only "forward only" has a front angle. The angle is the whole wedge.
        let forward = match snap_mode {
            5 => settings.number("flickstick_forward_deadzone_angle").map_or(FRONT_ANGLE, |v| v / FRONT_ANGLE_UNITS) / 2.0,
            _ => 0.0,
        };
        let loose = |key, default: f32| 1.0 - settings.number(key).map_or(default, |v| v / TIGHTNESS_FULL).clamp(0.0, 1.0);
        Self {
            full_rate: settings.number("deadzone_outer_radius").map(|v| (v / FULL_SCALE).clamp(0.0, 1.0)),
            time: loose("flickstick_snap_tightness", FLICK_TIGHTNESS) * FLICK_SMOOTHING,
            snap: match snap_mode {
                1 => 180.0,
                2 => 90.0,
                3 => 60.0,
                4 => 45.0,
                _ => 0.0,
            },
            forward,
            smoothing: loose("flickstick_sweep_tightness", SWEEP_TIGHTNESS) * SWEEP_SMOOTHING,
            dampening: Some(settings.number("flickstick_depression_speed").map_or(DAMPENING_SPEED, |v| v / DAMPENING_UNITS))
                .filter(|v| *v > 0.0),
            pixels_per_degree: sign * settings.number("flickstick_rotation_sensitivity").unwrap_or(FLICK_DOTS) / 360.0,
            sweep,
            start: settings.number("deadzone_inner_radius").map_or(FLICK_START, |v| (v / FULL_SCALE).clamp(0.05, 1.0)),
            on_awake: settings.flag("flickstick_allow_flick_on_awake"),
            rotation: rotation(settings),
            vertical: settings.number("output_axis") == Some(0.0),
        }
    }
}

/// How far a layout turns a stick or pad, in degrees clockwise. Steam's screen
/// names the setting `rotation_2`; layouts save `rotation`.
fn rotation(settings: &Settings) -> f32 {
    settings.number("rotation").or_else(|| settings.number("rotation_2")).unwrap_or(0.0)
}

#[derive(Debug, Clone, Copy, Default)]
struct Flick {
    /// The stick has been at rest, so the next push is a new flick.
    rested: bool,
    /// Where it pointed last, while it is pushed out. Degrees clockwise from ahead.
    angle: Option<f32>,
    /// What is left of the flick, in degrees.
    left: f32,
    /// Sweeping still being smoothed out, in degrees.
    sweeping: f32,
    /// How far out the stick has lately been.
    radius: f32,
}

impl Flick {
    /// The degrees to turn in this step.
    fn step(&mut self, stick: &FlickStick, [x, y]: [f32; 2], seconds: f32) -> f32 {
        let wrap = |degrees: f32| (degrees + 180.0).rem_euclid(360.0) - 180.0;
        let radius = x.hypot(y);
        let out = radius >= if self.angle.is_some() { stick.start - 0.02 } else { stick.start };
        let angle = wrap(x.atan2(y).to_degrees() - stick.rotation);
        let lately = match self.angle {
            Some(_) => self.radius + (radius - self.radius) * (1.0 - (-seconds / DAMPENING_WINDOW).exp()),
            None => radius,
        };
        match (out, self.angle) {
            (true, Some(last)) => {
                let inward = if seconds > 0.0 { (self.radius - lately) / seconds } else { 0.0 };
                let kept = stick.dampening.map_or(1.0, |full| 1.0 - (inward / full).clamp(0.0, 1.0));
                self.sweeping += wrap(angle - last) * stick.sweep * kept;
            }
            (true, None) if (self.rested || stick.on_awake) && angle.abs() > stick.forward => {
                let target = if stick.snap > 0.0 { (angle / stick.snap).round() * stick.snap } else { angle };
                self.left = target;
            }
            _ => {}
        }
        self.angle = out.then_some(angle);
        self.radius = lately;
        self.rested |= !out;
        let rate = stick.full_rate.filter(|full| *full > stick.start).map_or(1.0, |full| {
            FLICK_SLOWEST + (1.0 - FLICK_SLOWEST) * ((radius - stick.start) / (full - stick.start)).clamp(0.0, 1.0)
        });
        let part = if stick.time > 0.0 { 1.0 - (-seconds * rate / stick.time).exp() } else { 1.0 };
        let flick = if self.left.abs() < SETTLED { self.left } else { self.left * part };
        self.left -= flick;
        let share = if stick.smoothing > 0.0 { 1.0 - (-seconds / stick.smoothing).exp() } else { 1.0 };
        let sweep = if self.sweeping.abs() < SETTLED { self.sweeping } else { self.sweeping * share };
        self.sweeping -= sweep;
        sweep + flick
    }
}

// ------------------------------------------------------------------ on-screen keyboard

const KEYBOARD_ROWS: [&str; 4] = ["1234567890", "qwertyuiop", "asdfghjkl;", "zxcvbnm,./"];
/// The bottom row, named for the client to translate.
pub const KEYBOARD_SPECIAL: [&str; 5] = ["Shift", "Space", "Backspace", "Enter", "Close"];

fn virtual_key(c: char) -> u16 {
    match c {
        ';' => 0xba,
        ',' => 0xbc,
        '.' => 0xbe,
        '/' => 0xbf,
        _ => c.to_ascii_uppercase() as u16,
    }
}

/// Typing with the controller while the game gets nothing.
#[derive(Debug, Default)]
struct Keyboard {
    row: usize,
    column: usize,
    shift: bool,
    /// The direction held, and when it moves again.
    moving: Option<([i8; 2], Duration)>,
    /// The key held down, and since when.
    typing: Option<(u16, Duration)>,
    before: u16,
}

impl Keyboard {
    fn new(pad: &PadInput) -> Self {
        // What opened it is still held, and is no key press.
        Self { row: 2, column: 4, before: pad.buttons, ..Default::default() }
    }

    /// Returns false once it has been closed.
    fn step(&mut self, pad: &PadInput, now: Duration, out: &mut PadOutput) -> bool {
        let pressed = |control: Control| pad.buttons & control.button() != 0 && self.before & control.button() == 0;
        let held = |control: Control| pad.buttons & control.button() != 0;
        let axis = |plus: Control, minus: Control, stick: f32| {
            i8::from(held(plus) || stick > 0.5) - i8::from(held(minus) || stick < -0.5)
        };
        let way = [axis(Control::Right, Control::Left, pad.left[0]), axis(Control::Down, Control::Up, -pad.left[1])];
        match self.moving {
            _ if way == [0, 0] => self.moving = None,
            Some((last, again)) if last == way && now < again => {}
            moving => {
                let repeating = moving.is_some_and(|(last, _)| last == way);
                self.moving = Some((way, now + Duration::from_millis(if repeating { 120 } else { 400 })));
                self.row = (self.row as isize + way[1] as isize).rem_euclid(5) as usize;
                // The bottom row's keys are two columns wide.
                let step = if self.row == 4 && way[1] == 0 { 2 } else { 1 };
                self.column = (self.column as isize + step * way[0] as isize).rem_euclid(10) as usize;
            }
        }
        let close = pressed(Control::B) || pressed(Control::A) && self.row == 4 && self.column / 2 == 4;
        if pressed(Control::A) && !close {
            if self.row < 4 {
                let c = KEYBOARD_ROWS[self.row].chars().nth(self.column).expect("ten to a row");
                self.typing = Some((virtual_key(c), now));
            } else if self.column / 2 == 0 {
                self.shift = !self.shift;
            } else {
                self.typing = Some(([0x20, 0x08, 0x0d][self.column / 2 - 1], now));
            }
        } else if pressed(Control::X) {
            self.typing = Some((0x08, now));
        } else if pressed(Control::Y) {
            self.typing = Some((0x20, now));
        }
        self.before = pad.buttons;
        if let Some((key, since)) = self.typing {
            let down = held(Control::A) || held(Control::X) || held(Control::Y) || now - since < PULSE;
            if down {
                // Shift has to be down before the key is.
                if self.shift {
                    out.keys.insert(0xa0);
                }
                if !self.shift || now - since >= Duration::from_millis(10) {
                    out.keys.insert(key);
                }
            } else {
                (self.typing, self.shift) = (None, false);
            }
        }
        !close
    }

    fn menu(&self) -> Menu {
        let items = KEYBOARD_ROWS.iter()
            .flat_map(|row| row.chars().map(|c| if self.shift { c.to_ascii_uppercase() } else { c }.to_string()))
            .chain(KEYBOARD_SPECIAL.iter().map(|key| key.to_string()))
            .collect();
        let selected = if self.row < 4 { self.row * 10 + self.column } else { 40 + self.column / 2 };
        Menu { kind: MenuKind::Keyboard, items, selected: Some(selected), position: [0.5, 0.75], scale: 1.0, opacity: 0.95 }
    }
}

// ------------------------------------------------------------------ on-screen menus

/// How far a stick has to be out to point at a place on a menu's ring. Nearer
/// the middle, a radial menu has its first entry. Measured on a radial menu.
const MENU_DEADZONE: f32 = 0.37;
/// How long a stick coming back from the ring has to stay near the middle
/// before the middle is picked, so that letting go keeps the ring's pick. An
/// estimate: Steam picked the middle for a stick that took 240 ms through it.
const CENTRE_DWELL: Duration = Duration::from_millis(50);
/// How long a menu holds the button it sends on its own. Measured.
const MENU_TAP: Duration = Duration::from_millis(134);
/// How long a hotbar stays up after it was used. An estimate.
const HOTBAR_LINGER: Duration = Duration::from_millis(1500);

fn menu_kind(mode: &str) -> Option<MenuKind> {
    match mode {
        "radial_menu" => Some(MenuKind::Radial),
        "touch_menu" => Some(MenuKind::Grid),
        "hotbar" => Some(MenuKind::Hotbar),
        _ => None,
    }
}

/// What makes a menu send the place pointed at.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Fire {
    Click,
    ClickRelease,
    /// When the stick or finger is let go.
    TouchRelease,
    /// For as long as it is pointed at.
    Always,
}

impl Fire {
    /// Steam's numbers count in the order its settings list the choices. Click
    /// release, and release as the default of a stick's radial menu, are
    /// measured; the rest follows from that order.
    fn of(settings: &Settings, stick_radial: bool) -> Self {
        match settings.number("touchmenu_button_fire_type").map(|v| v as i32) {
            Some(1) => Self::ClickRelease,
            Some(2) => Self::TouchRelease,
            Some(3) => Self::Always,
            None if stick_radial => Self::TouchRelease,
            _ => Self::Click,
        }
    }
}

#[derive(Debug, Clone, Default)]
struct MenuState {
    selected: Option<usize>,
    /// The place held down by a click, kept until it ends.
    clicked: Option<usize>,
    /// A place sent on its own, until then.
    tap: Option<(usize, Duration)>,
    touched: bool,
    /// Radial menu: since when a stick off the ring has been near the middle.
    inward: Option<Duration>,
    /// Hotbar: the stick has been moved sideways and not come back yet.
    stepped: bool,
    used: Option<Duration>,
    on: Option<usize>,
}

impl MenuState {
    /// `rest` is the stick's own deadzone, inside which it is let go.
    fn step(&mut self, source: Source, view: &SourceView, pad: &PadInput, rest: f32, now: Duration) {
        let settings = &view.settings;
        let places = places(view);
        let [x, y] = pad.vector(source);
        let click = pad.pressed(source, Input::Click);
        let deadzone = settings.number("touchmenu_inner_deadzone").map_or(MENU_DEADZONE, |v| v / FULL_SCALE);
        let radial = view.mode == "radial_menu";
        let touched = match source {
            _ if source.is_pad() => pad.touch_on(source).is_some_and(|t| t.down),
            _ if radial => x.hypot(y) > rest,
            _ => x.hypot(y) >= if self.touched { deadzone - 0.05 } else { deadzone },
        };
        let last = self.selected;
        if places == 0 {
            self.selected = None;
        } else if view.mode == "hotbar" {
            // A finger points at its place; a stick or d-pad steps along the bar.
            if source.is_pad() {
                self.selected = touched.then(|| (((x + 1.0) / 2.0 * places as f32) as usize).min(places - 1));
            } else {
                let way = if touched && x.abs() > y.abs() { x.signum() as isize } else { 0 };
                let here = self.selected.unwrap_or((places - 1) / 2).min(places - 1) as isize;
                if way != 0 && !self.stepped {
                    let next = here + way;
                    self.selected = Some(if settings.flag("scroll_wrap") {
                        next.rem_euclid(places as isize) as usize
                    } else {
                        next.clamp(0, places as isize - 1) as usize
                    });
                } else if click && self.selected.is_none() {
                    self.selected = Some(here as usize);
                }
                self.stepped = way != 0;
            }
        } else if radial {
            // The first entry is the middle; the rest go clockwise round it from the top.
            let outer = places - 1;
            if !touched {
                (self.selected, self.inward) = (None, None);
            } else if outer > 0 && x.hypot(y) >= deadzone {
                let share = x.atan2(y).rem_euclid(std::f32::consts::TAU) / std::f32::consts::TAU;
                self.selected = Some(1 + (share * outer as f32).round() as usize % outer);
                self.inward = None;
            } else {
                let since = *self.inward.get_or_insert(now);
                if self.selected.is_none_or(|place| place == 0) || now - since >= CENTRE_DWELL {
                    self.selected = Some(0);
                }
            }
        } else {
            self.selected = touched.then(|| {
                let columns = columns(places);
                let rows = places.div_ceil(columns);
                let cell = |v: f32, n: usize| (((v + 1.0) / 2.0 * n as f32) as usize).min(n - 1);
                (cell(-y, rows) * columns + cell(x, columns)).min(places - 1)
            });
        }
        if touched || click || self.selected != last {
            self.used = Some(now);
        }
        let fire = Fire::of(settings, view.mode == "radial_menu" && !source.is_pad());
        let was_clicked = self.clicked;
        self.clicked = if click { self.clicked.or(self.selected.or(last)) } else { None };
        let tapped = match fire {
            Fire::ClickRelease => was_clicked.filter(|_| !click),
            Fire::TouchRelease => last.filter(|_| self.touched && !touched),
            _ => None,
        };
        if let Some(place) = tapped {
            self.tap = Some((place, now + MENU_TAP));
        }
        self.tap = self.tap.filter(|(_, end)| now < *end);
        self.touched = touched;
        self.on = match fire {
            Fire::Click => self.clicked,
            Fire::Always => self.selected.filter(|_| touched),
            _ => self.tap.map(|(place, _)| place),
        };
    }

    /// A radial or touch menu is up while it is used; a hotbar stays a little longer.
    fn shown(&self, kind: MenuKind, now: Duration) -> bool {
        self.touched || self.clicked.is_some()
            || kind == MenuKind::Hotbar && self.used.is_some_and(|at| self.selected.is_some() && now - at < HOTBAR_LINGER)
    }
}

/// How many places a menu has: what the layout says, or up to its last bound one.
fn places(view: &SourceView) -> usize {
    let bound = view.inputs.iter().filter_map(|(input, _)| match input { Input::Entry(n) => Some(usize::from(*n) + 1), _ => None }).max();
    view.settings.number("touch_menu_button_count").map_or(bound.unwrap_or(0), |n| n.clamp(0.0, 21.0) as usize)
}

/// Columns of a touch menu's grid.
pub fn columns(places: usize) -> usize {
    (places as f32).sqrt().ceil().max(1.0) as usize
}

// ------------------------------------------------------------------ scroll wheel

/// Degrees of turning from one notch to the next where the layout names none,
/// and how far out a stick has to be to turn the wheel. Both measured; 0.2 is
/// the smallest push that was tried, and it turned the wheel.
const WHEEL_STEP: f32 = 90.0;
const WHEEL_DEADZONE: f32 = 0.2;
/// How long each notch holds its button, and the pause before the next one.
const NOTCH: Duration = Duration::from_millis(40);
const NOTCH_GAP: Duration = Duration::from_millis(10);

/// A stick or trackpad being circled.
#[derive(Debug, Clone, Default)]
struct Wheel {
    angle: Option<f32>,
    travelled: f32,
    /// Swipe: where the current stretch started.
    from: Option<[f32; 2]>,
    /// The list item last reached.
    item: Option<usize>,
    waiting: VecDeque<Input>,
    on: Option<Input>,
    until: Duration,
}

impl Wheel {
    fn step(&mut self, source: Source, view: &SourceView, pad: &PadInput, now: Duration) {
        let settings = &view.settings;
        let [x, y] = pad.vector(source);
        let deadzone = settings.number("deadzone").map_or(WHEEL_DEADZONE, |v| v / FULL_SCALE);
        // A trackpad can also be a wheel that is stroked sideways or up and down.
        let (position, round) = match settings.number("scroll_type") {
            Some(1.0) if source.is_pad() => (x * 180.0, false),
            Some(2.0) if source.is_pad() => (-y * 180.0, false),
            _ => (-y.atan2(x).to_degrees(), true),
        };
        let held = if source.is_pad() { pad.touch_on(source).is_some_and(|t| t.down) } else { true };
        if held && (!round || x.hypot(y) >= deadzone) {
            if let Some(last) = self.angle {
                let moved = position - last;
                self.travelled += if round { (moved + 180.0).rem_euclid(360.0) - 180.0 } else { moved };
            }
            self.angle = Some(position);
        } else {
            (self.angle, self.travelled) = (None, 0.0);
        }
        let notch = settings.number("scroll_angle").unwrap_or(WHEEL_STEP).clamp(5.0, 180.0);
        let bound = |input| view.inputs.iter().any(|(i, _)| *i == input);
        let items = LIST.iter().rposition(|item| bound(*item)).map_or(0, |last| last + 1);
        while self.travelled.abs() >= notch {
            let clockwise = (self.travelled > 0.0) != settings.flag("scroll_invert");
            self.travelled -= notch.copysign(self.travelled);
            self.waiting.push_back(if clockwise { Input::Clockwise } else { Input::CounterClockwise });
            if items > 0 {
                // Past its last item the list starts over, unless the layout says it ends there.
                let wrap = settings.number("scroll_wrap").is_none_or(|v| v != 0.0);
                let next = match (self.item, clockwise) {
                    (None, true) => Some(0),
                    (None, false) => Some(items - 1),
                    (Some(item), true) if item + 1 < items => Some(item + 1),
                    (Some(item), false) if item > 0 => Some(item - 1),
                    (Some(_), true) => wrap.then_some(0),
                    (Some(_), false) => wrap.then_some(items - 1),
                };
                if let Some(next) = next {
                    self.item = Some(next);
                    self.waiting.push_back(LIST[next]);
                }
            }
        }
        self.tap(view, now);
    }

    /// Press what is waiting, one after the other.
    fn tap(&mut self, view: &SourceView, now: Duration) {
        self.waiting.retain(|input| view.inputs.iter().any(|(i, _)| i == input));
        // Spinning faster than games can follow doesn't run on afterwards.
        while self.waiting.len() > 6 {
            self.waiting.pop_front();
        }
        if now >= self.until {
            if self.on.take().is_some() {
                self.until = now + NOTCH_GAP;
            } else if let Some(next) = self.waiting.pop_front() {
                (self.on, self.until) = (Some(next), now + NOTCH);
            }
        }
    }
}

// ------------------------------------------------------------------ directional swipe

/// How far a finger travels for one swipe at 100% sensitivity, as a share of
/// half the pad. An estimate until measured.
const SWIPE: f32 = 0.4;

impl Wheel {
    /// A finger swiped over a trackpad: every stretch of the way taps the
    /// direction it went.
    fn swipe(&mut self, source: Source, view: &SourceView, pad: &PadInput, now: Duration) {
        let settings = &view.settings;
        if pad.touch_on(source).is_some_and(|t| t.down) {
            let at = pad.vector(source);
            if let Some(from) = self.from {
                let stretch = SWIPE * 100.0 / settings.number("sensitivity").unwrap_or(100.0).clamp(10.0, 1000.0);
                let [x, y] = [at[0] - from[0], at[1] - from[1]];
                if x.abs().max(y.abs()) >= stretch {
                    self.waiting.push_back(match (x.abs() > y.abs(), x > 0.0, y > 0.0) {
                        (true, true, _) => Input::East,
                        (true, false, _) => Input::West,
                        (false, _, true) => Input::North,
                        (false, _, false) => Input::South,
                    });
                    self.from = Some(at);
                }
            } else {
                self.from = Some(at);
            }
        } else {
            self.from = None;
        }
        self.tap(view, now);
    }
}

// ------------------------------------------------------------------ activators

#[derive(Debug, Clone, Default)]
struct ActivatorState {
    wanted: bool,
    /// A one-shot activator holds its output until here.
    pulse: Option<Duration>,
    /// Edges on their way through the start and end delays.
    edges: VecDeque<(Duration, bool)>,
    gate: bool,
    toggled: bool,
    on_since: Duration,
    output: bool,
    turn: usize,
    /// A soft press's own threshold, which has its own memory.
    pull: Pull,
}

impl ActivatorState {
    fn idle(&self) -> bool {
        !self.wanted && self.pulse.is_none() && self.edges.is_empty() && !self.gate && !self.output && !self.toggled
    }

    /// Returns (output is on, output has just come on).
    /// `abandoned`: the input was let go, so a press still waiting out its
    /// start delay never happens.
    fn step<A>(&mut self, activator: &Activator<A>, wanted: bool, pulse: bool, abandoned: bool, now: Duration) -> (bool, bool) {
        if abandoned && self.edges.iter().any(|&(at, on)| on && at > now) {
            self.edges.retain(|&(at, _)| at <= now);
            self.pulse = None;
            self.wanted = self.edges.back().map_or(self.gate, |&(_, on)| on);
        }
        if pulse {
            self.pulse = Some(now + activator.pulse);
        }
        self.pulse = self.pulse.filter(|end| now < *end);
        let wanted = wanted || self.pulse.is_some();
        if wanted != self.wanted {
            self.wanted = wanted;
            let mut at = now + if wanted { activator.delay_start } else { activator.delay_end };
            // A tap shorter than the start delay still arrives, and in order.
            if let Some((last, _)) = self.edges.back() {
                at = at.max(*last + PULSE);
            }
            self.edges.push_back((at, wanted));
        }
        while let Some(&(at, state)) = self.edges.front() {
            if at > now {
                break;
            }
            self.edges.pop_front();
            if state && !self.gate {
                self.toggled = !self.toggled;
                self.on_since = now;
                self.turn = self.turn.wrapping_add(1);
            }
            self.gate = state;
        }
        let mut on = if activator.toggle { self.toggled } else { self.gate };
        if !activator.toggle {
            self.toggled = false;
        }
        if on && let Some(interval) = activator.repeat {
            let phase = (now - self.on_since).as_micros() % interval.as_micros().max(1);
            on = phase * 2 < interval.as_micros();
        }
        let fired = on && !self.output;
        self.output = on;
        (on, fired)
    }
}

/// One input's press as a whole, which its activators judge.
#[derive(Debug, Clone, Default)]
struct BindingState {
    down: bool,
    since: Duration,
    /// Start of a tap that a second press may still turn into a double press.
    tap: Option<Duration>,
    second: bool,
    chorded: bool,
    activators: Vec<ActivatorState>,
}

impl BindingState {
    fn idle(&self) -> bool {
        !self.down && self.tap.is_none() && self.activators.iter().all(ActivatorState::idle)
    }

    /// `depth` is how far the input is pulled or pushed, if it can be part of the way.
    fn step<A>(&mut self, binding: &[Activator<A>], down: bool, depth: Option<f32>, now: Duration, pad: &PadInput,
        mut emit: impl FnMut(&A, bool)) {
        self.activators.resize_with(binding.len(), Default::default);
        // A digital input has no part way, so its soft press is its press.
        let mut exclusive = false;
        let soft: Vec<Option<bool>> = binding.iter().zip(&mut self.activators).map(|(activator, state)| {
            let Press::Soft(soft) = activator.press else { return None };
            let Some(depth) = depth else {
                state.pull = Pull::default();
                return Some(down);
            };
            let (past, _) = state.pull.step(soft.style, depth, soft.threshold, now);
            exclusive |= past && matches!(soft.style, TriggerStyle::HipFire { exclusive: true, .. });
            Some(past != soft.invert)
        }).collect();
        let double = binding.iter().filter_map(|a| match a.press { Press::Double(d) => Some(d), _ => None }).max();
        let long = binding.iter().filter_map(|a| match a.press { Press::Long(d) => Some(d), _ => None }).min();
        let chord = binding.iter().any(|a| matches!(a.press, Press::Chord { mask, all } if mask_pressed(mask, all, pad)));

        let (pressed, released) = (down && !self.down, !down && self.down);
        self.down = down;
        let mut tapped = false;
        if pressed {
            self.second = double.is_some_and(|window| self.tap.take().is_some_and(|t| now - t <= window));
            self.since = now;
            self.chorded = chord;
        }
        let held = now - self.since;
        let became_long = long.is_some_and(|l| held >= l);
        if released && !self.second && !self.chorded && !became_long {
            match double {
                // Too early to tell. Without a second press in time it was a tap.
                Some(window) if held < window => self.tap = Some(self.since),
                // The full press is already on, unless it was waiting for the long press.
                _ => tapped = long.is_some(),
            }
        }
        if let (Some(start), Some(window)) = (self.tap, double)
            && now - start > window
        {
            self.tap = None;
            tapped = true;
        }

        for ((activator, state), soft) in binding.iter().zip(&mut self.activators).zip(soft) {
            let (wanted, pulse) = match activator.press {
                // With hip fire exclusive, the soft press takes the full press's place.
                Press::Full if exclusive => (false, false),
                Press::Full if !activator.interruptable => (down, false),
                Press::Full => {
                    let waiting = long.is_some() || double.is_some_and(|window| held < window);
                    (down && !waiting && !self.second && !self.chorded, tapped)
                }
                Press::Start => (false, pressed),
                Press::Release => (false, released && !(activator.interruptable && (self.second || became_long))),
                Press::Long(time) => (down && !self.second && held >= time, false),
                Press::Double(_) => (down && self.second, false),
                Press::Chord { .. } => (down && self.chorded, false),
                Press::Soft(_) => (soft == Some(true), false),
            };
            // A tap decided on release is not the press the delay was waiting on.
            let abandoned = released && matches!(activator.press, Press::Full | Press::Start | Press::Long(_));
            let (on, fired) = state.step(activator, wanted, pulse, abandoned, now);
            if !on {
                continue;
            }
            if activator.cycle {
                let turn = state.turn.wrapping_sub(1) % activator.actions.len();
                emit(&activator.actions[turn], fired);
            } else {
                activator.actions.iter().for_each(|action| emit(action, fired));
            }
        }
    }
}

// ------------------------------------------------------------------ movement

/// What a source's movement remembers from step to step.
#[derive(Debug, Clone, Copy, Default)]
struct Motion {
    /// Where the finger was.
    last: Option<[f32; 2]>,
    /// How fast it moves, in pad widths a second, right and down.
    velocity: [f32; 2],
    /// Adaptive centering: where this touch counts as the middle.
    origin: Option<[f32; 2]>,
    swipe: Option<(Duration, [f32; 2])>,
    spring: [f32; 2],
    /// Mouse movement not yet past the movement threshold.
    held: [f32; 2],
}

impl Motion {
    /// How far the finger moved this step, or nothing when it is up.
    fn follow(&mut self, touch: Option<Touch>, seconds: f32) -> Option<[f32; 2]> {
        let Some(touch) = touch else {
            self.last = None;
            return None;
        };
        let here = [touch.x, touch.y];
        let step = match self.last.replace(here) {
            Some(last) => [here[0] - last[0], here[1] - last[1]],
            None => {
                self.velocity = [0.0; 2];
                [0.0; 2]
            }
        };
        if seconds > 0.0 {
            let share = 1.0 - (-seconds / PAD_SPEED_SMOOTHING).exp();
            (0..2).for_each(|i| self.velocity[i] += (step[i] / seconds - self.velocity[i]) * share);
        }
        Some(step)
    }

    /// A trackball left to roll after the finger lifts.
    fn glide(&mut self, settings: &Settings, seconds: f32) -> [f32; 2] {
        // Steam's friction: off, low, medium, high, none.
        let slowing = match settings.number("friction").map(|v| v as i32) {
            Some(0) => f32::INFINITY,
            Some(4) => 0.0,
            Some(n @ 1..=3) => 1.0 / GLIDE_TIME[(n - 1) as usize],
            _ => 1.0 / GLIDE_TIME[1],
        };
        // "Off" stops with the finger.
        if slowing.is_infinite() {
            self.velocity = [0.0; 2];
        }
        let step = self.velocity.map(|v| v * seconds);
        let kept = (-seconds * slowing).exp();
        self.velocity = self.velocity.map(|v| if v.abs() * kept < 0.01 { 0.0 } else { v * kept });
        step
    }

    /// The stick a camera swipe makes: as far over as the finger is fast.
    fn camera(&mut self, settings: &Settings, touch: Option<Touch>, seconds: f32, now: Duration) -> [f32; 2] {
        let lifted = touch.is_none() && self.last.is_some();
        let mut v = [0.0; 2];
        if self.follow(touch, seconds).is_some() {
            v = [self.velocity[0] / PAD_CAMERA_FULL, -self.velocity[1] / PAD_CAMERA_FULL];
            self.swipe = None;
        } else if lifted {
            let speed = self.velocity[0].hypot(self.velocity[1]);
            let hold = settings.number("swipe_duration").and_then(|n| SWIPE_HOLD.get((n as usize).wrapping_sub(1)));
            self.swipe = hold.filter(|_| speed >= SWIPE_SPEED)
                .map(|hold| (now + *hold, [self.velocity[0] / speed, -self.velocity[1] / speed]));
        }
        if let Some((until, way)) = self.swipe {
            if now < until { v = way } else { self.swipe = None }
        }
        let length = v[0].hypot(v[1]).max(1.0);
        v = v.map(|a| a / length);
        // "Smooth joystick": it eases back to the middle instead of jumping.
        if touch.is_none() && self.swipe.is_none() && settings.flag("joystick_smoothing") {
            let kept = (-seconds / SPRING_TIME).exp();
            v = self.spring.map(|a| if a.abs() * kept < 0.01 { 0.0 } else { a * kept });
        }
        self.spring = v;
        v
    }

    /// Adaptive centering: the stick as measured from where the touch began.
    fn centred(&mut self, settings: &Settings, at: Option<[f32; 2]>) -> [f32; 2] {
        let Some([x, y]) = at else {
            self.origin = None;
            return [0.0; 2];
        };
        let radius = |key, default: f32| settings.number(key).map_or(default, |v| v / FULL_SCALE);
        let [ox, oy] = *self.origin.get_or_insert_with(|| {
            // A touch outside the starting area counts from its edge.
            let (reach, out) = (radius("virtual_cap_size", 1.0), x.hypot(y));
            if out > reach { [x / out * reach, y / out * reach] } else { [x, y] }
        });
        let range = radius("virtual_stick_throw", ADAPTIVE_RANGE).max(0.05);
        let v = [(x - ox) / range, (y - oy) / range];
        let length = v[0].hypot(v[1]).max(1.0);
        v.map(|a| a / length)
    }
}

/// What "trigger dampening" leaves of a source's movement just now.
fn dampening(view: &HashMap<Source, SourceView>, settings: &Settings, pad: &PadInput) -> f32 {
    // Off, right, left or both on the soft pull; then the same on soft or full.
    let Some(kind @ 1..=6) = settings.number("mouse_dampening_trigger").map(|v| v as i32) else { return 1.0 };
    let pulled = |side: usize| {
        let source = [Source::LeftTrigger, Source::RightTrigger][side];
        let soft = view.get(&source).and_then(|v| v.settings.number("edge_binding_radius"))
            .map_or(TRIGGER_SOFT_PULL, |v| v / FULL_SCALE);
        let value = pad.triggers[side];
        value >= soft.max(0.01) && (kind > 3 || value < TRIGGER_FULL_PULL)
    };
    let sides: &[usize] = match (kind - 1) % 3 {
        0 => &[1],
        1 => &[0],
        _ => &[0, 1],
    };
    if !sides.iter().any(|&side| pulled(side)) {
        return 1.0;
    }
    1.0 - (settings.number("mouse_trigger_clamp_amount").unwrap_or(DAMPENING_AMOUNT) / 100.0).clamp(0.0, 1.0)
}

/// Camera movement a command still owes, spread over its time.
#[derive(Debug, Clone, Copy)]
struct Turn {
    start: Duration,
    time: Duration,
    /// Pixels in all.
    all: [f32; 2],
    done: f32,
}

impl Turn {
    fn new(start: Duration, time: Duration, all: [f32; 2]) -> Self {
        Self { start, time, all, done: 0.0 }
    }

    /// Adds what is due to `motion`, and says whether that was the last of it.
    fn step(&mut self, now: Duration, motion: &mut [f32; 2]) -> bool {
        if now < self.start {
            return false;
        }
        let part = if self.time.is_zero() { 1.0 } else { ((now - self.start).as_secs_f32() / self.time.as_secs_f32()).min(1.0) };
        (0..2).for_each(|i| motion[i] += self.all[i] * (part - self.done));
        self.done = part;
        part >= 1.0
    }
}

/// The angle `from` points at, clockwise from straight ahead, unless it rests
/// within its deadzone.
fn facing(pad: &PadInput, preferences: Preferences, from: Source, response: Option<Response>) -> Option<f32> {
    let [x, y] = if from == Source::Diamond {
        let bit = |control: Control| f32::from(u8::from(pad.buttons & control.button() != 0));
        [bit(Control::B) - bit(Control::X), bit(Control::Y) - bit(Control::A)]
    } else {
        pad.vector(from)
    };
    let preference = match from {
        Source::LeftStick => preferences.left_deadzone,
        Source::RightStick => preferences.right_deadzone,
        _ => 0.0,
    };
    let rest = response.map_or(preference, |r| r.radii(preference).0);
    (x.hypot(y) > rest).then(|| x.atan2(y).to_degrees())
}

// ------------------------------------------------------------------ engine

/// One source as the current action set, layers and mode shifts have it.
#[derive(Debug, Clone)]
struct SourceView {
    analog: Analog,
    mode: String,
    settings: Settings,
    inputs: Vec<(Input, usize)>,
}

#[derive(Debug, Clone, Copy, Default)]
struct Slot {
    down: bool,
    /// The binding this press started with, which keeps it until release.
    owner: Option<usize>,
}

/// Runs a [`Layout`] for one controller.
#[derive(Debug)]
pub struct Engine {
    layout: Arc<Layout>,
    set: usize,
    layers: Vec<usize>,
    held_layers: Vec<usize>,
    shifts: Vec<(Source, usize)>,
    view: HashMap<Source, SourceView>,
    states: Vec<BindingState>,
    slots: HashMap<(Source, Input), Slot>,
    pulls: [Pull; 2],
    wheels: HashMap<Source, Wheel>,
    flicks: HashMap<Source, Flick>,
    menus: HashMap<Source, MenuState>,
    keyboard: Option<Keyboard>,
    /// What runs while the guide button is held, and whether it is running.
    chords: Option<Box<Engine>>,
    chording: bool,
    last_step: Option<Duration>,
    motions: HashMap<Source, Motion>,
    /// Sources running a mouse region, and whether theirs was away from rest.
    regions: HashMap<Source, bool>,
    turns: Vec<Turn>,
    gyro_button: bool,
    gyro_toggled: bool,
}

impl Engine {
    pub fn new(layout: Arc<Layout>) -> Self {
        let mut engine = Self {
            set: layout.start,
            states: vec![BindingState::default(); layout.bindings.len()],
            layout,
            layers: Vec::new(),
            held_layers: Vec::new(),
            shifts: Vec::new(),
            view: HashMap::new(),
            slots: HashMap::new(),
            pulls: Default::default(),
            wheels: HashMap::new(),
            flicks: HashMap::new(),
            menus: HashMap::new(),
            keyboard: None,
            chords: None,
            chording: false,
            last_step: None,
            motions: HashMap::new(),
            regions: HashMap::new(),
            turns: Vec::new(),
            gyro_button: false,
            gyro_toggled: false,
        };
        engine.rebuild_view();
        engine
    }

    /// Steam's guide button chord layout, which takes over while that is held.
    pub fn set_chords(&mut self, chords: Option<Arc<Layout>>) {
        self.chords = chords.map(|layout| Box::new(Self::new(layout)));
    }

    pub fn layout(&self) -> &Arc<Layout> {
        &self.layout
    }

    fn rebuild_view(&mut self) {
        let layout = &self.layout;
        let mut stacks: HashMap<Source, Vec<usize>> = HashMap::new();
        for preset in std::iter::once(&self.set).chain(&self.layers).chain(&self.held_layers) {
            for &(source, group) in layout.presets.get(*preset).into_iter().flat_map(|p| &p.sources) {
                stacks.entry(source).or_default().push(group);
            }
        }
        for &(source, group) in &self.shifts {
            stacks.insert(source, vec![group]);
        }
        self.view.clear();
        for (source, stack) in stacks {
            let mut settings = Settings::default();
            let mut mode = "";
            let mut inputs: Vec<(Input, usize)> = Vec::new();
            let mut top = stack[0];
            for index in stack {
                let group = &layout.groups[index];
                // A layer changes parts of a group, or replaces it with another mode.
                if group.mode == mode {
                    settings = group.settings.over(&settings);
                } else {
                    settings = group.settings.clone();
                    inputs.clear();
                    mode = &group.mode;
                }
                for &(input, binding) in &group.inputs {
                    inputs.retain(|(i, _)| *i != input);
                    inputs.push((input, binding));
                }
                top = index;
            }
            let analog = layout.analog(source, top, &settings);
            self.view.insert(source, SourceView { analog, mode: mode.to_string(), settings, inputs });
        }
        let blank = || SourceView { analog: Analog::None, mode: String::new(), settings: Settings::default(), inputs: Vec::new() };
        for &(source, analog) in &layout.analog_overrides {
            let view = self.view.entry(source).or_insert_with(blank);
            // Keep the layout's own response when only the destination changes.
            view.analog = match (analog, view.analog) {
                (Analog::Stick(_, to), Analog::Stick(response, _) | Analog::StickMouse(response, ..)) => Analog::Stick(response, to),
                (Analog::StickMouse(_, speed, power), Analog::Stick(response, _)) => Analog::StickMouse(response, speed, power),
                (Analog::Trigger(_, to), Analog::Trigger(response, _)) => Analog::Trigger(response, to),
                (analog, _) => analog,
            };
        }
        for &(source, input, binding) in &layout.digital_overrides {
            let view = self.view.entry(source).or_insert_with(blank);
            view.inputs.retain(|(i, _)| *i != input);
            view.inputs.push((input, binding));
        }
    }

    pub fn step(&mut self, pad: &PadInput, preferences: &Preferences, now: Duration) -> PadOutput {
        if let Some(chords) = &mut self.chords {
            // A keyboard opened by a chord stays after the guide button is let go.
            if pad.buttons & GUIDE != 0 || chords.keyboard.is_some() {
                let out = chords.step(&PadInput { buttons: pad.buttons & !GUIDE, ..*pad }, preferences, now);
                (self.chording, self.last_step) = (true, Some(now));
                // The game gets nothing meanwhile.
                self.ignore_held(pad);
                return out;
            }
            if std::mem::take(&mut self.chording) {
                chords.ignore_held(&PadInput::default());
                chords.last_step = None;
            }
        }
        let elapsed = self.last_step.map_or(Duration::ZERO, |last| now.saturating_sub(last)).min(Duration::from_millis(50));
        self.last_step = Some(now);
        let mut out = PadOutput::default();

        if let Some(keyboard) = &mut self.keyboard {
            let open = keyboard.step(pad, now, &mut out);
            out.menu = open.then(|| keyboard.menu());
            if !open {
                self.keyboard = None;
            }
            self.ignore_held(pad);
            return out;
        }
        self.follow_presses(pad, preferences, now);
        let mut down = vec![false; self.states.len()];
        for owner in self.slots.values().filter_map(|s| s.owner) {
            down[owner] = true;
        }
        let layout = self.layout.clone();
        let depths = self.depths(pad, &down);
        let dots = self.dots_per_degree();
        let mut turns = Vec::new();
        let (mut shifts, mut held_layers, mut changes) = (Vec::new(), Vec::new(), Vec::new());
        for (index, state) in self.states.iter_mut().enumerate() {
            let depth = depths.get(&index).copied();
            if !down[index] && depth.is_none() && state.idle() {
                continue;
            }
            state.step(&layout.bindings[index], down[index], depth, now, pad, |action, fired| match action {
                Action::Nothing => {}
                Action::Button(bits) => out.buttons |= bits,
                Action::Trigger(side) => out.triggers[*side] = 1.0,
                Action::Key(key) => { out.keys.insert(*key); }
                Action::Mouse(button) => { out.mouse_buttons.insert(*button); }
                Action::Wheel(notches) => out.wheel += if fired { i32::from(*notches) } else { 0 },
                Action::ModeShift(source, group) => shifts.push((*source, *group)),
                &Action::MoveTo { at, .. } => if fired { out.pointer = Some(at) },
                Action::MoveBy([x, y]) => if fired {
                    out.motion[0] += x;
                    out.motion[1] += y;
                },
                &Action::CameraReset { dip, pause, level } => if fired {
                    // Down the screen is positive.
                    turns.push(Turn::new(now, Duration::ZERO, [0.0, dip * dots]));
                    turns.push(Turn::new(now + pause, Duration::ZERO, [0.0, -level * dots]));
                },
                &Action::Spin { degrees, time } => if fired {
                    turns.push(Turn::new(now, time, [degrees * dots, 0.0]));
                },
                &Action::Face { from, time } => if fired {
                    let inner = self.view.get(&from).map(|view| Response::from_settings(&view.settings));
                    if let Some(degrees) = facing(pad, *preferences, from, inner) {
                        turns.push(Turn::new(now, time, [degrees * dots, 0.0]));
                    }
                },
                &Action::Light(colour) => if fired { out.led = Some(colour) },
                Action::System(command) => {
                    if fired { out.commands.push(*command) }
                }
                Action::HoldLayer(layer) => {
                    if !held_layers.contains(layer) { held_layers.push(*layer) }
                }
                other => if fired { changes.push(other.clone()) },
            });
        }
        self.run_analog(pad, preferences, elapsed, now, &mut out);
        self.turns.append(&mut turns);
        self.turns.retain_mut(|turn| !turn.step(now, &mut out.motion));
        out.menu = self.menu(now);
        self.apply_changes(changes, shifts, held_layers);
        if let Some(at) = out.commands.iter().position(|c| *c == System::Keyboard) {
            out.commands.remove(at);
            let keyboard = Keyboard::new(pad);
            out = PadOutput { commands: out.commands, menu: Some(keyboard.menu()), ..Default::default() };
            self.keyboard = Some(keyboard);
            self.ignore_held(pad);
        }
        out
    }

    /// Mouse pixels in a degree of camera, as flick stick and gyro have it set.
    fn dots_per_degree(&self) -> f32 {
        let set = self.view.values().find_map(|view| view.settings.number("flickstick_rotation_sensitivity"));
        set.unwrap_or(FLICK_DOTS) / 360.0
    }

    /// How far each input with a soft press is pulled or pushed, by binding.
    fn depths(&self, pad: &PadInput, down: &[bool]) -> HashMap<usize, f32> {
        let mut depths = HashMap::new();
        for (&source, view) in &self.view {
            for &(input, binding) in &view.inputs {
                if !self.layout.bindings[binding].iter().any(|a| matches!(a.press, Press::Soft(_))) {
                    continue;
                }
                let depth = match (source.trigger_side(), input) {
                    (Some(side), Input::Click | Input::Edge) => pad.triggers[side],
                    (None, Input::North | Input::South | Input::East | Input::West) if source.is_stick() => {
                        let [x, y] = pad.vector(source);
                        if down[binding] { x.hypot(y).min(1.0) } else { 0.0 }
                    }
                    _ => continue,
                };
                depths.insert(binding, depth);
            }
        }
        depths
    }

    /// Forget what was going on. Buttons still held count for nothing until
    /// they are pressed anew.
    fn ignore_held(&mut self, pad: &PadInput) {
        self.states.iter_mut().for_each(|state| *state = BindingState::default());
        for &(source, input) in BUTTONS {
            self.slots.insert((source, input), Slot { down: pad.pressed(source, input), owner: None });
        }
        self.slots.retain(|key, _| BUTTONS.contains(key));
        self.wheels.clear();
        self.flicks.clear();
        self.menus.clear();
        self.pulls = Default::default();
        self.motions.clear();
        self.regions.clear();
        self.turns.clear();
    }

    fn apply_changes(&mut self, changes: Vec<Action>, shifts: Vec<(Source, usize)>, held_layers: Vec<usize>) {
        let mut stale = self.shifts != shifts || self.held_layers != held_layers;
        self.shifts = shifts;
        self.held_layers = held_layers;
        for change in changes {
            stale = true;
            let set = match change {
                Action::AddLayer(layer) => {
                    self.layers.retain(|l| *l != layer);
                    self.layers.push(layer);
                    continue;
                }
                Action::RemoveLayer(layer) => {
                    self.layers.retain(|l| *l != layer);
                    continue;
                }
                Action::ChangeSet(set) => set,
                Action::NextSet => self.neighbour_set(1),
                Action::PreviousSet => self.neighbour_set(-1),
                _ => continue,
            };
            if set != self.set {
                self.set = set;
                self.layers.clear();
                // Toggles belong to the set they were switched on in.
                self.states.iter_mut().filter(|s| !s.down).for_each(|s| *s = BindingState::default());
            }
        }
        if stale {
            self.rebuild_view();
        }
    }

    /// The menu in use, the one used last if there are several.
    fn menu(&self, now: Duration) -> Option<Menu> {
        let (view, kind, state) = self.menus.iter()
            .filter_map(|(source, state)| {
                let view = self.view.get(source)?;
                let kind = menu_kind(&view.mode)?;
                state.shown(kind, now).then_some((*source, view, kind, state))
            })
            .max_by_key(|(source, .., state)| (state.used, *source))
            .map(|(_, view, kind, state)| (view, kind, state))?;
        let percent = |key, default: f32| view.settings.number(key).map_or(default, |v| v.clamp(0.0, 400.0) / 100.0);
        let height = if kind == MenuKind::Hotbar { 0.85 } else { 0.5 };
        let items = (0..places(view)).map(|place| {
            view.inputs.iter().find(|(input, _)| *input == Input::Entry(place as u8))
                .map_or_else(String::new, |(_, binding)| self.layout.labels[*binding].clone())
        }).collect();
        Some(Menu {
            kind,
            items,
            selected: state.selected,
            position: [percent("touch_menu_position_x", 0.5).min(1.0), percent("touch_menu_position_y", height).min(1.0)],
            scale: percent("touch_menu_scale", 1.0).max(0.25),
            opacity: percent("touch_menu_opacity", 0.9).clamp(0.1, 1.0),
        })
    }

    fn neighbour_set(&self, step: isize) -> usize {
        let sets: Vec<usize> = (0..self.layout.presets.len()).filter(|&i| !self.layout.presets[i].layer).collect();
        let here = sets.iter().position(|&s| s == self.set).unwrap_or(0) as isize;
        sets.get((here + step).rem_euclid(sets.len().max(1) as isize) as usize).copied().unwrap_or(self.set)
    }

    fn follow_presses(&mut self, pad: &PadInput, preferences: &Preferences, now: Duration) {
        let binding = |view: &HashMap<Source, SourceView>, source, input| {
            view.get(&source)?.inputs.iter().find(|(i, _)| *i == input).map(|(_, b)| *b)
        };
        let pulls: [(bool, bool); 2] = std::array::from_fn(|side| {
            let source = [Source::LeftTrigger, Source::RightTrigger][side];
            let (style, threshold) = self.view.get(&source).map_or((TriggerStyle::Simple, TRIGGER_SOFT_PULL), |view| {
                let radius = view.settings.number("edge_binding_radius").map_or(TRIGGER_SOFT_PULL, |v| v / FULL_SCALE);
                (TriggerStyle::of_trigger(view.settings.number("adaptive_threshold")), radius)
            });
            self.pulls[side].step(style, pad.triggers[side], threshold, now)
        });
        for &(source, input) in BUTTONS {
            // A trigger's full pull follows its style.
            let down = match source.trigger_side() {
                Some(side) if input == Input::Click => pulls[side].1,
                _ => pad.pressed(source, input),
            };
            let slot = self.slots.entry((source, input)).or_default();
            if down && !slot.down {
                slot.owner = binding(&self.view, source, input);
            } else if !down {
                slot.owner = None;
            }
            slot.down = down;
        }
        self.wheels.retain(|source, _| self.view.get(source).is_some_and(|view| view.taps()));
        for (&source, view) in self.view.iter().filter(|(_, view)| view.taps()) {
            let wheel = self.wheels.entry(source).or_default();
            if view.mode == "scrollwheel" {
                wheel.step(source, view, pad, now);
            } else {
                wheel.swipe(source, view, pad, now);
            }
        }
        self.menus.retain(|source, _| self.view.get(source).is_some_and(|view| menu_kind(&view.mode).is_some()));
        for (&source, view) in self.view.iter().filter(|(_, view)| menu_kind(&view.mode).is_some()) {
            // Not quite nothing, so that a drifting stick can't hold a menu up.
            let rest = match source {
                Source::LeftStick => preferences.left_deadzone,
                Source::RightStick => preferences.right_deadzone,
                _ => 0.0,
            };
            self.menus.entry(source).or_default().step(source, view, pad, rest.max(0.05), now);
        }
        // Directions and soft pulls depend on the layout, so they follow it at once.
        let analog_inputs = |source, input| !BUTTONS.contains(&(source, input));
        for (&(source, input), slot) in &mut self.slots {
            if analog_inputs(source, input) && binding(&self.view, source, input).is_none() {
                *slot = Slot::default();
            }
        }
        for (&source, view) in &self.view {
            for &(input, binding) in view.inputs.iter().filter(|(input, _)| analog_inputs(source, *input)) {
                let slot = self.slots.entry((source, input)).or_default();
                slot.down = match source.trigger_side() {
                    _ if view.taps() && input != Input::Edge => {
                        self.wheels.get(&source).is_some_and(|wheel| wheel.on == Some(input))
                    }
                    _ if matches!(input, Input::Entry(_)) => {
                        self.menus.get(&source).and_then(|menu| menu.on).is_some_and(|on| input == Input::Entry(on as u8))
                    }
                    Some(side) => input == Input::Edge && pulls[side].0,
                    None if self.layout.cut.contains(&(source, input)) => is_past(pad.vector(source), input, 0.5),
                    None => view.pressed(pad, source, input, slot.down, now),
                };
                slot.owner = slot.down.then_some(binding);
            }
        }
    }

    fn run_analog(&mut self, pad: &PadInput, preferences: &Preferences, elapsed: Duration, now: Duration, out: &mut PadOutput) {
        let seconds = elapsed.as_secs_f32();
        let gyro_on = self.gyro_enabled(pad);
        let mut sticks = [[0.0f32; 2]; 2];
        self.flicks.retain(|source, _| self.view.get(source).is_some_and(|view| matches!(view.analog, Analog::Flick(_))));
        self.motions.retain(|source, _| self.view.contains_key(source));
        self.regions.retain(|source, _| self.view.get(source).is_some_and(|view| matches!(view.analog, Analog::Region(_))));
        for (&source, view) in &self.view {
            let preference = match source {
                Source::LeftStick => preferences.left_deadzone,
                Source::RightStick => preferences.right_deadzone,
                Source::LeftTrigger | Source::RightTrigger => preferences.trigger_threshold,
                _ => 0.0,
            };
            let vector = || {
                let mut v = pad.vector(source);
                for (_, direction) in self.layout.cut.iter().filter(|(s, _)| *s == source) {
                    match direction {
                        Input::North => v[1] = v[1].min(0.0),
                        Input::South => v[1] = v[1].max(0.0),
                        Input::East => v[0] = v[0].min(0.0),
                        Input::West => v[0] = v[0].max(0.0),
                        _ => {}
                    }
                }
                v
            };
            // Measured: a stick as mouse isn't slowed by the triggers, whatever the amount.
            let damp = if matches!(view.analog, Analog::StickMouse(..)) { 1.0 } else { dampening(&self.view, &view.settings, pad) };
            let mut push = |side: usize, v: [f32; 2]| (0..2).for_each(|i| sticks[side][i] += v[i] * damp);
            // Mouse movement from this source.
            let mut moved = [0.0f32; 2];
            match view.analog {
                Analog::None => {}
                Analog::Stick(response, side) => {
                    let mut v = vector();
                    if source.is_pad() && view.settings.flag("adaptive_centering") {
                        let motion = self.motions.entry(source).or_default();
                        v = motion.centred(&view.settings, pad.touch_on(source).is_some_and(|t| t.down).then_some(v));
                    }
                    push(side, if source.is_stick() { response.joystick(v, preference) } else { response.stick(v, preference) });
                }
                Analog::StickMouse(response, speed, power) => {
                    let [x, y] = response.stick(vector(), preference);
                    let [x, y] = [x, y].map(|a| a.abs().min(1.0).powf(power).copysign(a));
                    moved = [x * speed * seconds, -y * speed * seconds];
                }
                Analog::Trigger(response, target) => {
                    if let (Some(side), Some(target)) = (source.trigger_side(), target) {
                        out.triggers[target] = out.triggers[target].max(response.trigger(pad.triggers[side], preference));
                    }
                }
                Analog::PadMouse(speed) => {
                    let motion = self.motions.entry(source).or_default();
                    let step = motion.follow(pad.touch_on(source).filter(|t| t.down), seconds);
                    let [x, y] = match step {
                        Some(step) => step,
                        None if view.settings.flag("trackball") => motion.glide(&view.settings, seconds),
                        None => [0.0; 2],
                    };
                    moved = [x * PAD_MOUSE_SPEED * speed[0], y * PAD_MOUSE_SPEED * speed[1]];
                }
                Analog::PadStick(response, side) => {
                    let motion = self.motions.entry(source).or_default();
                    let v = motion.camera(&view.settings, pad.touch_on(source).filter(|t| t.down), seconds, now);
                    push(side, response.stick(v, preference));
                }
                Analog::Region(region) => {
                    let started = !self.regions.contains_key(&source);
                    let touched = pad.touch_on(source).is_some_and(|t| t.down);
                    let v = if source.is_pad() { region.response.stick(vector(), 0.0) } else { region.response.stick(vector(), preference) };
                    let away = if source.is_pad() { touched } else { v != [0.0; 2] };
                    let was = self.regions.insert(source, away).unwrap_or(false);
                    if away {
                        out.pointer = Some(region.at(v));
                    } else if (was && source.is_stick()) || (started && view.settings.flag("teleport_start")) {
                        // A stick let go is back in the middle; a lifted finger leaves the pointer be.
                        out.pointer = Some(region.center);
                    }
                }
                Analog::GyroMouse(speed) => {
                    if let Some([pitch, yaw, _]) = pad.gyro.filter(|_| gyro_on) {
                        moved = [-yaw * GYRO_MOUSE_SPEED * speed[0] * seconds, -pitch * GYRO_MOUSE_SPEED * speed[1] * seconds];
                    }
                }
                Analog::Flick(stick) => {
                    let turn = self.flicks.entry(source).or_default().step(&stick, pad.vector(source), seconds);
                    out.motion[usize::from(stick.vertical)] += turn * stick.pixels_per_degree;
                }
                Analog::GyroStick(speed, side) => {
                    if let Some([pitch, yaw, _]) = pad.gyro.filter(|_| gyro_on) {
                        push(side, [-yaw / GYRO_STICK_FULL * speed[0], pitch / GYRO_STICK_FULL * speed[1]]);
                    }
                }
            }
            let mut moved = moved.map(|a| a * damp);
            // Small movements are saved up for games that drop them.
            if let Some(threshold) = view.settings.number("mouse_move_threshold").filter(|t| *t > 0.0)
                && matches!(view.analog, Analog::StickMouse(..) | Analog::PadMouse(_) | Analog::GyroMouse(_))
            {
                let held = &mut self.motions.entry(source).or_default().held;
                (0..2).for_each(|i| held[i] += moved[i]);
                moved = if held[0].hypot(held[1]) >= threshold { std::mem::take(held) } else { [0.0; 2] };
            }
            (0..2).for_each(|i| out.motion[i] += moved[i]);
        }
        [out.left, out.right] = sticks.map(|v| v.map(|a| a.clamp(-1.0, 1.0)));
    }

    /// Steam's default is a gyro that only runs while a trackpad is touched.
    fn gyro_enabled(&mut self, pad: &PadInput) -> bool {
        let Some(view) = self.view.get(&Source::Gyro) else { return false };
        if self.layout.analog_overrides.iter().any(|(source, _)| *source == Source::Gyro) {
            return true;
        }
        let settings = &view.settings;
        let mask = settings.text("gyro_ratchet_button_mask").and_then(|m| m.parse::<u64>().ok())
            .or_else(|| settings.number("gyro_button").map(|n| legacy_gyro_mask(n as u32)));
        let mask = mask.unwrap_or(1 << 20);
        if mask == 0 {
            return true;
        }
        let pressed = mask_pressed(mask, settings.flag("gyro_ratchet_button_requireany_or_all"), pad);
        if pressed && !self.gyro_button {
            self.gyro_toggled = !self.gyro_toggled;
        }
        self.gyro_button = pressed;
        match settings.number("gyro_button_invert") {
            Some(0.0) => !pressed,
            Some(2.0) => self.gyro_toggled,
            _ => pressed,
        }
    }
}

/// Older layouts name one gyro button by number instead of a mask.
fn legacy_gyro_mask(button: u32) -> u64 {
    const BITS: [(u32, u32); 20] = [
        (1, 20), (2, 19), (3, 18), (4, 17), (5, 2), (6, 3), (7, 16), (8, 15), (9, 0), (10, 1),
        (11, 24), (12, 25), (13, 7), (14, 5), (15, 6), (16, 4), (17, 22), (18, 26), (24, 42), (25, 41),
    ];
    if button == 0 {
        return 0;
    }
    BITS.iter().find(|(n, _)| *n == button).map_or(1 << 20, |(_, bit)| 1 << bit)
}

fn is_past([x, y]: [f32; 2], direction: Input, limit: f32) -> bool {
    match direction {
        Input::North | Input::Y => y > limit,
        Input::South | Input::A => y < -limit,
        Input::East | Input::B => x > limit,
        Input::West | Input::X => x < -limit,
        _ => false,
    }
}

impl SourceView {
    /// Whether the mode turns movement into single presses.
    fn taps(&self) -> bool {
        matches!(self.mode.as_str(), "scrollwheel" | "2dscroll")
    }

    fn pressed(&self, pad: &PadInput, source: Source, input: Input, was_down: bool, now: Duration) -> bool {
        // Don't flicker on the threshold.
        let named = self.settings.number("deadzone").is_some();
        let slack = |wide: f32| if was_down { wide } else { 0.0 };
        let radius = |key, default: f32| self.settings.number(key).map_or(default, |v| v / FULL_SCALE);
        let v = pad.vector(source);
        let distance = v[0].hypot(v[1]);
        if input == Input::Edge {
            if source.is_pad() && !pad.touch_on(source).is_some_and(|t| t.down) {
                return false;
            }
            let ring = radius("edge_binding_radius", STICK_EDGE);
            let ring = if self.mode == "flickstick" { radius("flickstick_command_binding_radius", ring) } else { ring };
            let outside = distance >= ring - slack(0.02);
            return outside != self.settings.flag("edge_binding_invert");
        }
        let needs_click = self.settings.number("requires_click").map_or(source.is_pad(), |v| v != 0.0);
        if needs_click && source.is_pad() && !pad.pressed(source, Input::Click) {
            return false;
        }
        if distance <= (radius("deadzone", DIRECTION_DEADZONE) - slack(if named { 0.02 } else { DIRECTION_SLACK })).max(0.01) {
            return false;
        }
        if self.settings.number("layout") == Some(2.0) {
            // Pulses as long as the stick is far out, for games that only know a d-pad.
            let period = self.settings.number("analog_emulation_period").unwrap_or(30.0).clamp(20.0, 500.0);
            let phase = now.as_secs_f32() * 1000.0 % period / period;
            return is_past(v, input, phase.max(0.1));
        }
        let [x, y] = v.map(|a| a / distance);
        // How far off its own direction the stick may point, as a cosine.
        let limit = match self.settings.number("layout") {
            Some(0.0) => 0.707,
            Some(3.0) => 0.5,
            _ if self.mode == "four_buttons" => 0.707,
            _ => 0.383,
        };
        is_past([x, y], input, limit)
    }
}
