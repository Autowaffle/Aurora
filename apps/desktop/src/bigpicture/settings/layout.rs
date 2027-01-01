//! A game's controller layout in Big Picture, editable with the controller: the
//! same settings as under Settings → Controller, as rows.

use super::{Row, act, choice, step_act, step_index, toggle};
use crate::bigpicture::{BigPicture, Frame, Page};
use crate::layout_fields as fields;
use client::{BindingChoice, Command, LayoutDocument, LayoutRequest, Output};
use i18n::t;
use model::AppId;
use std::sync::atomic::{AtomicU64, Ordering};
use ui::icons;
use vdf::steam_input::editor::{self, Part, Press, Set};

pub(super) const STICKS: usize = 0;
pub(super) const TRIGGERS: usize = 1;
const SETS: usize = 3;

pub(super) fn tabs() -> [(&'static str, &'static str); 4] {
    [
        (icons::CONTROLLER, t!("Sticks")),
        (icons::SLIDERS, t!("Triggers")),
        (icons::GEAR, t!("Buttons")),
        (icons::STACK, t!("Action sets")),
    ]
}

/// What the on-screen keyboard is naming.
#[derive(Clone, PartialEq)]
enum Named {
    Set(usize),
    /// An entry of an on-screen menu: the set, source and input it is bound to.
    Entry(usize, &'static str, String),
}

pub(crate) struct Editor {
    app: AppId,
    request: LayoutRequest,
    /// The layout as it was filled in, for "Default".
    base: LayoutDocument,
    doc: LayoutDocument,
    set: usize,
    dirty: bool,
    /// Where the layout came from, to say whose it is.
    source: String,
    /// Back was pressed once with unsaved changes.
    leaving: bool,
    /// The input whose target is being chosen, and the kind of press.
    picking: Option<(&'static str, String, &'static str)>,
    /// A row to move the highlight to, and where to scroll the rows, as the
    /// list changes under it.
    jump: Option<(String, f32)>,
    /// Where the list of inputs was scrolled to.
    list_scroll: f32,
    /// The name being typed.
    naming: Option<(Named, String)>,
    /// Where Settings was before, to go back to.
    pub(super) settings_section: usize,
}

impl Editor {
    pub(crate) fn app(&self) -> AppId {
        self.app
    }

    /// The full report, with downloaded layouts, replaces the local one.
    pub(crate) fn on_report(&mut self, key: LayoutRequest, report: &client::InputConfigReport) {
        if key == self.request && !self.dirty {
            self.source.clone_from(&report.active_source);
            self.fill(report.document.clone());
        }
    }

    fn fill(&mut self, doc: Option<LayoutDocument>) {
        self.doc = editor::editable(&doc.unwrap_or_else(LayoutDocument::automatic));
        self.base = self.doc.clone();
        self.dirty = false;
        self.leaving = false;
        self.naming = None;
    }

    pub(crate) fn typing_name(&self) -> bool {
        self.naming.is_some()
    }

    /// The text the on-screen keyboard is editing.
    pub(crate) fn name_mut(&mut self) -> Option<&mut String> {
        self.naming.as_mut().map(|(_, text)| text)
    }

    /// Stop typing, keeping the name. Returns whether a name was being typed.
    pub(crate) fn finish_name(&mut self) -> bool {
        self.apply_name();
        self.naming.take().is_some()
    }

    /// Put the typed name in the layout.
    fn apply_name(&mut self) {
        let Some((what, text)) = self.naming.clone() else { return };
        let before = self.doc.clone();
        match what {
            Named::Set(set) => {
                let clean: String = text.chars().filter(|c| !c.is_control() && *c != '"').take(64).collect();
                if editor::sets(&self.doc).get(set).is_some_and(|s| s.title != clean) {
                    editor::rename_set(&mut self.doc, set, &clean);
                }
            }
            Named::Entry(set, source, input) => {
                let mut presses = editor::presses(&self.doc, set, source, &input);
                if let Some(press) = presses.first_mut() {
                    let mut commands = press.commands();
                    if let Some(first) = commands.first_mut()
                        && editor::command_name(first) != text.trim()
                    {
                        *first = editor::named_command(first, &text);
                        press.set_commands(&commands);
                        editor::set_presses(&mut self.doc, set, source, &input, &presses);
                    }
                }
            }
        }
        self.dirty |= self.doc != before;
    }

    /// Whether going back should wait for a second press, so that unsaved
    /// changes aren't lost to one.
    pub(crate) fn hold_back(&mut self) -> bool {
        let hold = self.dirty && !self.leaving;
        self.leaving = hold;
        hold
    }

    /// Step back out of the list of targets. Returns whether it was open.
    pub(crate) fn close_picker(&mut self) -> bool {
        let Some((source, input, _)) = self.picking.take() else { return false };
        self.jump = Some((format!("layout-slot-{source}-{input}"), self.list_scroll));
        true
    }
}

/// Read the layout `app` runs, and ask for the downloaded one where online.
pub(crate) fn load(f: &mut Frame, app: AppId, settings_section: usize) -> Editor {
    static NEXT: AtomicU64 = AtomicU64::new(1 << 32);
    let account = (f.app.state.steam_id & 0xFFFF_FFFF) as u32;
    let request = LayoutRequest { account, app_id: app, request_id: NEXT.fetch_add(1, Ordering::Relaxed) };
    let install_dir = f.app.local.games.iter().find(|g| g.app_id == app).map(|g| g.install_dir.clone()).unwrap_or_default();
    let report = client::inspect_input_config_local(&f.app.local.steam_root, account, app, &install_dir);
    if f.app.state.phase == client::state::Phase::LoggedIn && f.app.state.link == client::Link::Online {
        f.app.client.send(Command::InspectInputConfig { key: request, install_dir });
    }
    let mut edit = Editor {
        app,
        request,
        base: LayoutDocument::automatic(),
        doc: LayoutDocument::automatic(),
        set: 0,
        dirty: false,
        source: report.active_source.clone(),
        leaving: false,
        picking: None,
        naming: None,
        jump: None,
        list_scroll: 0.0,
        settings_section,
    };
    edit.fill(report.document);
    edit
}

fn editor_of(bp: &mut BigPicture) -> Option<&mut Editor> {
    bp.settings.layout.as_mut()
}

/// Make a change to the layout.
fn change(bp: &mut BigPicture, apply: impl FnOnce(&mut Editor)) {
    if let Some(edit) = editor_of(bp) {
        let before = edit.doc.clone();
        apply(edit);
        edit.leaving = false;
        edit.dirty |= edit.doc != before;
    }
}

fn heading(label: impl Into<String>) -> Row {
    Row::Info { label: label.into(), value: String::new() }
}

fn button(key: impl Into<String>, icon: &'static str, label: impl Into<String>, checked: bool, apply: impl FnOnce(&mut Editor) + 'static) -> Row {
    Row::Button { key: key.into(), icon, label: label.into(), danger: false, checked, act: act(move |bp, _, _| change(bp, apply)) }
}

/// A row that types a name with the on-screen keyboard.
fn name_row(edit: &Editor, key: &str, label: &str, what: Named, name: &str) -> Row {
    let typing = edit.naming.as_ref().filter(|(w, _)| *w == what);
    let shown = match typing {
        Some((_, text)) => format!("{label}  {text}_"),
        None => format!("{label}  {name}"),
    };
    let start = name.to_string();
    Row::Button {
        key: key.into(),
        icon: icons::KEYBOARD,
        label: shown,
        danger: false,
        checked: typing.is_some(),
        act: act(move |bp, _, _| {
            if let Some(edit) = editor_of(bp) {
                edit.naming = Some((what, start));
                bp.osk.reset_focus();
            }
        }),
    }
}

fn set_name(set: &Set) -> String {
    if set.layer { t!("{name} (layer)", name = &set.title) } else { set.title.clone() }
}

/// Adding, naming and removing action sets and layers.
fn set_rows(edit: &Editor, sets: &[Set], rows: &mut Vec<Row>) {
    let layers = sets.iter().filter(|s| s.layer).count();
    if sets.len() > 1
        && let Some(current) = sets.get(edit.set)
    {
        rows.push(name_row(edit, "layout-set-name", t!("Name:"), Named::Set(edit.set), &current.title));
    }
    for (key, label, layer, n) in [
        ("layout-add-set", t!("Add action set"), false, sets.len() - layers + 1),
        ("layout-add-layer", t!("Add layer"), true, layers + 1),
    ] {
        rows.push(button(key, icons::PLUS, label, false, move |edit| {
            let title = if layer { t!("Layer {n}", n = n) } else { t!("Set {n}", n = n) };
            edit.set = editor::add_set(&mut edit.doc, &title, layer, edit.set);
        }));
    }
    // The last action set stays.
    if sets.get(edit.set).is_some_and(|s| s.layer || sets.len() - layers > 1) {
        let label = t!("Remove {name}", name = set_name(&sets[edit.set]));
        rows.push(Row::Button {
            key: "layout-remove-set".into(),
            icon: icons::TRASH,
            label,
            danger: true,
            checked: false,
            act: act(|bp, _, _| {
                change(bp, |edit| {
                    editor::remove_set(&mut edit.doc, edit.set);
                    edit.set = 0;
                });
            }),
        });
    }
}

/// Write the presses of one input back.
fn write(edit: &mut Editor, source: &'static str, input: &str, presses: &[Press]) {
    editor::set_presses(&mut edit.doc, edit.set, source, input, presses);
}

/// The settings of the press at `at`.
fn press_rows(source: &'static str, input: &str, presses: &[Press], at: usize, rows: &mut Vec<Row>) {
    let press = &presses[at];
    let kind = press.kind().to_string();
    // Rows that change one setting of this press.
    let setter = |key: &'static str| {
        let (mut presses, input) = (presses.to_vec(), input.to_string());
        move |edit: &mut Editor, value: String| {
            presses[at].set(key, Some(&value));
            write(edit, source, &input, &presses);
        }
    };
    let flag = |label: &str, key: &'static str, unset: bool| {
        let on = press.number(key).map_or(unset, |v| v != 0.0);
        let mut store = setter(key);
        toggle(format!("layout-press-{key}"), label, "", on, act(move |bp, _, _| {
            change(bp, |edit| store(edit, if on { "0" } else { "1" }.into()));
        }))
    };
    let amount = |label: &str, key: &'static str, unset: f32, (high, step): (f32, f32), unit: &str| {
        let value = press.number(key).unwrap_or(unset);
        let mut store = setter(key);
        choice(
            format!("layout-press-{key}"), label, "", format!("{value:.0}{unit}"),
            value <= 0.0,
            value >= high,
            step_act(move |bp, _, _, delta| {
                let next = match delta {
                    2.. if value >= high => 0.0,
                    d if d < 0 => (value - step).max(0.0),
                    _ => (value + step).min(high),
                };
                change(bp, |edit| store(edit, (next.round() as i64).to_string()));
            }),
        )
    };

    rows.push(heading(t!("Press settings")));
    if kind == "chord" {
        let mask: u64 = press.text("gyro_ratchet_button_mask").and_then(|m| m.parse().ok()).unwrap_or(0);
        let current = fields::PARTNERS.iter().position(|(bit, _)| mask == 1 << bit);
        let names = fields::PARTNERS.iter().map(|(_, name)| name.to_string()).collect();
        let mut store = setter("gyro_ratchet_button_mask");
        rows.push(options("layout-press-partner".into(), t!("Pressed together with"), current, "", names, move |edit, i| {
            store(edit, (1u64 << fields::PARTNERS[i].0).to_string());
        }));
    }
    rows.push(flag(t!("Toggle"), "toggle", false));
    rows.push(flag(t!("Turbo"), "hold_repeats", false));
    if press.number("hold_repeats").is_some_and(|v| v != 0.0) {
        rows.push(amount(t!("Turbo interval"), "repeat_rate", 100.0, (2000.0, 10.0), " ms"));
    }
    if press.commands().len() > 1 {
        rows.push(flag(t!("Cycle through commands"), "cycle", false));
    }
    rows.push(flag(t!("Interruptible"), "interruptable", kind == "Full_Press"));
    match kind.as_str() {
        "Soft_Press" => {
            let percent = press.number("activation_threshold").map_or(10.0, |v| v / 32767.0 * 100.0);
            let mut store = setter("activation_threshold");
            rows.push(choice(
                "layout-press-point", t!("Soft press point"), "", format!("{percent:.0}%"),
                percent <= 0.0,
                percent >= 100.0,
                step_act(move |bp, _, _, delta| {
                    let next = match delta {
                        2.. if percent >= 100.0 => 0.0,
                        d if d < 0 => (percent - 5.0).max(0.0),
                        _ => (percent + 5.0).min(100.0),
                    };
                    change(bp, |edit| store(edit, ((next / 100.0 * 32767.0).round() as i64).to_string()));
                }),
            ));
            let styles = fields::trigger_styles();
            let stored = press.text("soft_press_sytle").unwrap_or_else(|| "0".into());
            let current = styles.iter().position(|(id, _)| *id == stored);
            let names = styles.iter().map(|(_, name)| name.to_string()).collect();
            let mut store = setter("soft_press_sytle");
            rows.push(options("layout-press-style".into(), t!("Trigger style"), current, &stored, names, move |edit, i| {
                store(edit, fields::trigger_styles()[i].0.to_string());
            }));
            rows.push(flag(t!("Active below the point"), "edge_binding_invert", false));
        }
        "Long_Press" => rows.push(amount(t!("Long press time"), "long_press_time", 450.0, (2000.0, 50.0), " ms")),
        "Double_Press" => {
            let key = if press.number("double_tap_time").is_some() { "double_tap_time" } else { "doubetap_max_duration" };
            rows.push(amount(t!("Double press time"), key, 193.0, (2000.0, 25.0), " ms"));
        }
        _ => {}
    }
    rows.push(amount(t!("Start delay"), "delay_start", 0.0, (2000.0, 50.0), " ms"));
    rows.push(amount(t!("End delay"), "delay_end", 0.0, (2000.0, 50.0), " ms"));
}

/// A row stepping through named values.
fn options(
    key: String, label: &str, current: Option<usize>, unnamed: &str, names: Vec<String>,
    apply: impl FnOnce(&mut Editor, usize) + 'static,
) -> Row {
    let len = names.len();
    let value = current.and_then(|i| names.get(i)).cloned().unwrap_or_else(|| unnamed.to_string());
    choice(
        key, label, "", value,
        current == Some(0),
        current.is_some_and(|i| i + 1 >= len),
        step_act(move |bp, _, _, delta| {
            let next = current.map_or(0, |i| step_index(len, i, delta, delta > 1));
            change(bp, |edit| apply(edit, next));
        }),
    )
}

/// One part of one set, and the rows for its settings.
struct PartRows<'a> {
    doc: &'a LayoutDocument,
    set: usize,
    part: Part,
    name: &'static str,
    rows: Vec<Row>,
}

impl PartRows<'_> {
    fn key(&self, setting: &str) -> String {
        format!("layout-{}-{}-{setting}", self.set, self.name)
    }

    /// A setting with named values, `default` being the one an unset key means.
    fn named(&mut self, label: &str, setting: &'static str, default: Option<usize>, table: &[(&'static str, &'static str)]) {
        let stored = editor::text(self.doc, self.set, self.part, setting);
        let current = stored.as_ref().map_or(default, |v| table.iter().position(|(id, _)| id == v));
        let ids: Vec<&'static str> = table.iter().map(|(id, _)| *id).collect();
        let names = table.iter().map(|(_, name)| name.to_string()).collect();
        let (set, part) = (self.set, self.part);
        self.rows.push(options(self.key(setting), label, current, stored.as_deref().unwrap_or_default(), names, move |edit, i| {
            editor::set_setting(&mut edit.doc, set, part, setting, Some(ids[i]));
        }));
    }

    /// A number shown as `shown(value)`, stepping within `range`.
    #[allow(clippy::too_many_arguments)]
    fn stepped(
        &mut self, label: &str, setting: &'static str, value: f32, range: (f32, f32), step: f32,
        shown: String, store: impl Fn(f32) -> f32 + 'static,
    ) {
        let (set, part) = (self.set, self.part);
        let (low, high) = range;
        self.rows.push(choice(
            self.key(setting), label, "", shown,
            value <= low,
            value >= high,
            step_act(move |bp, _, _, delta| {
                // A on the last value starts over.
                let next = match delta {
                    2.. if value >= high => low,
                    d if d < 0 => (value - step).max(low),
                    _ => (value + step).min(high),
                };
                change(bp, |edit| {
                    editor::set_setting(&mut edit.doc, set, part, setting, Some(&(store(next).round() as i64).to_string()));
                });
            }),
        ));
    }

    fn number(&mut self, label: &str, setting: &'static str, default: f32, range: (f32, f32), step: f32, unit: &str) {
        let value = editor::number(self.doc, self.set, self.part, setting).unwrap_or(default);
        self.stepped(label, setting, value, range, step, format!("{value:.0}{unit}"), |v| v);
    }

    /// A number stored `scale` times what is shown.
    #[allow(clippy::too_many_arguments)]
    fn scaled(&mut self, label: &str, setting: &'static str, default: f32, range: (f32, f32), step: f32, unit: &str, scale: f32) {
        let value = editor::number(self.doc, self.set, self.part, setting).map_or(default, |v| v / scale);
        let shown = format!("{}{unit}", (value * 10.0).round() / 10.0);
        self.stepped(label, setting, value, range, step, shown, move |v| v * scale);
    }

    /// A distance from the centre, stored in Steam's units and shown in percent.
    fn distance(&mut self, label: &str, setting: &'static str, default: f32) {
        let value = editor::number(self.doc, self.set, self.part, setting).map_or(default, |v| v / 32767.0) * 100.0;
        self.stepped(label, setting, value, (0.0, 100.0), 1.0, format!("{value:.0}%"), |v| v / 100.0 * 32767.0);
    }

    fn flag(&mut self, label: &str, setting: &'static str) {
        let on = editor::number(self.doc, self.set, self.part, setting).is_some_and(|v| v != 0.0);
        let (set, part) = (self.set, self.part);
        self.rows.push(toggle(self.key(setting), label, "", on, act(move |bp, _, _| {
            change(bp, |edit| editor::set_setting(&mut edit.doc, set, part, setting, Some(if on { "0" } else { "1" })));
        })));
    }

    fn curve(&mut self) {
        self.named(t!("Response curve"), "curve_exponent", Some(0), &fields::curves());
        if editor::number(self.doc, self.set, self.part, "curve_exponent") == Some(5.0) {
            let straight = if self.part.is_stick() { 200.0 } else { 1000.0 };
            self.number(t!("Custom curve"), "custom_curve_exponent", straight, (10.0, 2000.0), 10.0, "");
        }
    }

    fn dampening(&mut self) {
        self.named(t!("Trigger dampening"), "mouse_dampening_trigger", Some(0), &fields::dampening());
        if editor::number(self.doc, self.set, self.part, "mouse_dampening_trigger").is_some_and(|v| v > 0.0) {
            self.number(t!("Dampening amount"), "mouse_trigger_clamp_amount", 50.0, (0.0, 100.0), 5.0, "%");
        }
    }

    fn deadzone(&mut self) {
        let current = fields::deadzone_in_use(self.doc, self.set, self.part);
        self.named(t!("Deadzone"), "deadzone_enable_type", Some(current), &fields::deadzones());
        // The row shows what is in use, not only what is stored.
        if current != 1 {
            return;
        }
        self.distance(t!("Inner deadzone"), "deadzone_inner_radius", 0.0);
        self.distance(t!("Outer deadzone"), "deadzone_outer_radius", 1.0);
        if self.part.is_stick() {
            self.named(t!("Deadzone shape"), "deadzone_shape", Some(1), &fields::shapes());
        }
    }

    fn mode(&mut self, mode: Option<&str>) {
        let modes = fields::modes();
        let current = mode.and_then(|mode| modes.iter().position(|(id, _)| *id == mode));
        let names = modes.iter().map(|(_, name)| name.to_string()).collect();
        let (set, part) = (self.set, self.part);
        self.rows.push(options(self.key("mode"), t!("Mode"), current, &fields::mode_name(mode), names, move |edit, i| {
            editor::set_mode(&mut edit.doc, set, part, modes[i].0);
        }));
    }

    fn settings(&mut self) {
        let mode = editor::mode(self.doc, self.set, self.part);
        if self.part.is_stick() {
            self.mode(mode.as_deref());
        }
        let right = usize::from(matches!(self.part, Part::RightStick | Part::RightTrigger));
        match mode.as_deref().unwrap_or_default() {
            "joystick_move" | "joystick_camera" | "mouse_joystick" => {
                self.named(t!("Acts as"), "output_joystick", Some(right), &fields::stick_outputs());
                self.curve();
                self.deadzone();
                self.number(t!("Horizontal sensitivity"), "sensitivity_horiz_scale", 100.0, (0.0, 300.0), 5.0, "%");
                self.number(t!("Vertical sensitivity"), "sensitivity_vert_scale", 100.0, (0.0, 300.0), 5.0, "%");
                self.flag(t!("Invert horizontal"), "invert_x");
                self.flag(t!("Invert vertical"), "invert_y");
                self.named(t!("Output axis"), "output_axis", Some(0), &fields::output_axes());
                self.distance(t!("Anti-deadzone"), "anti_deadzone", 0.0);
                self.distance(t!("Anti-deadzone buffer"), "anti_deadzone_buffer", 0.0);
                if mode.as_deref() != Some("joystick_move") {
                    self.number(t!("Camera sensitivity"), "sensitivity", 100.0, (10.0, 1000.0), 10.0, "%");
                    self.distance(t!("Minimum output across"), "mousejoystick_deadzone_x", 0.0);
                    self.distance(t!("Minimum output up and down"), "mousejoystick_deadzone_y", 0.0);
                }
                self.dampening();
            }
            "joystick_mouse" | "absolute_mouse" | "relative_mouse" => {
                self.number(t!("Mouse speed"), "sensitivity", 100.0, (10.0, 1000.0), 10.0, "%");
                self.curve();
                self.deadzone();
                self.flag(t!("Invert horizontal"), "invert_x");
                self.flag(t!("Invert vertical"), "invert_y");
                self.number(t!("Movement threshold"), "mouse_move_threshold", 0.0, (0.0, 50.0), 1.0, "");
                self.dampening();
            }
            "flickstick" => {
                self.number(t!("Mouse dots per full turn"), "flickstick_rotation_sensitivity", 6545.0, (500.0, 30000.0), 250.0, "");
                self.scaled(t!("Sweep sensitivity"), "flickstick_sweep_sensitivity", 1.0, (0.0, 6.0), 0.5, "x", 8.0);
                self.distance(t!("Flick starts at"), "deadzone_inner_radius", 0.6);
                self.named(t!("Snap angle"), "flickstick_snap_mode", Some(0), &fields::snap_angles());
                if editor::number(self.doc, self.set, self.part, "flickstick_snap_mode") == Some(5.0) {
                    self.scaled(t!("Front angle deadzone"), "flickstick_forward_deadzone_angle", 7.0, (0.0, 180.0), 1.0, "°", 4.0);
                }
                self.scaled(t!("Flick tightness"), "flickstick_snap_tightness", 80.0, (0.0, 100.0), 5.0, "%", 0.8);
                self.scaled(t!("Sweep tightness"), "flickstick_sweep_tightness", 70.0, (0.0, 100.0), 5.0, "%", 0.8);
                self.scaled(t!("Release dampening speed"), "flickstick_depression_speed", 2.5, (0.0, 10.0), 0.5, "u/s", 8.0);
                self.number(t!("Rotation offset"), "rotation", 0.0, (-180.0, 180.0), 5.0, "°");
                self.flag(t!("Flick as soon as the set comes on"), "flickstick_allow_flick_on_awake");
                self.flag(t!("Invert horizontal"), "invert_x");
            }
            "mouse_region" => {
                self.number(t!("Position across"), "position_x", 50.0, (0.0, 100.0), 5.0, "%");
                self.number(t!("Position up"), "position_y", 50.0, (0.0, 100.0), 5.0, "%");
                self.number(t!("Size"), "scale", 80.0, (5.0, 200.0), 5.0, "%");
                self.number(t!("Width"), "sensitivity_horiz_scale", 100.0, (0.0, 300.0), 5.0, "%");
                self.number(t!("Height"), "sensitivity_vert_scale", 100.0, (0.0, 300.0), 5.0, "%");
                self.deadzone();
                self.flag(t!("Center the cursor when this comes on"), "teleport_start");
                self.flag(t!("Invert horizontal"), "invert_x");
                self.flag(t!("Invert vertical"), "invert_y");
                self.number(t!("Rotation offset"), "rotation", 0.0, (-180.0, 180.0), 5.0, "°");
            }
            mode @ ("radial_menu" | "touch_menu" | "hotbar") => {
                let height = if mode == "hotbar" { 85.0 } else { 50.0 };
                self.number(t!("Menu entries"), "touch_menu_button_count", 0.0, (1.0, 20.0), 1.0, "");
                // A stick's radial menu sends on release where nothing is named.
                let unnamed = if mode == "radial_menu" && self.part.is_stick() { 2 } else { 0 };
                self.named(t!("Picks an entry on"), "touchmenu_button_fire_type", Some(unnamed), &fields::fire_types());
                self.number(t!("Size"), "touch_menu_scale", 100.0, (50.0, 200.0), 10.0, "%");
                self.number(t!("Opacity"), "touch_menu_opacity", 90.0, (10.0, 100.0), 10.0, "%");
                self.number(t!("Position across"), "touch_menu_position_x", 50.0, (0.0, 100.0), 5.0, "%");
                self.number(t!("Position down"), "touch_menu_position_y", height, (0.0, 100.0), 5.0, "%");
            }
            "scrollwheel" => {
                self.number(t!("Degrees per step"), "scroll_angle", 90.0, (5.0, 180.0), 5.0, "°");
                self.flag(t!("Invert direction"), "scroll_invert");
            }
            "trigger" => {
                // Unnamed, a trigger lets go as the pull eases, so not "simple".
                self.named(t!("Trigger style"), "adaptive_threshold", Some(1), &fields::trigger_styles());
                self.distance(t!("Soft pull point"), "edge_binding_radius", 0.38);
                self.named(t!("Acts as"), "output_trigger", Some(right), &fields::trigger_outputs());
                self.curve();
                self.deadzone();
            }
            _ => {}
        }
    }
}

fn summary(doc: &LayoutDocument, set: usize, source: &str, input: &str, sets: &[Set]) -> String {
    if source == "gyro" {
        let output = doc.overrides().find(|(c, _)| *c == client::Control::Gyro).map(|(_, o)| o);
        return output.map_or_else(|| t!("Default").to_string(), |o| o.display_label());
    }
    let presses = editor::presses(doc, set, source, input);
    let first = presses.first().and_then(|p| p.commands().first().map(|c| fields::describe(&editor::parse_command(c), sets)));
    match (first, presses.len()) {
        (Some(label), 0 | 1) => label,
        (Some(label), n) => format!("{label} +{}", n - 1),
        (None, _) => "–".into(),
    }
}

/// The inputs, or the targets of the one being set.
fn buttons(edit: &Editor, sets: &[Set], rows: &mut Vec<Row>) {
    let sections = fields::sections(&edit.doc, edit.set);
    let Some((source, input, kind)) = &edit.picking else {
        for (heading_text, slots) in sections {
            rows.push(heading(heading_text));
            for slot in slots {
                let label = format!("{}:  {}", slot.name, summary(&edit.doc, edit.set, slot.source, &slot.input, sets));
                let key = format!("layout-slot-{}-{}", slot.source, slot.input);
                rows.push(Row::Button {
                    key,
                    icon: icons::CONTROLLER,
                    label,
                    danger: false,
                    checked: false,
                    act: act(move |bp, _, _| {
                        let scrolled = bp.scroller("rows").pos;
                        change(bp, |edit| {
                            edit.list_scroll = scrolled;
                            edit.picking = Some((slot.source, slot.input, "Full_Press"));
                            edit.jump = Some(("layout-kind".into(), 0.0));
                        });
                    }),
                });
            }
        }
        return;
    };
    let (source, input, kind, set) = (*source, input.clone(), *kind, edit.set);
    let name = sections.iter().flat_map(|(_, s)| s).find(|s| s.source == source && s.input == input).map(|s| s.name.clone());
    rows.push(button("layout-back", icons::CARET_LEFT, t!("Back to the list"), false, |edit| {
        edit.close_picker();
    }));
    rows.push(heading(name.unwrap_or_default()));

    if source == "gyro" {
        let current = edit.doc.overrides().find(|(c, _)| *c == client::Control::Gyro).map(|(_, o)| o);
        rows.push(button("layout-gyro-default", icons::RESTORE, t!("Default"), current.is_none(), |edit| {
            edit.doc.clear_binding(client::Control::Gyro);
        }));
        for output in [Output::Unassigned, Output::Pad(client::Control::LeftStick), Output::Pad(client::Control::RightStick), Output::MouseMove] {
            let checked = current.as_ref() == Some(&output);
            rows.push(button(format!("layout-gyro-{}", output.encode()), icons::CONTROLLER, output.display_label(), checked, move |edit| {
                edit.doc.set_binding(client::Control::Gyro, &output);
            }));
        }
        return;
    }

    let presses = editor::presses(&edit.doc, set, source, &input);
    if input.starts_with("touch_menu_button_")
        && let Some(first) = presses.first().and_then(|p| p.commands().into_iter().next())
    {
        let what = Named::Entry(set, source, input.clone());
        rows.push(name_row(edit, "layout-entry-name", t!("Name in the menu"), what, editor::command_name(&first)));
    }
    let kinds = editor::PRESS_KINDS;
    let names = kinds.iter().map(|k| fields::kind_label(k)).collect();
    rows.push(options("layout-kind".into(), t!("Press"), kinds.iter().position(|k| *k == kind), kind, names, move |edit, i| {
        if let Some(picking) = &mut edit.picking {
            picking.2 = kinds[i];
        }
    }));
    let at = presses.iter().position(|p| p.kind() == kind);
    let current = at.and_then(|i| presses[i].commands().first().map(|c| editor::parse_command(c)));

    let (now, path) = (presses.clone(), input.clone());
    rows.push(button("layout-nothing", icons::TRASH, t!("Unassigned"), at.is_none(), move |edit| {
        let mut presses = now;
        presses.retain(|p| p.kind() != kind);
        editor::set_presses(&mut edit.doc, set, source, &path, &presses);
    }));
    let (path, base_sets) = (input.clone(), sets.len());
    rows.push(button("layout-default", icons::RESTORE, t!("Default"), false, move |edit| {
        let original = if editor::sets(&edit.base).len() == base_sets {
            edit.base.clone()
        } else {
            editor::editable(&LayoutDocument::automatic())
        };
        let presses = editor::presses(&original, set, source, &path);
        editor::set_presses(&mut edit.doc, set, source, &path, &presses);
    }));

    if let Some(at) = at {
        press_rows(source, &input, &presses, at, rows);
    }

    for (heading_text, commands) in fields::targets(&edit.doc, sets) {
        rows.push(heading(heading_text));
        for (command, label) in commands {
            let checked = current.as_ref() == Some(&command);
            let (now, path) = (presses.clone(), input.clone());
            let text = editor::command_text(&command);
            rows.push(button(format!("layout-target-{text}"), icons::CONTROLLER, label, checked, move |edit| {
                let mut presses = now;
                match at {
                    Some(i) => {
                        let mut commands = presses[i].commands();
                        match commands.first_mut() {
                            Some(first) => *first = text,
                            None => commands.push(text),
                        }
                        presses[i].set_commands(&commands);
                    }
                    None => {
                        let mut press = Press::new(&text);
                        press.set_kind(kind);
                        // A chord needs a second button: the first that isn't this one.
                        if kind == "chord" {
                            let (bit, _) = fields::PARTNERS[usize::from(path == "button_a")];
                            press.set("gyro_ratchet_button_mask", Some(&(1u64 << bit).to_string()));
                        }
                        presses.push(press);
                    }
                }
                editor::set_presses(&mut edit.doc, set, source, &path, &presses);
            }));
        }
    }
}

pub(super) fn rows(bp: &mut BigPicture, tab: usize) -> Vec<Row> {
    if let Some(edit) = &mut bp.settings.layout {
        edit.apply_name();
    }
    if let Some((key, scrolled)) = bp.settings.layout.as_mut().and_then(|e| e.jump.take()) {
        let app = bp.settings.layout.as_ref().map(Editor::app);
        bp.focus.current = Some(super::row_id(app, tab, &key));
        let scroll = bp.scroller("rows");
        (scroll.pos, scroll.target) = (scrolled, scrolled);
    }
    let Some(edit) = &bp.settings.layout else { return Vec::new() };
    let (app, sets) = (edit.app, editor::sets(&edit.doc));
    let mut rows = Vec::new();
    let picking = edit.picking.is_some() && tab != STICKS && tab != TRIGGERS && tab != SETS;

    if !picking {
        let dirty = edit.dirty;
        if edit.leaving {
            rows.push(heading(t!("Unsaved changes. Go back again to leave without saving.")));
        } else if let Some(showing) = fields::showing(&client::app_binding(app), &edit.source) {
            rows.push(heading(showing));
        }
        rows.push(Row::Button {
            key: "layout-save".into(),
            icon: icons::CHECK,
            label: if dirty { t!("Save & Apply").into() } else { t!("No unsaved changes").into() },
            danger: false,
            checked: false,
            act: act(move |bp, f, _| save(bp, f)),
        });
        if client::app_binding(app) != BindingChoice::Auto {
            rows.push(Row::Button {
                key: "layout-reset".into(),
                icon: icons::RESTORE,
                label: t!("Reset").into(),
                danger: false,
                checked: false,
                act: act(move |bp, f, _| {
                    client::set_app_binding(app, BindingChoice::Auto);
                    let section = editor_of(bp).map_or(0, |e| e.settings_section);
                    bp.settings.layout = Some(load(f, app, section));
                }),
            });
        }
        // Not on the sets tab, so that a name being typed stays above the keyboard.
        if tab != SETS {
            let rumble = editor::rumble(&edit.doc);
            let choices = [None, Some(true), Some(false)];
            rows.push(options(
                "layout-rumble".into(), t!("Controller vibration (rumble)"), choices.iter().position(|c| *c == rumble), "",
                vec![t!("Default").into(), t!("On").into(), t!("Off").into()],
                move |edit, i| editor::set_rumble(&mut edit.doc, choices[i]),
            ));
        }
        if sets.len() > 1 {
            let names = sets.iter().map(set_name).collect();
            rows.push(options("layout-set".into(), t!("Action set"), Some(edit.set), "", names, |edit, i| edit.set = i));
        }
    }

    match tab {
        STICKS | TRIGGERS => {
            let parts = if tab == STICKS {
                [(Part::LeftStick, "left", t!("Left stick")), (Part::RightStick, "right", t!("Right stick"))]
            } else {
                [(Part::LeftTrigger, "lt", t!("Left trigger")), (Part::RightTrigger, "rt", t!("Right trigger"))]
            };
            for (part, name, title) in parts {
                rows.push(heading(title));
                let mut part_rows = PartRows { doc: &edit.doc, set: edit.set, part, name, rows: Vec::new() };
                part_rows.settings();
                rows.append(&mut part_rows.rows);
            }
        }
        SETS => set_rows(edit, &sets, &mut rows),
        _ => buttons(edit, &sets, &mut rows),
    }
    rows
}

fn save(bp: &mut BigPicture, f: &mut Frame) {
    let Some(edit) = editor_of(bp) else { return };
    if !edit.dirty {
        return;
    }
    let account = (f.app.state.steam_id & 0xFFFF_FFFF) as u32;
    if edit.doc.title().is_none() {
        edit.doc.set_title("Custom Layout");
    }
    match client::save_custom_layout(account, edit.app, &edit.doc) {
        Ok(choice) => {
            client::set_app_binding(edit.app, choice);
            edit.base = edit.doc.clone();
            edit.dirty = false;
        }
        Err(err) => tracing::warn!("could not save the controller layout: {err}"),
    }
}

/// The page is on top: keep the editor for its game.
pub(super) fn ensure(bp: &mut BigPicture, f: &mut Frame, app: AppId) {
    if bp.settings.layout.as_ref().is_none_or(|e| e.app() != app) {
        let section = bp.settings.section;
        bp.settings.layout = Some(load(f, app, section));
        bp.settings.section = STICKS;
    }
}

/// The page to open for a game's layout.
pub(crate) fn page_for(app: AppId) -> Page {
    Page::ControllerLayout(app)
}
