use std::sync::Arc;
use std::time::Duration;
use vdf::controller::{Control, LayoutDocument, Output};
use vdf::steam_input::{Engine, Layout, MenuKind, PadInput, PadOutput, Preferences, System, Touch};

const PREFERENCES: Preferences = Preferences { left_deadzone: 0.15, right_deadzone: 0.15, trigger_threshold: 0.10 };
const A: u16 = 0x1000;
const B: u16 = 0x2000;
const X: u16 = 0x4000;
const Y: u16 = 0x8000;
const LB: u16 = 0x0100;

/// Written the way Steam writes its files: `joystick` for the left stick,
/// `button_B` in capitals, empty names, full pulls on the triggers, a right
/// stick without an output that only steers sideways, and an inactive group.
const STICKS: &str = r#"
"controller_mappings" { "version" "3" "controller_type" "controller_xboxone"
  "group" { "id" "0" "mode" "four_buttons" "name" "" "inputs" {
    "button_a" { "activators" { "Full_Press" { "bindings" { "binding" "xinput_button A, , " } } } "disabled_activators" { } }
    "button_B" { "activators" { "Full_Press" { "bindings" { "binding" "xinput_button B, , " } } } "disabled_activators" { } }
  } }
  "group" { "id" "3" "mode" "joystick_move" "inputs" {
    "click" { "activators" { "Full_Press" { "bindings" { "binding" "xinput_button JOYSTICK_LEFT, , " } "settings" { "haptic_intensity" "2" } } } }
  } "settings" { "curve_exponent" "3" "edge_binding_radius" "24995" "deadzone_inner_radius" "3277" "deadzone_outer_radius" "29490" "deadzone_shape" "0" "deadzone_enable_type" "2" "deadzone_adv_settings" "1" } }
  "group" { "id" "4" "mode" "trigger" "inputs" {
    "click" { "activators" { "Full_Press" { "bindings" { "binding" "xinput_button TRIGGER_LEFT, , " } } } }
  } "settings" { "output_trigger" "1" } }
  "group" { "id" "8" "mode" "joystick_move" "settings" { "curve_exponent" "3" "deadzone_inner_radius" "3277" "deadzone_outer_radius" "29490" "deadzone_shape" "0" "deadzone_enable_type" "2" "output_axis" "1" } }
  "group" { "id" "9" "mode" "joystick_mouse" "settings" { "output_joystick" "2" } }
  "group" { "id" "7" "mode" "switches" "inputs" {
    "button_menu" { "activators" { "Full_Press" { "bindings" { "binding" "xinput_button select, , " } } } }
    "left_bumper" { "activators" { "Full_Press" { "bindings" { "binding" "xinput_button shoulder_left, , " } } } }
  } }
  "preset" { "id" "0" "name" "Default" "group_source_bindings" {
    "7" "switch active" "0" "button_diamond active" "3" "joystick active" "4" "left_trigger active" "8" "right_joystick active" "9" "right_joystick inactive" } }
}"#;

struct Rig {
    engine: Engine,
    now: Duration,
}

impl Rig {
    fn new(text: &str) -> Self {
        Self { engine: Engine::new(Arc::new(Layout::compile(&LayoutDocument::parse(text).unwrap()))), now: Duration::from_secs(1) }
    }

    /// Hold `pad` for `ms` and return the last output.
    fn hold(&mut self, pad: PadInput, ms: u64) -> PadOutput {
        self.collect(pad, ms).pop().unwrap()
    }

    fn collect(&mut self, pad: PadInput, ms: u64) -> Vec<PadOutput> {
        (0..ms.div_ceil(2).max(1)).map(|_| {
            self.now += Duration::from_millis(2);
            self.engine.step(&pad, &PREFERENCES, self.now)
        }).collect()
    }

    fn press(&mut self, buttons: u16, ms: u64) -> PadOutput {
        self.hold(PadInput { buttons, ..Default::default() }, ms)
    }
}

fn near(a: f32, b: f32) {
    assert!((a - b).abs() < 0.002, "{a} is not {b}");
}

fn left(x: f32, y: f32) -> PadInput {
    PadInput { left: [x, y], ..Default::default() }
}

/// A layout with one group for the face buttons.
fn buttons(inputs: &str) -> String {
    format!(r#""controller_mappings" {{ "group" {{ "id" "0" "mode" "four_buttons" "inputs" {{ {inputs} }} }}
        "preset" {{ "id" "0" "name" "Default" "group_source_bindings" {{ "0" "button_diamond active" }} }} }}"#)
}

fn stick(settings: &str) -> String {
    format!(r#""controller_mappings" {{ "group" {{ "id" "0" "mode" "joystick_move" "settings" {{ {settings} }} }}
        "preset" {{ "id" "0" "name" "Default" "group_source_bindings" {{ "0" "joystick active" }} }} }}"#)
}

#[test]
fn applies_a_steam_stick_layout_exactly() {
    let mut rig = Rig::new(STICKS);
    assert_eq!(rig.engine.layout().unsupported().count(), 0);
    // Inside the inner radius (10%), on both axes.
    assert_eq!(rig.hold(left(0.09, -0.09), 2).left, [0.0, 0.0]);
    // Halfway between the radii, on the Wide curve.
    near(rig.hold(left(0.5, 0.0), 2).left[0], 0.25);
    // Cross deadzone: each axis has its own.
    let out = rig.hold(left(0.5, 0.05), 2).left;
    near(out[0], 0.25);
    assert_eq!(out[1], 0.0);
    // Full output once the curved value passes the outer radius (90%): the curve comes first.
    near(rig.hold(left(-0.96, 0.0), 2).left[0], -1.0);
    assert!(rig.hold(left(-0.93, 0.0), 2).left[0] > -1.0);
    // The right stick stays the right stick, and only goes sideways.
    let out = rig.hold(PadInput { right: [0.5, 1.0], ..Default::default() }, 2);
    near(out.right[0], 0.25);
    assert_eq!((out.right[1], out.left), (0.0, [0.0, 0.0]));
}

#[test]
fn reads_steams_names_for_buttons() {
    let mut rig = Rig::new(STICKS);
    assert_eq!(rig.press(A | B, 4).buttons, A | B);
    assert_eq!(rig.press(LB | 0x20 | 0x40, 4).buttons, LB | 0x20 | 0x40);
    // Not bound in this layout, so silent, as in Steam.
    assert_eq!(rig.press(X, 4).buttons, 0);
}

#[test]
fn full_pull_does_not_cut_an_analog_trigger_short() {
    let mut rig = Rig::new(STICKS);
    let out = rig.hold(PadInput { triggers: [0.95, 0.8], ..Default::default() }, 4);
    near(out.triggers[0], 0.95);
    assert_eq!(out.triggers[1], 0.0);
}

#[test]
fn deadzone_source_and_shape() {
    // Off means raw, "controller preference" means the calibration of the controller.
    near(Rig::new(&stick(r#""deadzone_enable_type" "0" "deadzone_inner_radius" "9000""#)).hold(left(0.05, 0.0), 2).left[0], 0.05);
    assert_eq!(Rig::new(&stick(r#""deadzone_enable_type" "1""#)).hold(left(0.14, 0.0), 2).left[0], 0.0);
    near(Rig::new(&stick("")).hold(left(0.575, 0.0), 2).left[0], 0.5);
    // Old files have radii and no source.
    assert_eq!(Rig::new(&stick(r#""deadzone_inner_radius" "9830""#)).hold(left(0.29, 0.0), 2).left[0], 0.0);

    let circle = r#""deadzone_enable_type" "2" "deadzone_shape" "1" "deadzone_inner_radius" "6553""#;
    let out = Rig::new(&stick(circle)).hold(left(0.6, 0.05), 2).left;
    assert!(out[1] > 0.0, "a circle keeps small offsets once outside");
    let square = r#""deadzone_enable_type" "2" "deadzone_shape" "2""#;
    let out = Rig::new(&stick(square)).hold(left(0.7071, 0.7071), 2).left;
    near(out[0], 1.0);
    near(out[1], 1.0);
}

/// Points recorded from the official client: the controller's own value and
/// what Steam's virtual pad made of it, for each curve.
#[test]
fn matches_what_steam_did() {
    const LEFT: &str = r#""deadzone_inner_radius" "3173" "deadzone_outer_radius" "31215""#;
    const RIGHT: &str = r#""deadzone_inner_radius" "2309" "deadzone_outer_radius" "30468""#;
    let measured: [(&str, &str, &[(f32, f32)]); 6] = [
        (r#""curve_exponent" "1""#, LEFT, &[(0.095, 0.154), (0.517, 0.774), (0.792, 0.959)]),
        (r#""curve_exponent" "2""#, RIGHT, &[(0.277, 0.103), (0.553, 0.363), (0.789, 0.680)]),
        (r#""curve_exponent" "3""#, LEFT, &[(0.245, 0.028), (0.493, 0.231), (0.739, 0.534), (0.909, 0.849)]),
        (r#""curve_exponent" "4""#, LEFT, &[(0.319, 0.044), (0.629, 0.310), (0.866, 0.697)]),
        (r#""curve_exponent" "5" "custom_curve_exponent" "100""#, RIGHT, &[(0.313, 0.132), (0.737, 0.599)]),
        (r#""curve_exponent" "5" "custom_curve_exponent" "290""#, RIGHT, &[(0.257, 0.315), (0.608, 0.735)]),
    ];
    for (curve, radii, points) in measured {
        let mut rig = Rig::new(&stick(&format!(r#"{curve} {radii} "deadzone_shape" "0" "deadzone_enable_type" "2""#)));
        for &(raw, steam) in points {
            let ours = rig.hold(left(raw, 0.0), 2).left[0];
            assert!((ours - steam).abs() < 0.02, "{curve} at {raw}: Steam {steam}, Water {ours}");
        }
    }
}

#[test]
fn curves_anti_deadzone_scale_and_inversion() {
    let raw = r#""deadzone_enable_type" "0""#;
    let at_half = |settings: &str| Rig::new(&stick(&format!("{raw} {settings}"))).hold(left(0.5, 0.0), 2).left[0];
    near(at_half(r#""curve_exponent" "0""#), 0.5);
    assert!(at_half(r#""curve_exponent" "1""#) > 0.5);
    assert!(at_half(r#""curve_exponent" "2""#) < 0.5);
    assert!(at_half(r#""curve_exponent" "4""#) < at_half(r#""curve_exponent" "3""#));
    // 200 on the custom slider is a straight line, 100 is Relaxed.
    near(at_half(r#""curve_exponent" "5" "custom_curve_exponent" "200""#), 0.5);
    near(at_half(r#""curve_exponent" "5" "custom_curve_exponent" "100""#), 1.0 / 3.0);
    near(at_half(r#""anti_deadzone" "6553""#), 0.6);
    near(at_half(r#""sensitivity_horiz_scale" "50" "invert_x" "1""#), -0.25);
    // Per axis a curve bends the direction, circular keeps it.
    let angle = |style: &str| {
        let [x, y] = Rig::new(&stick(&format!(r#"{raw} "curve_exponent" "3" "acceleration_axis_style" "{style}""#))).hold(left(0.6, 0.3), 2).left;
        y / x
    };
    near(angle("0"), 0.3966);
    near(angle("1"), 0.5);
}

#[test]
fn without_a_layout_the_pad_is_itself() {
    let mut rig = Rig::new(r#""controller_mappings" { "version" "3" }"#);
    let pad = PadInput { buttons: 0xf3ff, left: [1.0, 0.0], right: [0.0, -1.0], triggers: [1.0, 0.05], ..Default::default() };
    let out = rig.hold(pad, 4);
    assert_eq!((out.buttons, out.left, out.right, out.triggers), (0xf3ff, [1.0, 0.0], [0.0, -1.0], [1.0, 0.0]));
    assert!(!rig.engine.layout().uses_keyboard_or_mouse());
}

#[test]
fn water_bindings_go_on_top() {
    let mut doc = LayoutDocument::parse(STICKS).unwrap();
    doc.set_binding(Control::A, &Output::Pad(Control::B));
    doc.set_binding(Control::RightStick, &Output::Pad(Control::LeftStick));
    doc.set_binding(Control::LT, &Output::Key(0x20));
    let mut rig = Rig::new(&doc.write());
    assert_eq!(rig.press(A, 4).buttons, B);
    // Moved to the other stick with the response from the layout.
    near(rig.hold(PadInput { right: [0.5, 0.0], ..Default::default() }, 2).left[0], 0.25);
    let out = rig.hold(PadInput { triggers: [1.0, 0.0], ..Default::default() }, 4);
    assert_eq!((out.triggers[0], out.keys.contains(&0x20)), (0.0, true));
}

#[test]
fn long_and_double_press_hold_back_the_full_press() {
    let text = buttons(r#""button_a" { "activators" {
        "Full_Press" { "bindings" { "binding" "xinput_button A" } }
        "Long_Press" { "bindings" { "binding" "xinput_button B" } "settings" { "long_press_time" "400" } }
        "Double_Press" { "bindings" { "binding" "xinput_button Y" } "settings" { "double_tap_time" "200" } } } }"#);
    let mut rig = Rig::new(&text);
    // Held: nothing until the long press, which then replaces the full press.
    assert!(rig.collect(PadInput { buttons: A, ..Default::default() }, 390).iter().all(|o| o.buttons == 0));
    assert_eq!(rig.press(A, 20).buttons, B);
    assert!(rig.collect(PadInput::default(), 600).iter().all(|o| o.buttons & A == 0));
    // A tap counts once no second one can follow.
    rig.press(A, 50);
    assert_eq!(rig.press(0, 100).buttons, 0);
    assert!(rig.collect(PadInput::default(), 100).iter().any(|o| o.buttons == A));
    assert_eq!(rig.press(0, 200).buttons, 0);
    // Two taps.
    rig.press(A, 50);
    rig.press(0, 50);
    assert_eq!(rig.press(A, 50).buttons, Y);
    assert!(rig.collect(PadInput::default(), 600).iter().all(|o| o.buttons & A == 0));
}

#[test]
fn toggle_turbo_and_delays() {
    let one = |settings: &str| buttons(&format!(r#""button_a" {{ "activators" {{ "Full_Press" {{ "bindings" {{ "binding" "key_press LEFT_SHIFT" }} "settings" {{ {settings} }} }} }} }}"#));
    let mut rig = Rig::new(&one(r#""toggle" "1""#));
    assert!(rig.engine.layout().uses_keyboard_or_mouse());
    rig.press(A, 20);
    assert!(rig.press(0, 500).keys.contains(&0x10));
    rig.press(A, 20);
    assert!(rig.press(0, 20).keys.is_empty());

    let mut rig = Rig::new(&one(r#""hold_repeats" "1" "repeat_rate" "100""#));
    let out = rig.collect(PadInput { buttons: A, ..Default::default() }, 1000);
    let presses = out.windows(2).filter(|w| w[0].keys.is_empty() && !w[1].keys.is_empty()).count();
    assert!((8..=10).contains(&presses), "{presses}");

    let mut rig = Rig::new(&one(r#""delay_start" "100" "delay_end" "100""#));
    assert!(rig.press(A, 90).keys.is_empty());
    assert!(!rig.press(A, 20).keys.is_empty());
    assert!(!rig.press(0, 90).keys.is_empty());
    assert!(rig.press(0, 20).keys.is_empty());
}

const SETS: &str = r#""controller_mappings" {
  "actions" { "Default" { } "Second" { } } "action_layers" { "Layer" { "parent_set_name" "Default" } }
  "group" { "id" "0" "mode" "four_buttons" "inputs" {
    "button_a" { "activators" { "Full_Press" { "bindings" { "binding" "xinput_button A" } } } }
    "button_b" { "activators" { "Full_Press" { "bindings" { "binding" "xinput_button B" } } } }
    "button_x" { "activators" { "Full_Press" { "bindings" { "binding" "controller_action hold_layer 3 0 0" } } } }
    "button_y" { "activators" { "Start_Press" { "bindings" { "binding" "controller_action CHANGE_PRESET 2 1 1" } } } } } }
  "group" { "id" "1" "mode" "four_buttons" "inputs" {
    "button_a" { "activators" { "Full_Press" { "bindings" { "binding" "xinput_button X" } } } }
    "button_y" { "activators" { "Start_Press" { "bindings" { "binding" "controller_action CHANGE_PRESET 1 1 1" } } } } } }
  "group" { "id" "2" "mode" "four_buttons" "inputs" {
    "button_a" { "activators" { "Full_Press" { "bindings" { "binding" "xinput_button Y" } } } } } }
  "group" { "id" "3" "mode" "switches" "inputs" {
    "left_bumper" { "activators" { "Full_Press" { "bindings" { "binding" "mode_shift right_joystick 5" } } } } } }
  "group" { "id" "4" "mode" "joystick_move" }
  "group" { "id" "5" "mode" "dpad" "inputs" {
    "dpad_north" { "activators" { "Full_Press" { "bindings" { "binding" "key_press W" } } } }
    "dpad_east" { "activators" { "Full_Press" { "bindings" { "binding" "key_press D" } } } } } }
  "preset" { "id" "0" "name" "Default" "group_source_bindings" { "0" "button_diamond active" "3" "switch active" "4" "right_joystick active" "5" "right_joystick active modeshift" } }
  "preset" { "id" "1" "name" "Second" "group_source_bindings" { "1" "button_diamond active" } }
  "preset" { "id" "2" "name" "Layer" "group_source_bindings" { "2" "button_diamond active" } }
}"#;

#[test]
fn action_sets_and_layers() {
    let mut rig = Rig::new(SETS);
    assert_eq!(rig.engine.layout().unsupported().collect::<Vec<_>>(), Vec::<&str>::new());
    assert_eq!(rig.press(A, 4).buttons, A);
    rig.press(0, 50);
    // The layer changes A and leaves B alone.
    rig.press(X, 10);
    assert_eq!(rig.press(X | A | B, 10).buttons, Y | B);
    // The press that began on the layer keeps it until it ends.
    assert_eq!(rig.press(A, 10).buttons, Y);
    rig.press(0, 50);
    assert_eq!(rig.press(A, 10).buttons, A);
    rig.press(0, 50);
    // Holding the button that switches sets doesn't switch back and forth.
    rig.press(Y, 200);
    assert_eq!(rig.press(Y | A, 10).buttons, X);
    rig.press(0, 50);
    rig.press(Y, 50);
    rig.press(0, 50);
    assert_eq!(rig.press(A, 10).buttons, A);
}

#[test]
fn mode_shift_swaps_a_stick_for_keys() {
    let mut rig = Rig::new(SETS);
    let push = |buttons, right| PadInput { buttons, right, ..Default::default() };
    near(rig.hold(push(0, [1.0, 0.0]), 4).right[0], 1.0);
    let out = rig.hold(push(LB, [1.0, 0.0]), 10);
    assert_eq!((out.right, out.keys), ([0.0; 2], [b'D'.into()].into()));
    assert_eq!(rig.hold(push(LB, [0.7, 0.7]), 10).keys, [b'D'.into(), b'W'.into()].into());
    let out = rig.hold(push(0, [1.0, 0.0]), 10);
    assert_eq!((out.right[0], out.keys.len()), (1.0, 0));
}

#[test]
fn chords_need_their_partner() {
    // Bit 3 of the mask is the left bumper.
    let mut rig = Rig::new(&buttons(r#""button_a" { "activators" {
        "Full_Press" { "bindings" { "binding" "xinput_button A" } }
        "chord" { "bindings" { "binding" "xinput_button Y" } "settings" { "gyro_ratchet_button_mask" "8" } } } }"#));
    assert_eq!(rig.press(A, 4).buttons, A);
    rig.press(0, 50);
    assert_eq!(rig.press(A | LB, 4).buttons, Y);
}

#[test]
fn mouse_from_sticks_gyro_and_trackpads() {
    let text = r#""controller_mappings" {
        "group" { "id" "0" "mode" "joystick_mouse" "settings" { "deadzone_enable_type" "0" } }
        "group" { "id" "1" "mode" "absolute_mouse" }
        "group" { "id" "2" "mode" "gyro_to_mouse" "settings" { "gyro_ratchet_button_mask" "8" } }
        "preset" { "id" "0" "name" "Default" "group_source_bindings" { "0" "right_joystick active" "1" "center_trackpad active" "2" "gyro active" } } }"#;
    let mut rig = Rig::new(text);
    let total = |out: Vec<PadOutput>| out.iter().fold([0.0, 0.0], |t, o| [t[0] + o.motion[0], t[1] + o.motion[1]]);
    rig.press(0, 2);
    let [x, y] = total(rig.collect(PadInput { right: [1.0, 0.5], ..Default::default() }, 100));
    assert!(x > 100.0 && y < 0.0, "{x} {y}");
    let gyro = |buttons| PadInput { buttons, gyro: Some([0.0, -1.0, 0.0]), ..Default::default() };
    assert_eq!(total(rig.collect(gyro(0), 100)), [0.0, 0.0]);
    assert!(total(rig.collect(gyro(LB), 100))[0] > 20.0);
    let finger = |x| PadInput { touch: [Touch { down: true, x, y: 0.5, ..Default::default() }, Touch::default()], ..Default::default() };
    // Landing on the pad doesn't move the pointer, sliding does.
    assert_eq!(total(rig.collect(finger(0.2), 20)), [0.0, 0.0]);
    assert!(total(rig.collect(finger(0.4), 20))[0] > 100.0);
}

#[test]
fn names_what_it_cannot_do() {
    let text = r#""controller_mappings" {
        "group" { "id" "0" "mode" "mouse_region" }
        "group" { "id" "1" "mode" "flickstick" }
        "group" { "id" "2" "mode" "switches" "inputs" { "button_menu" { "activators" { "Full_Press" { "bindings" { "binding" "controller_action toggle_magnifier" } } } } } }
        "preset" { "id" "0" "name" "Default" "group_source_bindings" { "0" "left_trackpad active" "1" "right_joystick inactive" "2" "switch active" } } }"#;
    let layout = Layout::compile(&LayoutDocument::parse(text).unwrap());
    // The inactive flick stick isn't missed.
    assert_eq!(layout.unsupported().collect::<Vec<_>>(), ["command \"controller_action toggle_magnifier\"", "mode \"mouse_region\" on the left trackpad"]);
}

/// A right trigger whose soft pull is X and whose full pull is Y.
fn two_stage(style: u8) -> Rig {
    let input = |name, button| format!(r#""{name}" {{ "activators" {{ "Full_Press" {{ "bindings" {{ "binding" "xinput_button {button}" }} }} }} }}"#);
    Rig::new(&format!(r#""controller_mappings" {{ "group" {{ "id" "0" "mode" "trigger" "inputs" {{ {} {} }}
        "settings" {{ "adaptive_threshold" "{style}" "output_trigger" "0" "edge_binding_radius" "8000" }} }}
        "preset" {{ "id" "0" "name" "Default" "group_source_bindings" {{ "0" "right_trigger active" }} }} }}"#,
        input("edge", "X"), input("click", "Y")))
}

fn pull(rig: &mut Rig, value: f32, ms: u64) -> u16 {
    rig.hold(PadInput { triggers: [0.0, value], ..Default::default() }, ms).buttons
}

#[test]
fn simple_and_hair_triggers() {
    let mut rig = two_stage(0);
    assert_eq!(pull(&mut rig, 0.2, 20), 0);
    assert_eq!(pull(&mut rig, 0.6, 20), X);
    assert_eq!(pull(&mut rig, 1.0, 20), X | Y);
    // A simple threshold holds until the trigger is back past it.
    assert_eq!(pull(&mut rig, 0.3, 20), X);
    assert_eq!(pull(&mut rig, 0.0, 20), 0);

    let mut rig = two_stage(1);
    assert_eq!(pull(&mut rig, 0.6, 20), X);
    // Letting off a little releases it, pulling again fires it, all above the threshold.
    assert_eq!(pull(&mut rig, 0.5, 20), 0);
    assert_eq!(pull(&mut rig, 0.45, 20), 0);
    assert_eq!(pull(&mut rig, 0.55, 20), X);
    assert_eq!(pull(&mut rig, 0.0, 20), 0);
}

#[test]
fn hip_fire_skips_the_soft_pull_of_a_quick_pull() {
    for style in [2, 3, 4, 5] {
        let mut rig = two_stage(style);
        assert_eq!(pull(&mut rig, 0.5, 20), 0, "undecided");
        assert_eq!(pull(&mut rig, 1.0, 500), Y, "style {style}");
        // Easing off afterwards doesn't bring the soft pull back.
        assert_eq!(pull(&mut rig, 0.5, 500), 0);
        assert_eq!(pull(&mut rig, 0.0, 20), 0);
        // A slow pull sends the soft one first.
        assert_eq!(pull(&mut rig, 0.5, 500), X);
        // Exclusive: the full pull is then shut out.
        assert_eq!(pull(&mut rig, 1.0, 20), if style == 5 { X } else { X | Y });
        assert_eq!(pull(&mut rig, 0.0, 100), 0);
        // Let go before it was decided, the soft pull is tapped.
        assert_eq!(pull(&mut rig, 0.5, 20), 0);
        assert_eq!(pull(&mut rig, 0.0, 20), X);
        assert_eq!(pull(&mut rig, 0.0, 100), 0);
    }
}

/// Turn the right stick by `degrees` from `from`, clockwise, a little at a time.
fn turn(rig: &mut Rig, from: f32, degrees: f32) -> Vec<PadOutput> {
    let steps = (degrees.abs() / 2.0) as usize;
    let mut out = Vec::new();
    for i in 0..=steps {
        let angle = (from + degrees * i as f32 / steps as f32).to_radians();
        out.extend(rig.collect(PadInput { right: [angle.sin(), angle.cos()], ..Default::default() }, 2));
    }
    out.extend(rig.collect(PadInput { right: [(from + degrees).to_radians().sin(), (from + degrees).to_radians().cos()], ..Default::default() }, 400));
    out
}

/// How often `button` was pressed.
fn presses(out: &[PadOutput], button: u16) -> usize {
    out.windows(2).filter(|w| w[0].buttons & button == 0 && w[1].buttons & button != 0).count()
}

fn wheel(inputs: &[(&str, &str)]) -> Rig {
    let inputs: String = inputs.iter().map(|(name, button)| format!(
        r#""{name}" {{ "activators" {{ "Full_Press" {{ "bindings" {{ "binding" "xinput_button {button}" }} }} }} }} "#)).collect();
    Rig::new(&format!(r#""controller_mappings" {{ "group" {{ "id" "0" "mode" "scrollwheel" "inputs" {{ {inputs} }} "settings" {{ "scroll_angle" "40" }} }}
        "preset" {{ "id" "0" "name" "Default" "group_source_bindings" {{ "0" "right_joystick active" }} }} }}"#))
}

#[test]
fn scroll_wheel_counts_notches_each_way() {
    let mut rig = wheel(&[("scroll_clockwise", "A"), ("scroll_counterclockwise", "B")]);
    assert_eq!(rig.engine.layout().unsupported().count(), 0);
    let out = turn(&mut rig, 0.0, 125.0);
    assert_eq!((presses(&out, A), presses(&out, B)), (3, 0));
    let out = turn(&mut rig, 125.0, -95.0);
    assert_eq!((presses(&out, A), presses(&out, B)), (0, 2));
    // The wheel is not the stick.
    assert!(out.iter().all(|o| o.right == [0.0, 0.0]));
    // Let go and take it up elsewhere: that is no turn.
    rig.hold(PadInput::default(), 20);
    let out = rig.collect(PadInput { right: [-1.0, 0.0], ..Default::default() }, 100);
    assert_eq!(presses(&out, A) + presses(&out, B), 0);
}

#[test]
fn scroll_wheel_steps_through_a_list() {
    let mut rig = wheel(&[("scroll_wheel_list_0", "A"), ("scroll_wheel_list_1", "B"), ("scroll_wheel_list_2", "X")]);
    let out = turn(&mut rig, 0.0, 165.0);
    // Four notches: the three items and round to the first again.
    assert_eq!((presses(&out, A), presses(&out, B), presses(&out, X)), (2, 1, 1));
    let out = turn(&mut rig, 165.0, -55.0);
    assert_eq!((presses(&out, A), presses(&out, X)), (0, 1));
}

#[test]
fn turbo_for_a_whole_group() {
    let text = r#""controller_mappings" { "group" { "id" "0" "mode" "four_buttons" "inputs" {
            "button_a" { "activators" { "Full_Press" { "bindings" { "binding" "xinput_button A" } } } } }
          "settings" { "hold_repeats" "1" "hold_repeat_inverval" "200" } }
        "preset" { "id" "0" "name" "Default" "group_source_bindings" { "0" "button_diamond active" } } }"#;
    let mut rig = Rig::new(text);
    let out = rig.collect(PadInput { buttons: A, ..Default::default() }, 1000);
    assert_eq!(presses(&out, A), 4);
}

#[test]
fn flick_stick_turns_to_where_it_points_and_then_with_it() {
    let text = r#""controller_mappings" { "group" { "id" "0" "mode" "flickstick" "settings" { "flickstick_rotation_sensitivity" "3600" } }
        "preset" { "id" "0" "name" "Default" "group_source_bindings" { "0" "right_joystick active" } } }"#;
    let mut rig = Rig::new(text);
    assert!(rig.engine.layout().uses_keyboard_or_mouse());
    assert_eq!(rig.engine.layout().unsupported().count(), 0);
    let moved = |out: Vec<PadOutput>| out.iter().map(|o| o.motion[0]).sum::<f32>();
    let stick = |x, y| PadInput { right: [x, y], ..Default::default() };
    // Already pushed out when the layout starts: no flick.
    assert_eq!(moved(rig.collect(stick(1.0, 0.0), 200)), 0.0);
    rig.hold(stick(0.0, 0.0), 20);
    // Flicked to the right: a quarter turn, ten pixels to the degree, and then it rests.
    assert!((moved(rig.collect(stick(1.0, 0.0), 300)) - 900.0).abs() < 1.0);
    // Turned on round to the back: another quarter turn.
    let mut total = 0.0;
    for step in 1..=45 {
        let angle = (90.0 + 2.0 * step as f32).to_radians();
        total += moved(rig.collect(stick(angle.sin(), angle.cos()), 2));
    }
    assert!((total - 900.0).abs() < 1.0, "{total}");
    // Letting go turns nothing back.
    assert_eq!(moved(rig.collect(stick(0.0, 0.0), 200)), 0.0);
    // Flicked to the left, the other way.
    assert!((moved(rig.collect(stick(-1.0, 0.0), 300)) + 900.0).abs() < 1.0);
}

/// A menu of four on the right stick: A, B, X and Y clockwise from the top.
fn menu(mode: &str, settings: &str) -> Rig {
    let inputs: String = ["A", "B", "X", "Y"].iter().enumerate().map(|(i, button)| format!(
        r#""touch_menu_button_{i}" {{ "activators" {{ "Full_Press" {{ "bindings" {{ "binding" "xinput_button {button}, Item {button}" }} }} }} }} "#)).collect();
    Rig::new(&format!(r#""controller_mappings" {{ "group" {{ "id" "0" "mode" "{mode}" "inputs" {{ {inputs} }} "settings" {{ {settings} }} }}
        "preset" {{ "id" "0" "name" "Default" "group_source_bindings" {{ "0" "right_joystick active" }} }} }}"#))
}

fn point(x: f32, y: f32, click: bool) -> PadInput {
    PadInput { right: [x, y], buttons: if click { 0x0080 } else { 0 }, ..Default::default() }
}

#[test]
fn radial_menu_shows_points_and_sends() {
    // Click.
    let mut rig = menu("radial_menu", "");
    assert_eq!(rig.engine.layout().unsupported().count(), 0);
    assert_eq!(rig.hold(point(0.0, 0.0, false), 20).menu, None);
    let out = rig.hold(point(1.0, 0.0, false), 20);
    let shown = out.menu.expect("a menu");
    assert_eq!((shown.kind, shown.selected), (MenuKind::Radial, Some(1)));
    assert_eq!(shown.items, ["Item A", "Item B", "Item X", "Item Y"]);
    assert_eq!((out.buttons, out.right), (0, [0.0, 0.0]));
    assert_eq!(rig.hold(point(1.0, 0.0, true), 100).buttons, B);
    assert_eq!(rig.hold(point(0.0, -1.0, false), 20).buttons, 0);
    assert_eq!(rig.hold(point(0.0, 0.0, false), 100), PadOutput::default());

    // On letting the stick go.
    let mut rig = menu("radial_menu", r#""touchmenu_button_fire_type" "2""#);
    assert_eq!(rig.hold(point(0.0, -1.0, false), 100).buttons, 0);
    assert_eq!(rig.hold(point(0.0, 0.0, false), 2).buttons, X);
    assert_eq!(rig.hold(point(0.0, 0.0, false), 100).buttons, 0);

    // For as long as it is pointed at.
    let mut rig = menu("radial_menu", r#""touchmenu_button_fire_type" "3""#);
    assert_eq!(rig.hold(point(-1.0, 0.0, false), 200).buttons, Y);
}

#[test]
fn hotbar_steps_along() {
    let mut rig = menu("hotbar", r#""scroll_wrap" "1""#);
    // Starting from the middle, one step for each push.
    assert_eq!(rig.hold(point(1.0, 0.0, false), 200).menu.unwrap().selected, Some(2));
    rig.hold(point(0.0, 0.0, false), 20);
    assert_eq!(rig.hold(point(1.0, 0.0, false), 20).menu.unwrap().selected, Some(3));
    rig.hold(point(0.0, 0.0, false), 20);
    assert_eq!(rig.hold(point(1.0, 0.0, false), 20).menu.unwrap().selected, Some(0));
    rig.hold(point(0.0, 0.0, false), 20);
    assert_eq!(rig.hold(point(0.0, 0.0, true), 100).buttons, A);
    assert!(rig.hold(point(0.0, 0.0, false), 1000).menu.is_some());
    assert_eq!(rig.hold(point(0.0, 0.0, false), 1000).menu, None);
}

#[test]
fn system_commands_are_asked_for_once() {
    let text = buttons(r#""button_a" { "activators" { "Full_Press" { "bindings" { "binding" "controller_action SCREENSHOT, , " } } } }"#);
    let mut rig = Rig::new(&text);
    let out = rig.collect(PadInput { buttons: A, ..Default::default() }, 500);
    assert_eq!(out.iter().flat_map(|o| &o.commands).copied().collect::<Vec<_>>(), [System::Screenshot]);
}

#[test]
fn typing_on_the_keyboard_keeps_the_game_still() {
    let text = buttons(r#""button_x" { "activators" { "Full_Press" { "bindings" { "binding" "controller_action SHOW_KEYBOARD, , " } } } }
        "button_a" { "activators" { "Full_Press" { "bindings" { "binding" "xinput_button A" } } } }"#);
    let mut rig = Rig::new(&text);
    let shown = rig.press(0x4000, 100).menu.expect("the keyboard");
    assert_eq!((shown.kind, shown.items.len()), (MenuKind::Keyboard, 45));
    assert_eq!(shown.items[shown.selected.unwrap()], "g");
    rig.press(0, 20);
    // One to the right, and type it.
    rig.press(0x0008, 20);
    rig.press(0, 20);
    let out = rig.press(A, 100);
    assert_eq!((out.buttons, out.keys.into_iter().collect::<Vec<_>>()), (0, vec![u16::from(b'H')]));
    assert!(rig.press(0, 100).keys.is_empty());
    // B closes it, and the button that did so doesn't reach the game.
    let out = rig.press(0x2000, 100);
    assert_eq!((out.menu, out.buttons), (None, 0));
    rig.press(0, 20);
    assert_eq!(rig.press(A, 100).buttons, A);
}

#[test]
fn guide_button_chords_take_over_while_held() {
    let layout = |text: &str| Arc::new(Layout::compile(&LayoutDocument::parse(text).unwrap()));
    let mut rig = Rig::new(&buttons(r#""button_a" { "activators" { "Full_Press" { "bindings" { "binding" "xinput_button A" } } } }"#));
    rig.engine.set_chords(Some(layout(&buttons(r#""button_a" { "activators" { "Full_Press" { "bindings" { "binding" "key_press F5" } } } }
        "button_x" { "activators" { "Full_Press" { "bindings" { "binding" "controller_action SHOW_KEYBOARD" } } } }"#))));
    const GUIDE: u16 = 0x0400;
    let out = rig.press(GUIDE | A, 100);
    assert_eq!((out.buttons, out.keys.into_iter().collect::<Vec<_>>()), (0, vec![0x74]));
    // Still held after the guide button: not a press of its own.
    let out = rig.press(A, 100);
    assert_eq!((out.buttons, out.keys.len()), (0, 0));
    rig.press(0, 20);
    assert_eq!(rig.press(A, 100).buttons, A);
    rig.press(0, 20);
    // A keyboard opened by a chord stays.
    rig.press(GUIDE | 0x4000, 100);
    assert_eq!(rig.press(0, 100).menu.expect("the keyboard").kind, MenuKind::Keyboard);
    assert_eq!(rig.press(0x2000, 100).menu, None);
}

#[test]
fn directional_swipes_on_a_trackpad() {
    let input = |name, button| format!(r#""{name}" {{ "activators" {{ "Full_Press" {{ "bindings" {{ "binding" "xinput_button {button}" }} }} }} }}"#);
    let mut rig = Rig::new(&format!(r#""controller_mappings" {{ "group" {{ "id" "0" "mode" "2dscroll" "inputs" {{ {} {} }} }}
        "preset" {{ "id" "0" "name" "Default" "group_source_bindings" {{ "0" "right_trackpad active" }} }} }}"#,
        input("dpad_east", "B"), input("dpad_north", "Y")));
    assert_eq!(rig.engine.layout().unsupported().count(), 0);
    let finger = |x, y| PadInput { touch: [Touch::default(), Touch { down: true, click: false, x, y }], two_trackpads: true, ..Default::default() };
    let mut out = Vec::new();
    for step in 0..=20 {
        out.extend(rig.collect(finger(0.2 + 0.03 * step as f32, 0.5), 4));
    }
    out.extend(rig.collect(finger(0.8, 0.5), 200));
    assert_eq!((presses(&out, B), presses(&out, Y)), (2, 0));
}
