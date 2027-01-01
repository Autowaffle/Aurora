use vdf::controller::{Control, LayoutDocument, MAX_ACTIONS_PER_INPUT, Output};

#[test]
fn preserves_unknown_fields_and_ordered_duplicates() {
    let doc = LayoutDocument::parse(r#""controller_mappings" { "unknown" "a" "unknown" "b" "group" { "id" "1" } "group" { "id" "2" } }"#).unwrap();
    assert_eq!(LayoutDocument::parse(&doc.write()).unwrap(), doc);
    assert_eq!(doc.mappings().iter().filter(|(key, _)| *key == "unknown").count(), 2);
}

#[test]
fn rejects_action_amplification_through_repeated_preset_references() {
    let binding = r#""binding" "game_action Example jump""#;
    let bindings = binding.repeat(MAX_ACTIONS_PER_INPUT);
    let cfg = format!(
        r#""controller_mappings" {{ "group" {{ "id" "1" "inputs" {{ "button_a" {{ "activators" {{ "Full_Press" {{ "bindings" {{ {bindings} }} }} }} }} }} }} "preset" {{ "name" "Example" "group_source_bindings" {{ "1" "button_diamond active" "1" "button_diamond active" }} }} }}"#
    );
    assert!(LayoutDocument::parse(&cfg).is_err());
}

#[test]
fn reads_the_names_steam_writes() {
    let map = LayoutDocument::parse(r#""controller_mappings" {
        "group" { "id" "0" "mode" "four_buttons" "inputs" { "button_B" { "activators" { "Full_Press" { "bindings" { "binding" "xinput_button X, , " } } } } } }
        "group" { "id" "1" "mode" "joystick_move" "inputs" { "click" { "activators" { "Full_Press" { "bindings" { "binding" "xinput_button JOYSTICK_RIGHT, , " } } } } } }
        "group" { "id" "2" "mode" "joystick_move" }
        "group" { "id" "3" "mode" "switches" "inputs" { "button_menu" { "activators" { "Full_Press" { "bindings" { "binding" "xinput_button select, , " "binding" "key_press LEFT_SHIFT" } } } } } }
        "preset" { "id" "0" "name" "Default" "group_source_bindings" { "0" "button_diamond active" "1" "joystick active" "2" "right_joystick active" "3" "switch active" } } }"#).unwrap().legacy_map();
    assert_eq!(map.0[&Control::B], [Output::Pad(Control::X)]);
    assert_eq!(map.0[&Control::LeftStick], [Output::Pad(Control::LeftStick)]);
    assert_eq!(map.0[&Control::L3], [Output::Pad(Control::R3)]);
    assert_eq!(map.0[&Control::RightStick], [Output::Pad(Control::RightStick)]);
    assert_eq!(map.0[&Control::Back], [Output::Pad(Control::Back), Output::Key(0x10)]);
}
