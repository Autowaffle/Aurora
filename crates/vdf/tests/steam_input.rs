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
    near(out.triggers[0], (0.95 - 0.04) / 0.93);
    assert_eq!(out.triggers[1], 0.0);
}

#[test]
fn deadzone_source_and_shape() {
    // Off means raw, "controller preference" means the calibration of the controller.
    near(Rig::new(&stick(r#""deadzone_enable_type" "0" "deadzone_inner_radius" "9000""#)).hold(left(0.05, 0.0), 2).left[0], 0.05);
    assert_eq!(Rig::new(&stick(r#""deadzone_enable_type" "1""#)).hold(left(0.14, 0.0), 2).left[0], 0.0);
    // The controller's own deadzone also puts the stick at its edge early.
    near(Rig::new(&stick("")).hold(left(0.5075, 0.0), 2).left[0], 0.5);
    near(Rig::new(&stick("")).hold(left(0.87, 0.0), 2).left[0], 1.0);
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
        "group" { "id" "0" "mode" "2dscroll" }
        "group" { "id" "1" "mode" "flickstick" }
        "group" { "id" "2" "mode" "switches" "inputs" { "button_menu" { "activators" { "Full_Press" { "bindings" { "binding" "controller_action toggle_magnifier" } } } } } }
        "preset" { "id" "0" "name" "Default" "group_source_bindings" { "0" "gyro active" "1" "right_joystick inactive" "2" "switch active" } } }"#;
    let layout = Layout::compile(&LayoutDocument::parse(text).unwrap());
    // The inactive flick stick isn't missed.
    assert_eq!(layout.unsupported().collect::<Vec<_>>(), ["command \"controller_action toggle_magnifier\"", "mode \"2dscroll\" on the gyro"]);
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
    assert_eq!(pull(&mut rig, 0.45, 20), 0);
    assert_eq!(pull(&mut rig, 0.42, 20), 0);
    assert_eq!(pull(&mut rig, 0.6, 20), X);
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
    // Sweeping is smoothed a little unless the layout says otherwise.
    total += moved(rig.collect(stick(0.0, -1.0), 300));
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
    // The first entry is the middle; the other three go round from the top.
    // A stick's radial menu that names nothing sends as the stick is let go.
    let mut rig = menu("radial_menu", "");
    assert_eq!(rig.hold(point(0.0, 1.0, false), 100).buttons, 0);
    assert_eq!(rig.hold(point(0.0, 0.0, false), 2).buttons, B);
    // Click.
    let mut rig = menu("radial_menu", r#""touchmenu_button_fire_type" "0""#);
    assert_eq!(rig.engine.layout().unsupported().count(), 0);
    assert_eq!(rig.hold(point(0.0, 0.0, false), 20).menu, None);
    let out = rig.hold(point(0.0, 1.0, false), 20);
    let shown = out.menu.expect("a menu");
    assert_eq!((shown.kind, shown.selected), (MenuKind::Radial, Some(1)));
    assert_eq!(shown.items, ["Item A", "Item B", "Item X", "Item Y"]);
    assert_eq!((out.buttons, out.right), (0, [0.0, 0.0]));
    assert_eq!(rig.hold(point(0.0, 1.0, true), 100).buttons, B);
    assert_eq!(rig.hold(point(0.87, -0.5, false), 20).buttons, 0);
    assert_eq!(rig.hold(point(0.0, 0.0, false), 200), PadOutput::default());

    // On letting the stick go, and held as long as Steam holds it.
    let mut rig = menu("radial_menu", r#""touchmenu_button_fire_type" "2""#);
    assert_eq!(rig.hold(point(-0.87, -0.5, false), 100).buttons, 0);
    assert_eq!(rig.hold(point(0.0, 0.0, false), 2).buttons, Y);
    assert_eq!(rig.hold(point(0.0, 0.0, false), 120).buttons, Y);
    assert_eq!(rig.hold(point(0.0, 0.0, false), 40).buttons, 0);

    // Passing through the middle on the way back keeps the ring's pick.
    assert_eq!(rig.hold(point(-0.87, -0.5, false), 100).buttons, 0);
    assert_eq!(rig.hold(point(-0.2, -0.1, false), 20).menu.unwrap().selected, Some(3));
    assert_eq!(rig.hold(point(0.0, 0.0, false), 2).buttons, Y);
    rig.hold(point(0.0, 0.0, false), 200);
    // Staying there picks the middle, as a push that never leaves it does.
    rig.hold(point(-0.87, -0.5, false), 100);
    assert_eq!(rig.hold(point(-0.2, -0.1, false), 200).menu.unwrap().selected, Some(0));
    assert_eq!(rig.hold(point(0.0, 0.0, false), 2).buttons, A);
    rig.hold(point(0.0, 0.0, false), 200);
    assert_eq!(rig.hold(point(0.3, 0.0, false), 10).menu.unwrap().selected, Some(0));

    // For as long as it is pointed at.
    let mut rig = menu("radial_menu", r#""touchmenu_button_fire_type" "3""#);
    assert_eq!(rig.hold(point(-0.87, -0.5, false), 200).buttons, Y);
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

mod editing {
    use vdf::controller::{Control, LayoutDocument, Output};
    use vdf::steam_input::editor::{self, Part};
    use vdf::steam_input::{Engine, Layout, PadInput, Preferences};

    const LAYOUT: &str = r#""controller_mappings" {
        "actions" { "Default" { "title" "Driving" } }
        "action_layers" { "Aim" { "title" "Aim" } }
        "group" { "id" "0" "mode" "joystick_move" "settings" { "curve_exponent" "3" "deadzone_inner_radius" "3000" }
            "inputs" { "click" { "activators" { "Full_Press" { "bindings" { "binding" "xinput_button JOYSTICK_LEFT" } } } } } }
        "group" { "id" "1" "mode" "trigger" }
        "preset" { "id" "1" "name" "Aim" "group_source_bindings" { } }
        "preset" { "id" "0" "name" "Default" "group_source_bindings" { "0" "joystick active" "1" "left_trigger active" } }
    }"#;

    fn run(doc: &LayoutDocument, pad: PadInput) -> vdf::steam_input::PadOutput {
        let mut engine = Engine::new(std::sync::Arc::new(Layout::compile(doc)));
        let preferences = Preferences { left_deadzone: 0.0, right_deadzone: 0.0, trigger_threshold: 0.0 };
        engine.step(&pad, &preferences, std::time::Duration::ZERO)
    }

    #[test]
    fn sets_are_listed_in_steams_order_with_their_titles() {
        let doc = LayoutDocument::parse(LAYOUT).unwrap();
        let sets = editor::sets(&doc);
        assert_eq!(sets.iter().map(|s| (s.title.as_str(), s.layer)).collect::<Vec<_>>(), [("Driving", false), ("Aim", true)]);
        assert_eq!(editor::mode(&doc, 0, Part::LeftStick).as_deref(), Some("joystick_move"));
        assert_eq!(editor::mode(&doc, 1, Part::LeftStick), None);
    }

    #[test]
    fn a_changed_setting_is_what_the_engine_runs_after_saving() {
        let mut doc = LayoutDocument::parse(LAYOUT).unwrap();
        let half = PadInput { left: [0.5, 0.0], ..Default::default() };
        let wide = run(&doc, half).left[0];
        editor::set_setting(&mut doc, 0, Part::LeftStick, "curve_exponent", Some("0"));
        editor::set_setting(&mut doc, 0, Part::LeftStick, "deadzone_inner_radius", None);
        let saved = LayoutDocument::parse(&doc.write()).unwrap();
        let linear = run(&saved, half).left[0];
        assert!((linear - 0.5).abs() < 0.001, "{linear}");
        assert!(wide < 0.3, "{wide}");
        assert_eq!(editor::response(&saved, 0, Part::LeftStick).stick([0.5, 0.0], 0.0), [linear, 0.0]);
    }

    #[test]
    fn each_mode_keeps_its_settings_and_the_click() {
        let mut doc = LayoutDocument::parse(LAYOUT).unwrap();
        editor::set_mode(&mut doc, 0, Part::LeftStick, "dpad");
        let up = PadInput { left: [0.0, 1.0], buttons: 0x0040, ..Default::default() };
        let out = run(&LayoutDocument::parse(&doc.write()).unwrap(), up);
        assert_eq!(out.buttons, 0x0001 | 0x0040, "d-pad up and the stick click");
        assert_eq!(out.left, [0.0, 0.0]);
        editor::set_mode(&mut doc, 0, Part::LeftStick, "joystick_move");
        assert_eq!(editor::number(&doc, 0, Part::LeftStick, "curve_exponent"), Some(3.0));
        let out = run(&doc, up);
        assert_eq!(out.buttons, 0x0040);
        assert!(out.left[1] > 0.9);
    }

    #[test]
    fn a_part_the_set_left_alone_can_be_given_a_mode() {
        let mut doc = LayoutDocument::parse(LAYOUT).unwrap();
        editor::set_mode(&mut doc, 0, Part::RightStick, "joystick_move");
        editor::set_setting(&mut doc, 0, Part::RightStick, "invert_x", Some("1"));
        let out = run(&doc, PadInput { right: [1.0, 0.0], ..Default::default() });
        assert!(out.right[0] < -0.9);
    }

    #[test]
    fn plain_remaps_get_a_gamepad_to_edit() {
        let mut doc = LayoutDocument::automatic();
        doc.set_binding(Control::A, &Output::Pad(Control::B));
        let full = editor::editable(&doc);
        assert_eq!(editor::sets(&full).len(), 1);
        assert_eq!(editor::mode(&full, 0, Part::LeftStick).as_deref(), Some("joystick_move"));
        assert_eq!(full.overrides().count(), 1);
    }
}

mod binding {
    use vdf::controller::{Control, LayoutDocument, Output};
    use vdf::steam_input::editor::{self, Command, Press};
    use vdf::steam_input::{Engine, Layout, PadInput, PadOutput, Preferences, System};

    fn plain() -> LayoutDocument {
        editor::editable(&LayoutDocument::automatic())
    }

    /// Run `doc` through presses of (buttons, at this millisecond).
    fn run(doc: &LayoutDocument, steps: &[(u16, u64)]) -> Vec<PadOutput> {
        let saved = LayoutDocument::parse(&doc.write()).unwrap();
        let mut engine = Engine::new(std::sync::Arc::new(Layout::compile(&saved)));
        let preferences = Preferences { left_deadzone: 0.0, right_deadzone: 0.0, trigger_threshold: 0.0 };
        steps.iter().map(|&(buttons, at)| {
            let pad = PadInput { buttons, ..Default::default() };
            engine.step(&pad, &preferences, std::time::Duration::from_millis(at))
        }).collect()
    }

    const A: u16 = 0x1000;
    const B: u16 = 0x2000;

    fn press(command: Command) -> Press {
        Press::new(&editor::command_text(&command))
    }

    #[test]
    fn every_output_survives_being_written_as_steam_writes_it() {
        let outputs = [
            Output::Unassigned, Output::Pad(Control::A), Output::Pad(Control::LB), Output::Pad(Control::RT),
            Output::Pad(Control::L3), Output::Pad(Control::Back), Output::Pad(Control::Up), Output::Key(0x20), Output::Key(0x57),
            Output::Key(0x70), Output::Key(0x10), Output::MouseButton(1), Output::MouseButton(5), Output::Wheel(-1),
        ];
        for output in outputs {
            let command = Command::Output(output);
            assert_eq!(editor::parse_command(&editor::command_text(&command)), command);
        }
        for command in [Command::Screenshot, Command::Keyboard, Command::QuitGame, Command::HoldLayer(1), Command::AddLayer(0),
            Command::RemoveLayer(2), Command::ChangeSet(3), Command::NextSet, Command::PreviousSet] {
            assert_eq!(editor::parse_command(&editor::command_text(&command)), command);
        }
    }

    #[test]
    fn a_long_press_can_be_added_to_a_button() {
        let mut doc = plain();
        let mut presses = editor::presses(&doc, 0, "button_diamond", "button_a");
        assert_eq!(presses.len(), 1);
        let mut long = press(Command::Output(Output::Pad(Control::B)));
        long.set_kind("Long_Press");
        long.set("long_press_time", Some("200"));
        presses.push(long);
        editor::set_presses(&mut doc, 0, "button_diamond", "button_a", &presses);
        let out = run(&doc, &[(A, 0), (A, 250)]);
        assert_eq!(out[1].buttons & B, B);
        assert_eq!(editor::presses(&doc, 0, "button_diamond", "button_a")[1].number("long_press_time"), Some(200.0));
    }

    #[test]
    fn water_remaps_move_into_the_layout_when_edited() {
        let mut doc = LayoutDocument::automatic();
        doc.set_binding(Control::A, &Output::Pad(Control::B));
        let mut doc = editor::editable(&doc);
        let mut presses = editor::presses(&doc, 0, "button_diamond", "button_a");
        assert_eq!(editor::parse_command(&presses[0].commands()[0]), Command::Output(Output::Pad(Control::B)));
        presses[0].set_commands(&[editor::command_text(&Command::Screenshot)]);
        editor::set_presses(&mut doc, 0, "button_diamond", "button_a", &presses);
        assert_eq!(doc.overrides().count(), 0);
        let out = run(&doc, &[(A, 0)]);
        assert_eq!((out[0].buttons, out[0].commands.as_slice()), (0, [System::Screenshot].as_slice()));
    }

    #[test]
    fn a_new_layer_can_be_held_and_bound() {
        let mut doc = plain();
        let layer = editor::add_set(&mut doc, "Aim", true, 0);
        assert_eq!(editor::sets(&doc)[layer].title, "Aim");
        assert!(editor::sets(&doc)[layer].layer);
        editor::set_presses(&mut doc, 0, "switch", "left_bumper", &[press(Command::HoldLayer(layer))]);
        editor::set_presses(&mut doc, layer, "button_diamond", "button_a", &[press(Command::Output(Output::Pad(Control::Y)))]);
        let out = run(&doc, &[(0x0100, 0), (0x0100 | A, 10), (0, 20), (A, 30)]);
        assert_eq!(out[1].buttons, 0x8000);
        assert_eq!(out[3].buttons, A);
    }

    #[test]
    fn a_new_set_starts_as_a_copy_and_removing_one_renumbers_commands() {
        let mut doc = plain();
        let driving = editor::add_set(&mut doc, "Driving", false, 0);
        let aim = editor::add_set(&mut doc, "Aim", true, 0);
        assert_eq!(editor::presses(&doc, driving, "button_diamond", "button_a").len(), 1);
        editor::rename_set(&mut doc, driving, "Flying");
        assert_eq!(editor::sets(&doc)[driving].title, "Flying");
        editor::set_presses(&mut doc, 0, "switch", "left_bumper", &[press(Command::HoldLayer(aim))]);
        editor::set_presses(&mut doc, 0, "switch", "right_bumper", &[press(Command::ChangeSet(driving))]);

        editor::remove_set(&mut doc, driving);
        let sets = editor::sets(&doc);
        assert_eq!(sets.iter().map(|s| s.title.as_str()).collect::<Vec<_>>(), ["Default", "Aim"]);
        let held = editor::presses(&doc, 0, "switch", "left_bumper");
        assert_eq!(editor::parse_command(&held[0].commands()[0]), Command::HoldLayer(1));
        assert!(editor::presses(&doc, 0, "switch", "right_bumper")[0].commands().is_empty());
        LayoutDocument::parse(&doc.write()).unwrap();
        editor::remove_set(&mut doc, 0);
        assert_eq!(editor::sets(&doc).len(), 2, "the last action set stays");
    }
}

#[test]
fn a_layout_can_carry_its_own_vibration_choice() {
    use vdf::steam_input::{Layout, editor};
    let mut doc = vdf::controller::LayoutDocument::automatic();
    assert_eq!(Layout::compile(&doc).rumble(), None);
    editor::set_rumble(&mut doc, Some(false));
    for doc in [doc.clone(), editor::editable(&doc)] {
        assert_eq!(Layout::compile(&doc).rumble(), Some(false));
    }
    editor::set_rumble(&mut doc, None);
    assert_eq!(Layout::compile(&doc).rumble(), None);
}

/// A right trigger with a soft press on its full pull's input.
fn soft_press(settings: &str) -> Rig {
    Rig::new(&format!(r#""controller_mappings" {{ "group" {{ "id" "0" "mode" "trigger" "inputs" {{
            "click" {{ "activators" {{
                "Full_Press" {{ "bindings" {{ "binding" "xinput_button Y" }} }}
                "Soft_Press" {{ "bindings" {{ "binding" "xinput_button X" }} "settings" {{ {settings} }} }}
            }} }} }} "settings" {{ "output_trigger" "0" }} }}
        "preset" {{ "id" "0" "name" "Default" "group_source_bindings" {{ "0" "right_trigger active" }} }} }}"#))
}

#[test]
fn a_soft_press_has_its_own_threshold() {
    let mut rig = soft_press(r#""activation_threshold" "16384""#);
    assert_eq!(pull(&mut rig, 0.4, 20), 0);
    assert_eq!(pull(&mut rig, 0.6, 20), X);
    assert_eq!(pull(&mut rig, 1.0, 20), X | Y);
    assert_eq!(pull(&mut rig, 0.3, 20), 0);
}

#[test]
fn soft_press_styles_work_as_the_trigger_styles_do() {
    // Hair trigger: easing off lets go, pulling again presses.
    let mut rig = soft_press(r#""activation_threshold" "8000" "soft_press_sytle" "1""#);
    assert_eq!(pull(&mut rig, 0.7, 20), X);
    assert_eq!(pull(&mut rig, 0.55, 20), 0);
    assert_eq!(pull(&mut rig, 0.72, 20), X);
    // Hip fire: a quick pull to the end skips the soft press.
    let mut rig = soft_press(r#""activation_threshold" "8000" "soft_press_sytle" "3""#);
    assert_eq!(pull(&mut rig, 0.5, 20), 0);
    assert_eq!(pull(&mut rig, 1.0, 400), Y);
    // A slow one sends it, and the full press on top.
    assert_eq!(pull(&mut rig, 0.0, 100), 0);
    assert_eq!(pull(&mut rig, 0.5, 400), X);
    assert_eq!(pull(&mut rig, 1.0, 20), X | Y);
    // Exclusive: once the soft press is in, the full one stays out.
    let mut rig = soft_press(r#""activation_threshold" "8000" "soft_press_sytle" "5""#);
    assert_eq!(pull(&mut rig, 0.5, 400), X);
    assert_eq!(pull(&mut rig, 1.0, 20), X);
}

#[test]
fn an_inverted_soft_press_is_on_below_its_threshold() {
    let mut rig = soft_press(r#""activation_threshold" "16384" "edge_binding_invert" "1""#);
    assert_eq!(pull(&mut rig, 0.2, 20), X);
    assert_eq!(pull(&mut rig, 0.8, 20), 0);
}

#[test]
fn a_soft_press_on_a_button_is_its_press() {
    let mut rig = Rig::new(&buttons(r#""button_a" { "activators" { "Soft_Press" { "bindings" { "binding" "xinput_button X" } } } }"#));
    assert_eq!(rig.press(A, 20).buttons, X);
    assert_eq!(rig.press(0, 20).buttons, 0);
}

/// A flick stick on the right, ten pixels to the degree.
fn flick(settings: &str) -> Rig {
    Rig::new(&format!(r#""controller_mappings" {{ "group" {{ "id" "0" "mode" "flickstick"
            "settings" {{ "flickstick_rotation_sensitivity" "3600" {settings} }} }}
        "preset" {{ "id" "0" "name" "Default" "group_source_bindings" {{ "0" "right_joystick active" }} }} }}"#))
}

/// The degrees turned while the right stick points `angle` degrees from ahead, from rest.
fn flicked(rig: &mut Rig, angle: f32, ms: u64) -> f32 {
    rig.hold(PadInput::default(), 20);
    pointed(rig, angle, ms)
}

fn pointed(rig: &mut Rig, angle: f32, ms: u64) -> f32 {
    let (x, y) = angle.to_radians().sin_cos();
    rig.collect(PadInput { right: [x, y], ..Default::default() }, ms).iter().map(|o| o.motion[0] / 10.0).sum()
}

#[test]
fn flicks_snap_to_the_chosen_angles() {
    for (mode, from, to) in [("1", 100.0, 180.0), ("2", 100.0, 90.0), ("3", 100.0, 120.0), ("4", 100.0, 90.0), ("4", -120.0, -135.0)] {
        let mut rig = flick(&format!(r#""flickstick_snap_mode" "{mode}""#));
        let turned = flicked(&mut rig, from, 300).abs();
        assert!((turned - f32::abs(to)).abs() < 0.5, "mode {mode}: {turned}");
    }
    // Close to ahead, a snapped flick turns nothing.
    assert_eq!(flicked(&mut flick(r#""flickstick_snap_mode" "2""#), 30.0, 300), 0.0);
    // Forward only: a 60 degree wedge ahead stays put, everything else is exact.
    let mut rig = flick(r#""flickstick_snap_mode" "5" "flickstick_forward_deadzone_angle" "240""#);
    assert_eq!(flicked(&mut rig, 25.0, 300), 0.0);
    assert!((flicked(&mut rig, 40.0, 300) - 40.0).abs() < 0.5);
    // Where the layout names no angle, the wedge is Steam's seven degrees.
    let mut rig = flick(r#""flickstick_snap_mode" "5""#);
    assert_eq!(flicked(&mut rig, 3.0, 300), 0.0);
    assert!((flicked(&mut rig, 5.0, 300) - 5.0).abs() < 0.5);
    // The front angle counts for nothing in the other modes.
    let mut rig = flick(r#""flickstick_forward_deadzone_angle" "240""#);
    assert!((flicked(&mut rig, 25.0, 300) - 25.0).abs() < 0.5);
}

#[test]
fn flick_tightness_sets_how_fast_it_turns() {
    // Loosest closes on the target with a time constant of 100 ms, tightest is there at once.
    let mut loose = flick(r#""flickstick_snap_tightness" "0""#);
    let part = flicked(&mut loose, 90.0, 100);
    assert!((55.0..59.0).contains(&part), "{part}");
    // Unnamed, it is Steam's 80%: most of the way in 50 ms.
    let part = flicked(&mut flick(""), 90.0, 50);
    assert!((80.0..86.0).contains(&part), "{part}");
    // 80 as saved is what Steam shows as 100%.
    assert!((flicked(&mut flick(r#""flickstick_snap_tightness" "80""#), 90.0, 4) - 90.0).abs() < 0.5);
}

#[test]
fn sweeping_can_be_smoothed_and_dampened_on_the_way_back() {
    let mut smooth = flick(r#""flickstick_sweep_tightness" "0" "deadzone_inner_radius" "16384""#);
    flicked(&mut smooth, 0.0, 20);
    // The sweep arrives late, and all of it.
    let first = pointed(&mut smooth, 20.0, 10);
    assert!(first > 0.0 && first < 5.0, "{first}");
    assert!((first + pointed(&mut smooth, 20.0, 1000) - 20.0).abs() < 0.5);
    // Sliding home while still turning: the faster it comes back, the less it sweeps.
    let turned = |settings: &str| {
        let mut rig = flick(&format!(r#""deadzone_inner_radius" "16384" "flickstick_sweep_tightness" "80" {settings}"#));
        rig.hold(PadInput::default(), 20);
        rig.hold(PadInput { right: [0.0, 1.0], ..Default::default() }, 300);
        let angle = 10f32.to_radians();
        rig.hold(PadInput { right: [0.7 * angle.sin(), 0.7 * angle.cos()], ..Default::default() }, 2).motion[0]
    };
    assert!((turned(r#""flickstick_depression_speed" "0""#) - 100.0).abs() < 1.0);
    // Dampened unless the layout turns it off.
    assert_eq!(turned(""), 0.0);
    assert_eq!(turned(r#""flickstick_depression_speed" "20""#), 0.0);
}

#[test]
fn a_jittering_stick_still_sweeps() {
    let mut rig = flick("");
    flicked(&mut rig, 0.0, 300);
    let mut turned = 0.0;
    for step in 1..=90 {
        let reach = if step % 2 == 0 { 1.0 } else { 0.99 };
        let (x, y) = (step as f32).to_radians().sin_cos();
        let held = PadInput { right: [reach * x, reach * y], ..Default::default() };
        turned += rig.collect(held, 4).iter().map(|o| o.motion[0] / 10.0).sum::<f32>();
    }
    assert!(turned > 75.0, "{turned}");
}

#[test]
fn sweep_sensitivity_is_eight_saved_units_to_a_turn_for_a_turn() {
    for (settings, degrees) in [("", 20.0), (r#""flickstick_sweep_sensitivity" "8""#, 20.0), (r#""flickstick_sweep_sensitivity" "48""#, 120.0)] {
        let mut rig = flick(settings);
        flicked(&mut rig, 0.0, 300);
        let turned = pointed(&mut rig, 20.0, 300);
        assert!((turned - degrees).abs() < 0.5, "{settings}: {turned}");
    }
}

/// One group on one source.
fn on(source: &str, mode: &str, settings: &str) -> Rig {
    Rig::new(&format!(r#""controller_mappings" {{ "group" {{ "id" "0" "mode" "{mode}" "settings" {{ {settings} }} }}
        "preset" {{ "id" "0" "name" "Default" "group_source_bindings" {{ "0" "{source} active" }} }} }}"#))
}

/// A finger on the right trackpad, or none.
fn finger(at: Option<(f32, f32)>) -> PadInput {
    let touch = at.map_or_else(Touch::default, |(x, y)| Touch { down: true, x, y, click: false });
    PadInput { touch: [Touch::default(), touch], two_trackpads: true, ..Default::default() }
}

/// Slide the finger right at `speed` pad widths a second and return the last output.
fn slide(rig: &mut Rig, speed: f32, ms: u64) -> PadOutput {
    let mut out = PadOutput::default();
    for i in 0..=ms / 2 {
        out = rig.hold(finger(Some((0.1 + speed * i as f32 * 0.002, 0.5))), 2);
    }
    out
}

#[test]
fn mouse_joystick_sends_at_least_the_games_deadzone() {
    let mut rig = on("right_joystick", "mouse_joystick",
        r#""output_joystick" "1" "deadzone_enable_type" "0" "mousejoystick_deadzone_x" "8192""#);
    let out = rig.hold(PadInput { right: [0.5, 0.0], ..Default::default() }, 2);
    near(out.right[0], 0.625);
    assert_eq!(out.right[1], 0.0);
    assert_eq!(rig.hold(PadInput::default(), 2).right, [0.0, 0.0]);
    // The camera modes' own sensitivity scales the stick.
    let mut rig = on("right_joystick", "joystick_camera", r#""deadzone_enable_type" "0" "sensitivity" "50""#);
    near(rig.hold(PadInput { right: [1.0, 0.0], ..Default::default() }, 2).right[0], 0.5);
}

#[test]
fn stick_shapes_match_what_steam_sent() {
    let custom = |rest: &str| {
        let settings = format!(r#""deadzone_enable_type" "2" "deadzone_inner_radius" "8000" {rest}"#);
        Rig::new(&stick(&settings))
    };
    // Where the pad was put, and what Steam's virtual pad showed.
    let check = |rest: &str, x: f32, y: f32, steam: [f32; 2]| {
        let out = custom(rest).hold(left(x, y), 2).left;
        for i in 0..2 {
            assert!((out[i] - steam[i]).abs() < 0.012, "{rest} at {x},{y}: {out:?} is not {steam:?}");
        }
    };
    let square = r#""deadzone_shape" "2" "deadzone_outer_radius" "29000""#;
    check(square, 0.3827, 0.9239, [0.275, 1.0]);
    check(square, 0.3253, 0.7853, [0.159, 0.857]);
    check(square, 0.6364, 0.6364, [0.868, 0.868]);
    let lifted = r#""deadzone_shape" "1" "deadzone_outer_radius" "32767" "anti_deadzone" "10000""#;
    check(lifted, 0.0, 0.01, [0.0, 0.086]);
    check(lifted, 0.0, 0.5, [0.0, 0.540]);
    check(r#""deadzone_shape" "0" "deadzone_outer_radius" "32767" "anti_deadzone" "10000""#, 0.3536, 0.3536, [0.405, 0.405]);
    let buffered = r#""deadzone_shape" "1" "deadzone_outer_radius" "29000" "anti_deadzone" "10000" "anti_deadzone_buffer" "4000""#;
    check(buffered, 0.0, 0.11, [0.0, 0.0]);
    check(buffered, 0.0, 0.13, [0.0, 0.233]);
    // A circle's curve runs along the radius.
    let curved = r#""deadzone_shape" "1" "deadzone_outer_radius" "29000" "anti_deadzone" "10000" "curve_exponent" "1""#;
    check(curved, 0.1913, 0.4619, [0.357, 0.873]);
}

#[test]
fn a_trigger_pull_dampens_the_mouse() {
    // Right trigger, soft pull only, three quarters off.
    let mut rig = on("gyro", "gyro_to_mouse",
        r#""gyro_ratchet_button_mask" "0" "mouse_dampening_trigger" "1" "mouse_trigger_clamp_amount" "75""#);
    let mut moved = |trigger| {
        let pad = PadInput { gyro: Some([0.0, -1.0, 0.0]), triggers: [0.0, trigger], ..Default::default() };
        rig.hold(pad, 4).motion[0]
    };
    let free = moved(0.0);
    assert!(free > 0.5);
    near(moved(0.5) / free, 0.25);
    near(moved(1.0) / free, 1.0);
}

#[test]
fn small_mouse_movements_are_saved_up() {
    let mut rig = on("right_joystick", "joystick_mouse", r#""deadzone_enable_type" "0" "mouse_move_threshold" "10""#);
    let out = rig.collect(PadInput { right: [1.0, 0.0], ..Default::default() }, 100);
    assert!(out.iter().skip(1).any(|o| o.motion[0] == 0.0));
    assert!(out.iter().all(|o| o.motion[0] == 0.0 || o.motion[0] >= 10.0));
    let total: f32 = out.iter().map(|o| o.motion[0]).sum();
    assert!((total - 441.0).abs() < 12.0, "{total}");
}

#[test]
fn a_camera_trackpad_steers_by_finger_speed() {
    let mut rig = on("right_trackpad", "joystick_camera", r#""deadzone_enable_type" "0""#);
    // Half the speed that holds the stick over.
    let out = slide(&mut rig, 0.75, 200);
    assert!((out.right[0] - 0.5).abs() < 0.02, "{:?}", out.right);
    // Resting, then lifting, leaves the stick in the middle.
    let still = rig.hold(finger(Some((0.25, 0.5))), 300);
    assert!(still.right[0].abs() < 0.01);
    assert_eq!(rig.hold(finger(None), 2).right, [0.0, 0.0]);
    // A swipe holds the stick over for a moment.
    let mut rig = on("right_trackpad", "joystick_camera", r#""deadzone_enable_type" "0" "swipe_duration" "2""#);
    slide(&mut rig, 3.0, 100);
    near(rig.hold(finger(None), 80).right[0], 1.0);
    assert_eq!(rig.hold(finger(None), 40).right, [0.0, 0.0]);
    // Smoothed, it springs back.
    let mut rig = on("right_trackpad", "joystick_camera", r#""deadzone_enable_type" "0" "joystick_smoothing" "1""#);
    slide(&mut rig, 1.5, 200);
    let after = rig.hold(finger(None), 50).right[0];
    assert!(after > 0.3 && after < 0.8, "{after}");
    assert_eq!(rig.hold(finger(None), 1000).right, [0.0, 0.0]);
}

#[test]
fn a_trackball_rolls_on_after_the_lift() {
    let roll = |settings: &str| {
        let mut rig = on("right_trackpad", "absolute_mouse", settings);
        slide(&mut rig, 1.0, 200);
        rig.collect(finger(None), 3000).iter().map(|o| o.motion[0]).sum::<f32>()
    };
    assert_eq!(roll(""), 0.0);
    let (low, high) = (roll(r#""trackball" "1" "friction" "1""#), roll(r#""trackball" "1" "friction" "3""#));
    assert!(low > 2.0 * high && high > 50.0, "{low} {high}");
    assert_eq!(roll(r#""trackball" "1" "friction" "0""#), 0.0);
}

#[test]
fn adaptive_centering_counts_from_where_the_finger_lands() {
    let mut rig = on("right_trackpad", "joystick_move",
        r#""deadzone_enable_type" "0" "adaptive_centering" "1" "virtual_stick_throw" "16384""#);
    assert_eq!(rig.hold(finger(Some((0.6, 0.5))), 4).right, [0.0, 0.0]);
    // A tenth of the pad is a fifth of its radius, and half a radius is all the way.
    near(rig.hold(finger(Some((0.7, 0.5))), 4).right[0], 0.4);
    assert_eq!(rig.hold(finger(None), 4).right, [0.0, 0.0]);
}

#[test]
fn commands_that_move_the_mouse() {
    let bind = |command: &str| Rig::new(&buttons(&format!(
        r#""button_a" {{ "activators" {{ "Full_Press" {{ "bindings" {{ "binding" "controller_action {command}" }} }} }} }}"#)));
    let presses = |rig: &mut Rig, ms| {
        let out = rig.collect(PadInput { buttons: A, ..Default::default() }, ms);
        rig.press(0, 20);
        out
    };
    let total = |out: &[PadOutput]| out.iter().fold([0.0, 0.0], |a, o| [a[0] + o.motion[0], a[1] + o.motion[1]]);

    let mut rig = bind("MOUSE_POSITION 16384 8192 0, , ");
    assert!(rig.engine.layout().uses_pointer_position());
    assert_eq!(rig.engine.layout().unsupported().count(), 0);
    let out = presses(&mut rig, 100);
    let places: Vec<_> = out.iter().filter_map(|o| o.pointer).collect();
    assert_eq!(places.len(), 1);
    near(places[0][0], 0.5);
    near(places[0][1], 0.25);
    assert_eq!(bind("MOUSE_POSITION 1 1 1").engine.layout().unsupported().count(), 1);

    let mut rig = bind("mouse_delta 72 -3");
    assert_eq!(total(&presses(&mut rig, 100)), [72.0, -3.0]);

    // Down as far as it goes, then back to the horizon after the wait.
    let mut rig = bind("camera_reset 180 200 90, , ");
    let out = presses(&mut rig, 200);
    // 180 and 90 degrees at Steam's 6545 dots a turn.
    assert!((out[0].motion[1] - 3272.0).abs() <= 1.0);
    assert_eq!(out.iter().position(|o| o.motion[1] < 0.0), Some(14));
    assert!((total(&out)[1] - 1636.0).abs() <= 2.0);

    // A full turn over half a second.
    let mut rig = bind("dots_per_360_calibration_spin 360 500");
    let out = rig.collect(PadInput { buttons: A, ..Default::default() }, 100);
    assert!((total(&out)[0] - 6545.0 * 0.196).abs() < 30.0);
    assert!((total(&rig.collect(PadInput::default(), 500))[0] + total(&out)[0] - 6545.0).abs() < 100.0);

    // Turns to where the left stick points: a quarter turn for a push right.
    let mut rig = bind("turn_to_face_direction joystick 75, , ");
    assert_eq!(rig.engine.layout().unsupported().count(), 0);
    assert!(rig.engine.layout().uses_keyboard_or_mouse());
    let out = rig.collect(PadInput { buttons: A, left: [1.0, 0.0], ..Default::default() }, 200);
    assert!((total(&out)[0] - 6545.0 / 4.0).abs() <= 2.0);
    rig.press(0, 20);
    assert_eq!(total(&presses(&mut rig, 100)), [0.0, 0.0]);
    assert_eq!(bind("turn_to_face_direction joystick 75 1").engine.layout().unsupported().count(), 1);

    let mut rig = bind("set_led 0 64 255 100 100 2, , ");
    assert_eq!(presses(&mut rig, 20)[0].led, Some([0, 64, 255]));
    assert_eq!(presses(&mut bind("toggle_rumble"), 20)[0].commands, [System::ToggleRumble]);
}

#[test]
fn a_mouse_region_holds_the_pointer_where_the_stick_is() {
    let mut rig = on("right_joystick", "mouse_region",
        r#""deadzone_enable_type" "0" "position_x" "25" "position_y" "25" "scale" "20""#);
    assert!(rig.engine.layout().uses_pointer_position());
    assert_eq!(rig.engine.layout().unsupported().count(), 0);
    let stick = |x, y| PadInput { right: [x, y], ..Default::default() };
    assert_eq!(rig.hold(stick(0.0, 0.0), 4).pointer, None);
    let up = rig.hold(stick(0.0, 1.0), 4).pointer.unwrap();
    near(up[0], 0.25);
    // The height is counted from the bottom, and size 20 reaches 0.255 of it.
    near(up[1], 0.75 - 0.255);
    let right = rig.hold(stick(1.0, 0.0), 4).pointer.unwrap();
    near(right[0], 0.25 + 0.255 * 9.0 / 16.0);
    // Let go, the pointer goes back to the middle once and is then left alone.
    let out = rig.collect(stick(0.0, 0.0), 8);
    assert_eq!(out[0].pointer, Some([0.25, 0.75]));
    assert_eq!(out[1].pointer, None);
}

#[test]
fn triggers_follow_steams_own_curves() {
    let at = |settings: &str, travel: f32| {
        let mut rig = on("left_trigger", "trigger", settings);
        rig.hold(PadInput { triggers: [travel, 0.0], ..Default::default() }, 2).triggers[0]
    };
    // Input and what Steam's pad showed for it.
    for (curve, input, output) in [
        ("", 0.5, 0.506),
        (r#""curve_exponent" "1""#, 0.2, 0.565),
        (r#""curve_exponent" "2""#, 0.5, 0.341),
        (r#""curve_exponent" "3""#, 0.7, 0.506),
        (r#""curve_exponent" "4""#, 0.8, 0.50),
        (r#""curve_exponent" "5" "custom_curve_exponent" "150""#, 0.5, 0.906),
        (r#""curve_exponent" "5" "custom_curve_exponent" "290""#, 0.3, 0.714),
    ] {
        let got = at(curve, input);
        assert!((got - output).abs() < 0.04, "{curve} at {input}: {got}, Steam {output}");
    }
}

#[test]
fn a_trigger_with_no_style_lets_go_as_the_pull_eases() {
    let held = |style: &str, eased: f32| {
        let mut rig = Rig::new(&format!(r#""controller_mappings" {{ "group" {{ "id" "0" "mode" "trigger" "inputs" {{
                "edge" {{ "activators" {{ "Full_Press" {{ "bindings" {{ "binding" "xinput_button A" }} }} }} }} }}
                "settings" {{ {style} "output_trigger" "0" }} }}
            "preset" {{ "id" "0" "name" "Default" "group_source_bindings" {{ "0" "left_trigger active" }} }} }}"#));
        let trigger = |value| PadInput { triggers: [value, 0.0], ..Default::default() };
        rig.hold(trigger(1.0), 20);
        rig.hold(trigger(eased), 20).buttons & A != 0
    };
    assert!(held("", 0.97));
    assert!(!held("", 0.94));
    assert!(held(r#""adaptive_threshold" "1""#, 0.89));
    assert!(!held(r#""adaptive_threshold" "1""#, 0.85));
    assert!(held(r#""adaptive_threshold" "0""#, 0.5));
}

#[test]
fn a_stick_moves_the_mouse_as_fast_as_steam_does() {
    let second = |settings: &str, x: f32| {
        let mut rig = on("right_joystick", "joystick_mouse", &format!(r#""deadzone_enable_type" "0" {settings}"#));
        rig.collect(PadInput { right: [x, 0.0], ..Default::default() }, 1000).iter().map(|o| o.motion[0]).sum::<f32>()
    };
    // The first step has no time behind it yet.
    assert!((second("", 1.0) - 4515.0).abs() < 15.0);
    assert!((second("", 0.5) - 1596.0).abs() < 15.0);
    assert!((second(r#""sensitivity" "200""#, 1.0) - 3288.0).abs() < 15.0);
    // Each axis follows the curve on its own.
    let mut rig = on("right_joystick", "joystick_mouse", r#""deadzone_enable_type" "0""#);
    let across = PadInput { right: [0.7071, 0.7071], ..Default::default() };
    near(rig.hold(across, 4).motion[0], 4515.0 * 0.5946 * 0.002);
    // Trigger dampening leaves a stick's mouse alone, whatever the amount.
    let mut rig = on("right_joystick", "joystick_mouse",
        r#""deadzone_enable_type" "0" "mouse_dampening_trigger" "1" "mouse_trigger_clamp_amount" "75""#);
    let pulled = PadInput { right: [1.0, 0.0], triggers: [0.0, 0.5], ..Default::default() };
    near(rig.hold(pulled, 4).motion[0], 9.03);
}

#[test]
fn naming_a_command_keeps_its_words_and_icon() {
    use vdf::steam_input::editor::{command_name, named_command};
    let command = "key_press M, Old, icon.png #fff";
    assert_eq!(command_name(command), "Old");
    let renamed = named_command(command, "Map, \"big\"");
    assert_eq!(renamed, "key_press M, Map big, icon.png #fff");
    assert_eq!(command_name(&named_command("key_press M", "Map")), "Map");
}
