//! The Sticks and Triggers parts of the layout editor.

use super::{editor_action_button, editor_section_card};
use crate::builtin::settings::toggle;
use client::{LayoutDocument, Output};
use egui::{Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use i18n::t;
use ui::{Theme, icons, widgets as w};
use crate::layout_fields::{
    curves, deadzone_in_use, deadzones, fire_types, mode_name, modes, output_axes, shapes, stick_outputs, trigger_outputs,
    dampening, snap_angles, trigger_styles,
};
use vdf::steam_input::editor::{self, Part};

/// Steam stores distances as parts of this.
const FULL_SCALE: f32 = 32767.0;

/// The controller's own deadzones, which "Controller setting" refers to.
#[derive(Clone, Copy)]
pub struct Preferred {
    pub left: f32,
    pub right: f32,
    pub trigger: f32,
}

/// The two sticks or the two triggers of one action set, side by side.
/// Returns whether anything was changed.
pub fn show(ui: &mut Ui, t: &Theme, doc: &mut LayoutDocument, set: usize, sticks: bool, preferred: Preferred) -> bool {
    let before = doc.clone();
    let parts = if sticks {
        [(Part::LeftStick, t!("Left stick"), preferred.left), (Part::RightStick, t!("Right stick"), preferred.right)]
    } else {
        [
            (Part::LeftTrigger, t!("Left trigger"), preferred.trigger),
            (Part::RightTrigger, t!("Right trigger"), preferred.trigger),
        ]
    };
    ui.columns(2, |cols| {
        for (column, (part, title, preference)) in cols.iter_mut().zip(parts) {
            editor_section_card(t).show(column, |ui| {
                ui.set_width(ui.available_width());
                ui.label(w::text_semibold(title, 14.0, t.text));
                ui.add_space(8.0);
                ui.push_id(("ctrl-analog", set, title), |ui| Card { t, doc, set, part, preference }.show(ui));
            });
        }
    });
    *doc != before
}

struct Card<'a> {
    t: &'a Theme,
    doc: &'a mut LayoutDocument,
    set: usize,
    part: Part,
    preference: f32,
}

impl Card<'_> {
    fn show(mut self, ui: &mut Ui) {
        let t = self.t;
        if let Some(output) = editor::remapped(self.doc, self.part) {
            // Water's own remap wins over everything below.
            ui.add(egui::Label::new(w::text(t!("Remapped to {target} by an earlier change.", target = output.display_label()), 12.5, t.text_dim)).wrap());
            ui.add_space(6.0);
            if editor_action_button(ui, t, Some(icons::RESTORE), t!("Default"), false).clicked() {
                self.doc.clear_binding(self.part.control());
            }
            if matches!(output, Output::Unassigned) {
                return;
            }
            ui.add_space(8.0);
        }

        let mode = editor::mode(self.doc, self.set, self.part);
        if self.part.is_stick() {
            self.grid(ui, "mode", |card, ui| card.mode_row(ui, mode.as_deref()));
        }
        let Some(mode) = mode else {
            if !self.part.is_stick() {
                ui.label(w::text(t!("This action set leaves it unchanged."), 12.5, t.text_dim));
            }
            return;
        };
        match mode.as_str() {
            "joystick_move" | "joystick_camera" | "mouse_joystick" => {
                self.grid(ui, "stick", |card, ui| {
                    card.choice(ui, t!("Acts as"), "output_joystick", Some(usize::from(card.part == Part::RightStick)), &stick_outputs());
                    card.curve_rows(ui);
                    card.deadzone_rows(ui);
                });
                self.graph(ui);
                self.more(ui, |card, ui| {
                    card.percent(ui, t!("Horizontal sensitivity"), "sensitivity_horiz_scale", 100.0, 0.0..=300.0);
                    card.percent(ui, t!("Vertical sensitivity"), "sensitivity_vert_scale", 100.0, 0.0..=300.0);
                    card.flag(ui, t!("Invert horizontal"), "invert_x");
                    card.flag(ui, t!("Invert vertical"), "invert_y");
                    card.choice(ui, t!("Output axis"), "output_axis", Some(0), &output_axes());
                    card.distance(ui, t!("Anti-deadzone"), "anti_deadzone", 0.0);
                    card.distance(ui, t!("Anti-deadzone buffer"), "anti_deadzone_buffer", 0.0);
                    if mode != "joystick_move" {
                        card.percent(ui, t!("Camera sensitivity"), "sensitivity", 100.0, 10.0..=1000.0);
                        card.distance(ui, t!("Minimum output across"), "mousejoystick_deadzone_x", 0.0);
                        card.distance(ui, t!("Minimum output up and down"), "mousejoystick_deadzone_y", 0.0);
                    }
                    card.dampening_rows(ui);
                });
            }
            "joystick_mouse" | "absolute_mouse" | "relative_mouse" => {
                self.grid(ui, "mouse", |card, ui| {
                    card.percent(ui, t!("Mouse speed"), "sensitivity", 100.0, 10.0..=1000.0);
                    card.curve_rows(ui);
                    card.deadzone_rows(ui);
                });
                self.graph(ui);
                self.more(ui, |card, ui| {
                    card.flag(ui, t!("Invert horizontal"), "invert_x");
                    card.flag(ui, t!("Invert vertical"), "invert_y");
                    card.number(ui, t!("Movement threshold"), "mouse_move_threshold", 0.0, 1.0..=50.0);
                    card.dampening_rows(ui);
                });
            }
            "flickstick" => {
                self.grid(ui, "flick", |card, ui| {
                    card.number(ui, t!("Mouse dots per full turn"), "flickstick_rotation_sensitivity", 6545.0, 500.0..=30000.0);
                    card.scaled(ui, t!("Sweep sensitivity"), "flickstick_sweep_sensitivity", 1.0, 0.0..=6.0, "x", 8.0);
                    card.distance(ui, t!("Flick starts at"), "deadzone_inner_radius", 0.6);
                    card.choice(ui, t!("Snap angle"), "flickstick_snap_mode", Some(0), &snap_angles());
                    if editor::number(card.doc, card.set, card.part, "flickstick_snap_mode") == Some(5.0) {
                        card.scaled(ui, t!("Front angle deadzone"), "flickstick_forward_deadzone_angle", 7.0, 0.0..=180.0, "°", 4.0);
                    }
                    card.flag(ui, t!("Invert horizontal"), "invert_x");
                });
                self.more(ui, |card, ui| {
                    card.scaled(ui, t!("Flick tightness"), "flickstick_snap_tightness", 80.0, 0.0..=100.0, "%", 0.8);
                    card.scaled(ui, t!("Sweep tightness"), "flickstick_sweep_tightness", 70.0, 0.0..=100.0, "%", 0.8);
                    card.scaled(ui, t!("Release dampening speed"), "flickstick_depression_speed", 2.5, 0.0..=10.0, "u/s", 8.0);
                    card.scaled(ui, t!("Rotation offset"), "rotation", 0.0, -180.0..=180.0, "°", 1.0);
                    card.flag(ui, t!("Flick as soon as the set comes on"), "flickstick_allow_flick_on_awake");
                });
            }
            "mouse_region" => {
                self.grid(ui, "region", |card, ui| {
                    card.percent(ui, t!("Position across"), "position_x", 50.0, 0.0..=100.0);
                    card.percent(ui, t!("Position up"), "position_y", 50.0, 0.0..=100.0);
                    card.percent(ui, t!("Size"), "scale", 80.0, 1.0..=200.0);
                    card.percent(ui, t!("Width"), "sensitivity_horiz_scale", 100.0, 0.0..=300.0);
                    card.percent(ui, t!("Height"), "sensitivity_vert_scale", 100.0, 0.0..=300.0);
                    card.deadzone_rows(ui);
                });
                self.more(ui, |card, ui| {
                    card.flag(ui, t!("Center the cursor when this comes on"), "teleport_start");
                    card.flag(ui, t!("Invert horizontal"), "invert_x");
                    card.flag(ui, t!("Invert vertical"), "invert_y");
                    card.scaled(ui, t!("Rotation offset"), "rotation", 0.0, -180.0..=180.0, "°", 1.0);
                });
            }
            "radial_menu" | "touch_menu" | "hotbar" => {
                let height = if mode == "hotbar" { 85.0 } else { 50.0 };
                self.grid(ui, "menu", |card, ui| {
                    card.count(ui, t!("Menu entries"), "touch_menu_button_count");
                    // A stick's radial menu sends on release where nothing is named.
                    let unnamed = if mode == "radial_menu" && card.part.is_stick() { 2 } else { 0 };
                    card.choice(ui, t!("Picks an entry on"), "touchmenu_button_fire_type", Some(unnamed), &fire_types());
                    card.percent(ui, t!("Size"), "touch_menu_scale", 100.0, 50.0..=200.0);
                    card.percent(ui, t!("Opacity"), "touch_menu_opacity", 90.0, 10.0..=100.0);
                    card.percent(ui, t!("Position across"), "touch_menu_position_x", 50.0, 0.0..=100.0);
                    card.percent(ui, t!("Position down"), "touch_menu_position_y", height, 0.0..=100.0);
                });
                ui.add_space(4.0);
                ui.add(egui::Label::new(w::text(t!("Set what each entry does under Buttons."), 12.0, t.text_faint)).wrap());
            }
            "scrollwheel" => {
                self.grid(ui, "wheel", |card, ui| {
                    card.number(ui, t!("Degrees per step"), "scroll_angle", 90.0, 5.0..=180.0);
                    card.flag(ui, t!("Invert direction"), "scroll_invert");
                });
                ui.add_space(4.0);
                ui.add(egui::Label::new(w::text(t!("Set what each step does under Buttons."), 12.0, t.text_faint)).wrap());
            }
            "trigger" => {
                self.grid(ui, "trigger", |card, ui| {
                    // Unnamed, a trigger lets go as the pull eases, so not "simple".
                    card.choice(ui, t!("Trigger style"), "adaptive_threshold", Some(1), &trigger_styles());
                    card.distance(ui, t!("Soft pull point"), "edge_binding_radius", 0.38);
                    card.choice(ui, t!("Acts as"), "output_trigger", Some(usize::from(card.part == Part::RightTrigger)), &trigger_outputs());
                    card.curve_rows(ui);
                    card.deadzone_rows(ui);
                });
                self.graph(ui);
            }
            _ => {}
        }
    }

    fn grid(&mut self, ui: &mut Ui, id: &str, rows: impl FnOnce(&mut Self, &mut Ui)) {
        egui::Grid::new(id).num_columns(2).spacing(vec2(16.0, 8.0)).show(ui, |ui| rows(self, ui));
    }

    fn more(&mut self, ui: &mut Ui, rows: impl FnOnce(&mut Self, &mut Ui)) {
        ui.add_space(4.0);
        egui::CollapsingHeader::new(w::text_medium(t!("More settings"), 12.5, self.t.text_dim))
            .id_salt("more")
            .show(ui, |ui| self.grid(ui, "more-grid", rows));
    }

    fn label(&self, ui: &mut Ui, text: &str) {
        ui.label(w::text_medium(text, 13.0, self.t.text));
    }

    fn set(&mut self, key: &str, value: Option<&str>) {
        editor::set_setting(self.doc, self.set, self.part, key, value);
    }

    fn mode_row(&mut self, ui: &mut Ui, mode: Option<&str>) {
        self.label(ui, t!("Mode"));
        let mut picked = None;
        egui::ComboBox::from_id_salt("mode").selected_text(mode_name(mode)).width(170.0).show_ui(ui, |ui| {
            for (id, name) in modes() {
                if ui.selectable_label(mode == Some(id), name).clicked() {
                    picked = Some(id);
                }
            }
        });
        if let Some(mode) = picked {
            editor::set_mode(self.doc, self.set, self.part, mode);
        }
        ui.end_row();
    }

    /// A setting with named values. `default` is the one an unset key means.
    fn choice(&mut self, ui: &mut Ui, label: &str, key: &str, default: Option<usize>, options: &[(&str, &str)]) {
        let stored = editor::text(self.doc, self.set, self.part, key);
        let current = match &stored {
            Some(value) => options.iter().position(|(id, _)| *id == value.as_str()),
            None => default,
        };
        self.label(ui, label);
        let shown = current.and_then(|i| options.get(i)).map_or_else(|| stored.unwrap_or_default(), |(_, name)| name.to_string());
        let mut picked = None;
        egui::ComboBox::from_id_salt(key).selected_text(shown).width(170.0).show_ui(ui, |ui| {
            for (i, (id, name)) in options.iter().enumerate() {
                if ui.selectable_label(current == Some(i), *name).clicked() {
                    picked = Some(*id);
                }
            }
        });
        if let Some(value) = picked {
            self.set(key, Some(value));
        }
        ui.end_row();
    }

    fn curve_rows(&mut self, ui: &mut Ui) {
        self.choice(ui, t!("Response curve"), "curve_exponent", Some(0), &curves());
        if editor::number(self.doc, self.set, self.part, "curve_exponent") == Some(5.0) {
            // As Steam numbers it: a straight line is 200 on a stick and 1000 on a trigger.
            let straight = if self.part.is_stick() { 200.0 } else { 1000.0 };
            self.number(ui, t!("Custom curve"), "custom_curve_exponent", straight, 1.0..=2000.0);
        }
    }

    fn dampening_rows(&mut self, ui: &mut Ui) {
        self.choice(ui, t!("Trigger dampening"), "mouse_dampening_trigger", Some(0), &dampening());
        if editor::number(self.doc, self.set, self.part, "mouse_dampening_trigger").is_some_and(|v| v > 0.0) {
            self.percent(ui, t!("Dampening amount"), "mouse_trigger_clamp_amount", 50.0, 0.0..=100.0);
        }
    }

    fn deadzone_rows(&mut self, ui: &mut Ui) {
        let current = deadzone_in_use(self.doc, self.set, self.part);
        self.choice(ui, t!("Deadzone"), "deadzone_enable_type", Some(current), &deadzones());
        if current != 1 {
            return;
        }
        self.distance(ui, t!("Inner deadzone"), "deadzone_inner_radius", 0.0);
        self.distance(ui, t!("Outer deadzone"), "deadzone_outer_radius", 1.0);
        if self.part.is_stick() {
            self.choice(ui, t!("Deadzone shape"), "deadzone_shape", Some(1), &shapes());
        }
    }

    /// A slider over a stored number; only a move by the player writes it.
    fn slider(&mut self, ui: &mut Ui, label: &str, key: &str, mut value: f32, slider: impl FnOnce(&mut f32) -> egui::Slider<'_>, store: impl Fn(f32) -> f32) {
        self.label(ui, label);
        if ui.add(slider(&mut value)).changed() {
            self.set(key, Some(&format!("{}", store(value).round() as i64)));
        }
        ui.end_row();
    }

    fn number(&mut self, ui: &mut Ui, label: &str, key: &str, default: f32, range: std::ops::RangeInclusive<f32>) {
        let value = editor::number(self.doc, self.set, self.part, key).unwrap_or(default);
        self.slider(ui, label, key, value, |v| {
            egui::Slider::new(v, range).logarithmic(true).integer().clamping(egui::SliderClamping::Never)
        }, |v| v);
    }

    fn percent(&mut self, ui: &mut Ui, label: &str, key: &str, default: f32, range: std::ops::RangeInclusive<f32>) {
        let value = editor::number(self.doc, self.set, self.part, key).unwrap_or(default);
        self.slider(ui, label, key, value, |v| {
            egui::Slider::new(v, range).suffix("%").integer().clamping(egui::SliderClamping::Never)
        }, |v| v);
    }

    /// A number stored `scale` times what is shown.
    #[allow(clippy::too_many_arguments)]
    fn scaled(&mut self, ui: &mut Ui, label: &str, key: &str, default: f32, range: std::ops::RangeInclusive<f32>, suffix: &str, scale: f32) {
        let value = editor::number(self.doc, self.set, self.part, key).map_or(default, |v| v / scale);
        self.slider(ui, label, key, value, |v| {
            egui::Slider::new(v, range).suffix(suffix).clamping(egui::SliderClamping::Never)
        }, |v| v * scale);
    }

    fn count(&mut self, ui: &mut Ui, label: &str, key: &str) {
        let value = editor::number(self.doc, self.set, self.part, key).unwrap_or(0.0);
        self.slider(ui, label, key, value, |v| egui::Slider::new(v, 1.0..=20.0).integer(), |v| v);
    }

    /// A distance from the centre, stored as part of [`FULL_SCALE`] and shown in percent.
    fn distance(&mut self, ui: &mut Ui, label: &str, key: &str, default: f32) {
        let stored = editor::number(self.doc, self.set, self.part, key);
        let value = stored.map_or(default, |v| v / FULL_SCALE) * 100.0;
        self.slider(ui, label, key, value, |v| {
            egui::Slider::new(v, 0.0..=100.0).custom_formatter(|v, _| format!("{v:.1}%")).custom_parser(|s| s.trim_end_matches('%').trim().parse().ok())
        }, |v| v / 100.0 * FULL_SCALE);
    }

    fn flag(&mut self, ui: &mut Ui, label: &str, key: &str) {
        let mut on = editor::number(self.doc, self.set, self.part, key).is_some_and(|v| v != 0.0);
        self.label(ui, label);
        if ui.add(toggle(&mut on)).changed() {
            self.set(key, Some(if on { "1" } else { "0" }));
        }
        ui.end_row();
    }

    /// Output over the whole travel to one side, drawn by the engine's own maths.
    fn graph(&mut self, ui: &mut Ui) {
        const STEPS: usize = 64;
        let t = self.t;
        let response = editor::response(self.doc, self.set, self.part);
        // A stick limited to up and down is followed that way.
        let axis = usize::from(editor::number(self.doc, self.set, self.part, "output_axis") == Some(0.0));
        let output = |travel: f32| {
            if self.part.is_stick() {
                let mut input = [0.0; 2];
                input[axis] = travel;
                response.stick(input, self.preference)[axis].abs()
            } else {
                response.trigger(travel, self.preference)
            }
        };
        ui.add_space(8.0);
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width().min(280.0), 140.0), Sense::hover());
        let p = ui.painter();
        p.rect_filled(rect, t.corner_small(), t.raised);
        p.rect_stroke(rect, t.corner_small(), Stroke::new(1.0, t.border), StrokeKind::Inside);
        let plot = rect.shrink(10.0);
        let at = |x: f32, y: f32| pos2(plot.left() + x * plot.width(), plot.bottom() - y * plot.height());
        p.line_segment([at(0.0, 0.0), at(1.0, 1.0)], Stroke::new(1.0, t.border));
        let line: Vec<_> = (0..=STEPS).map(|i| i as f32 / STEPS as f32).map(|x| at(x, output(x))).collect();
        p.add(egui::Shape::line(line, Stroke::new(2.0, t.accent)));
        ui.add_space(2.0);
        let caption = if self.part.is_stick() { t!("Stick movement to output") } else { t!("Trigger pull to output") };
        ui.label(w::caption_text(t, caption));
    }
}
