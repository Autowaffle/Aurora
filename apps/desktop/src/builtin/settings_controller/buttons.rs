//! The Buttons part of the layout editor: what every button, pull, direction and
//! menu entry does, press by press.

use super::{editor_action_button, editor_control_tile, editor_keycap, editor_section_card};
use crate::builtin::settings::toggle;
use crate::layout_fields::{PARTNERS, describe, kind_label, sections, targets, trigger_styles};
use client::{Control, LayoutDocument, Output};
use egui::{Margin, Ui, vec2};
use i18n::t;
use ui::{Theme, icons, widgets as w};
use vdf::steam_input::editor::{self, Command, PRESS_KINDS, Press, Set};

/// What is picked in the editor: an input, and one command of one of its presses.
pub struct Selection {
    source: &'static str,
    input: String,
    press: usize,
    command: usize,
}

impl Default for Selection {
    fn default() -> Self {
        Self { source: "button_diamond", input: "button_a".into(), press: 0, command: 0 }
    }
}

/// The two cards. `base` is the layout the editor was filled from, for "Default".
pub fn show(ui: &mut Ui, t: &Theme, doc: &mut LayoutDocument, set: usize, base: &LayoutDocument, selection: &mut Selection) {
    let sets = editor::sets(doc);
    let sections = sections(doc, set);
    let known = sections.iter().flat_map(|(_, s)| s).any(|s| s.source == selection.source && s.input == selection.input);
    if !known {
        *selection = Selection::default();
    }
    let name = sections.iter().flat_map(|(_, s)| s)
        .find(|s| s.source == selection.source && s.input == selection.input)
        .map(|s| s.name.clone())
        .unwrap_or_default();

    ui.columns(2, |cols| {
        editor_section_card(t).show(&mut cols[0], |ui| {
            ui.set_width(ui.available_width());
            ui.label(w::caption_text(t, t!("SELECT A CONTROL TO REMAP")));
            ui.add_space(8.0);
            for (idx, (heading, slots)) in sections.iter().enumerate() {
                if idx > 0 {
                    ui.add_space(8.0);
                }
                ui.label(w::text_semibold(*heading, 12.0, t.text_dim));
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                    for s in slots {
                        let bound = if s.source == "gyro" {
                            doc.legacy_map().0.get(&Control::Gyro).and_then(|v| v.first()).map(Output::display_label)
                        } else {
                            let presses = editor::presses(doc, set, s.source, &s.input);
                            let more = presses.len().saturating_sub(1);
                            presses.first().and_then(|p| p.commands().first().map(|c| {
                                let label = describe(&editor::parse_command(c), &sets);
                                if more > 0 { format!("{label} +{more}") } else { label }
                            }))
                        };
                        let selected = selection.source == s.source && selection.input == s.input;
                        if editor_control_tile(ui, t, &s.name, bound.as_deref(), selected).clicked() {
                            *selection = Selection { source: s.source, input: s.input.clone(), press: 0, command: 0 };
                        }
                    }
                });
            }
        });

        editor_section_card(t).show(&mut cols[1], |ui| {
            ui.set_width(ui.available_width());
            ui.label(w::caption_text(t, t!("REMAP TARGET")));
            ui.add_space(6.0);
            if selection.source == "gyro" {
                gyro(ui, t, doc);
                return;
            }
            let id = ("ctrl-slot", set, selection.source, selection.input.clone());
            ui.push_id(id, |ui| {
                slot_editor(ui, t, doc, set, base, selection, &name, &sets);
            });
        });
    });
}

/// The gyro is remapped as a whole, to a stick or the mouse.
fn gyro(ui: &mut Ui, t: &Theme, doc: &mut LayoutDocument) {
    let current = doc.overrides().find(|(c, _)| *c == Control::Gyro).map(|(_, o)| o);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        if editor_action_button(ui, t, Some(icons::RESTORE), t!("Default"), current.is_none()).clicked() {
            doc.clear_binding(Control::Gyro);
        }
        for out in [Output::Unassigned, Output::Pad(Control::LeftStick), Output::Pad(Control::RightStick), Output::MouseMove] {
            if editor_keycap(ui, t, &out.display_label(), current.as_ref() == Some(&out), 88.0).clicked() {
                doc.set_binding(Control::Gyro, &out);
            }
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn slot_editor(
    ui: &mut Ui, t: &Theme, doc: &mut LayoutDocument, set: usize, base: &LayoutDocument, selection: &mut Selection,
    name: &str, sets: &[Set],
) {
    let source = selection.source;
    let input = selection.input.clone();
    let before = editor::presses(doc, set, source, &input);
    let mut presses = before.clone();
    selection.press = selection.press.min(presses.len().saturating_sub(1));
    selection.command = presses.get(selection.press).map_or(0, |p| selection.command.min(p.commands().len()));

    ui.label(w::text_bold(name, 14.5, t.text));
    ui.add_space(6.0);
    let mut removed = None;
    for (i, press) in presses.iter_mut().enumerate() {
        egui::Frame::new().fill(t.raised).corner_radius(t.corner_small()).inner_margin(Margin::symmetric(10, 8)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.push_id(i, |ui| {
                ui.horizontal(|ui| {
                    egui::ComboBox::from_id_salt("kind").selected_text(kind_label(press.kind())).width(170.0).show_ui(ui, |ui| {
                        for kind in PRESS_KINDS {
                            if ui.selectable_label(press.kind() == kind, kind_label(kind)).clicked() {
                                press.set_kind(kind);
                            }
                        }
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if w::button(ui, t, Some(icons::TRASH), t!("Remove"), w::Kind::Ghost, w::Size::Sm).clicked() {
                            removed = Some(i);
                        }
                    });
                });
                ui.add_space(4.0);
                commands_row(ui, t, press, i, selection, sets);
                if press.kind() == "chord" {
                    chord_partner(ui, t, press);
                }
                egui::CollapsingHeader::new(w::text_medium(t!("Press settings"), 12.5, t.text_dim)).id_salt("settings").show(ui, |ui| {
                    press_settings(ui, t, press);
                });
            });
        });
        ui.add_space(6.0);
    }
    if let Some(at) = removed {
        presses.remove(at);
        selection.press = 0;
        selection.command = 0;
    }
    if presses.is_empty() {
        ui.label(w::text(t!("Nothing is bound. Pick a target below."), 12.5, t.text_dim));
        ui.add_space(4.0);
    }

    let mut default = false;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        if !presses.is_empty() && editor_action_button(ui, t, Some(icons::PLUS), t!("Add press"), false).clicked() {
            let mut press = Press::new(&editor::command_text(&Command::Output(Output::Unassigned)));
            press.set_kind("Long_Press");
            presses.push(press);
            selection.press = presses.len() - 1;
            selection.command = 0;
        }
        if editor_action_button(ui, t, None, t!("Unassigned"), presses.is_empty()).clicked() {
            presses.clear();
        }
        default = editor_action_button(ui, t, Some(icons::RESTORE), t!("Default"), false).clicked();
    });
    ui.add_space(10.0);

    if let Some(command) = picker(ui, t, doc, presses.get(selection.press), selection.command, sets) {
        match presses.get_mut(selection.press) {
            Some(press) => {
                let mut commands = press.commands();
                let text = editor::command_text(&command);
                match commands.get_mut(selection.command) {
                    // The name the player gave it stays.
                    Some(old) => *old = old.split_once(',').map_or(text.clone(), |(_, rest)| format!("{text},{rest}")),
                    None => commands.push(text),
                }
                press.set_commands(&commands);
            }
            None => presses.push(Press::new(&editor::command_text(&command))),
        }
    }

    if default {
        let original = if editor::sets(base).len() == sets.len() { base.clone() } else { editor::editable(&LayoutDocument::automatic()) };
        editor::set_presses(doc, set, source, &input, &editor::presses(&original, set, source, &input));
    } else if presses != before {
        editor::set_presses(doc, set, source, &input, &presses);
    }
}

fn commands_row(ui: &mut Ui, t: &Theme, press: &mut Press, i: usize, selection: &mut Selection, sets: &[Set]) {
    let mut commands = press.commands();
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        for (j, command) in commands.iter().enumerate() {
            let selected = selection.press == i && selection.command == j;
            if editor_keycap(ui, t, &describe(&editor::parse_command(command), sets), selected, 64.0).clicked() {
                (selection.press, selection.command) = (i, j);
            }
        }
        let adding = selection.press == i && selection.command == commands.len();
        if editor_action_button(ui, t, Some(icons::PLUS), t!("Command"), adding).clicked() {
            (selection.press, selection.command) = (i, commands.len());
        }
        if commands.len() > 1 && selection.press == i && selection.command < commands.len()
            && editor_action_button(ui, t, Some(icons::TRASH), t!("Remove command"), false).clicked()
        {
            commands.remove(selection.command);
            selection.command = 0;
            press.set_commands(&commands);
        }
    });
    // What an on-screen menu calls this.
    if selection.input.starts_with("touch_menu_button_")
        && let Some(first) = commands.first().cloned()
    {
        let mut label = editor::command_name(&first).to_string();
        ui.add_space(4.0);
        let edit = egui::TextEdit::singleline(&mut label).hint_text(t!("Name in the menu")).desired_width(220.0);
        if ui.add(edit).changed() {
            commands[0] = editor::named_command(&first, &label);
            press.set_commands(&commands);
        }
    }
}

fn chord_partner(ui: &mut Ui, t: &Theme, press: &mut Press) {
    let mask: u64 = press.text("gyro_ratchet_button_mask").and_then(|m| m.parse().ok()).unwrap_or(0);
    let shown = PARTNERS.iter().filter(|(bit, _)| mask >> bit & 1 != 0).map(|(_, name)| *name).collect::<Vec<_>>().join(" + ");
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.label(w::text_medium(t!("Pressed together with"), 12.5, t.text));
        egui::ComboBox::from_id_salt("partner").selected_text(shown).width(100.0).show_ui(ui, |ui| {
            for (bit, name) in PARTNERS {
                if ui.selectable_label(mask == 1 << bit, name).clicked() {
                    press.set("gyro_ratchet_button_mask", Some(&(1u64 << bit).to_string()));
                }
            }
        });
    });
}

fn press_settings(ui: &mut Ui, t: &Theme, press: &mut Press) {
    let label = |ui: &mut Ui, text: &str| ui.label(w::text_medium(text, 12.5, t.text));
    let flag = |ui: &mut Ui, press: &mut Press, text: &str, key: &str, unset: bool| {
        let mut on = press.number(key).map_or(unset, |v| v != 0.0);
        label(ui, text);
        if ui.add(toggle(&mut on)).changed() {
            press.set(key, Some(if on { "1" } else { "0" }));
        }
        ui.end_row();
    };
    let millis = |ui: &mut Ui, press: &mut Press, text: &str, key: &str, unset: f32| {
        let mut value = press.number(key).unwrap_or(unset);
        label(ui, text);
        if ui.add(egui::Slider::new(&mut value, 0.0..=2000.0).suffix(" ms").integer().clamping(egui::SliderClamping::Never)).changed() {
            press.set(key, Some(&(value.round() as i64).to_string()));
        }
        ui.end_row();
    };
    egui::Grid::new("press-settings").num_columns(2).spacing(vec2(16.0, 8.0)).show(ui, |ui| {
        let kind = press.kind().to_string();
        flag(ui, press, t!("Toggle"), "toggle", false);
        flag(ui, press, t!("Turbo"), "hold_repeats", false);
        if press.number("hold_repeats").is_some_and(|v| v != 0.0) {
            millis(ui, press, t!("Turbo interval"), "repeat_rate", 100.0);
        }
        if press.commands().len() > 1 {
            flag(ui, press, t!("Cycle through commands"), "cycle", false);
        }
        flag(ui, press, t!("Interruptible"), "interruptable", kind == "Full_Press");
        match kind.as_str() {
            "Soft_Press" => {
                let full = 32767.0;
                let mut percent = press.number("activation_threshold").unwrap_or(full / 10.0) / full * 100.0;
                label(ui, t!("Soft press point"));
                if ui.add(egui::Slider::new(&mut percent, 0.0..=100.0).suffix("%").integer()).changed() {
                    press.set("activation_threshold", Some(&((percent / 100.0 * full).round() as i64).to_string()));
                }
                ui.end_row();
                let current = press.text("soft_press_sytle").unwrap_or_else(|| "0".into());
                let styles = trigger_styles();
                let shown = styles.iter().find(|(id, _)| *id == current).map_or(current.as_str(), |(_, name)| *name);
                label(ui, t!("Trigger style"));
                egui::ComboBox::from_id_salt("soft-press-style").selected_text(shown).show_ui(ui, |ui| {
                    for (id, name) in styles {
                        if ui.selectable_label(current == id, name).clicked() {
                            press.set("soft_press_sytle", Some(id));
                        }
                    }
                });
                ui.end_row();
                flag(ui, press, t!("Active below the point"), "edge_binding_invert", false);
            }
            "Long_Press" => millis(ui, press, t!("Long press time"), "long_press_time", 450.0),
            "Double_Press" => {
                let key = if press.number("double_tap_time").is_some() { "double_tap_time" } else { "doubetap_max_duration" };
                millis(ui, press, t!("Double press time"), key, 193.0);
            }
            _ => {}
        }
        millis(ui, press, t!("Start delay"), "delay_start", 0.0);
        millis(ui, press, t!("End delay"), "delay_end", 0.0);
    });
}

/// Everything a command can be.
fn picker(ui: &mut Ui, t: &Theme, doc: &LayoutDocument, press: Option<&Press>, command: usize, sets: &[Set]) -> Option<Command> {
    let current = press.and_then(|p| p.commands().get(command).map(|c| editor::parse_command(c)));
    let mut picked = None;
    let keyboard = [t!("Letters"), t!("Modifiers & Navigation"), t!("Numbers"), t!("Function keys")];
    for (heading, commands) in targets(doc, sets) {
        let key = keyboard.contains(&heading);
        if heading == keyboard[0] {
            ui.label(w::text_semibold(t!("Keyboard"), 12.0, t.text_dim));
            ui.add_space(4.0);
        }
        if key {
            ui.label(w::text(heading, 11.0, t.text_faint));
            ui.add_space(2.0);
        } else {
            ui.label(w::text_semibold(heading, 12.0, t.text_dim));
            ui.add_space(4.0);
        }
        let width = if key { 36.0 } else if heading == t!("Gamepad button / trigger") { 42.0 } else { 64.0 };
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            for (command, label) in &commands {
                if editor_keycap(ui, t, label, current.as_ref() == Some(command), width).clicked() {
                    picked = Some(command.clone());
                }
            }
        });
        ui.add_space(10.0);
    }
    picked
}
