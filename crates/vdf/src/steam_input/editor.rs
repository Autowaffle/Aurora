//! Reading and changing the sticks and triggers of a layout, for Water's editor.
//!
//! Everything here works on a copy in memory, in Steam's own layout format, so
//! what is saved runs through the same engine as a layout made in Steam.

use super::{CHANGE_PRESET_NEXT, CHANGE_PRESET_PREVIOUS, GAMEPAD, Response, Settings, Source};
use crate::controller::{Control, LayoutDocument, Output};
use crate::{Obj, Value};

/// The analog parts of a controller that can be set up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    LeftStick,
    RightStick,
    LeftTrigger,
    RightTrigger,
}

impl Part {
    fn source(self) -> Source {
        match self {
            Self::LeftStick => Source::LeftStick,
            Self::RightStick => Source::RightStick,
            Self::LeftTrigger => Source::LeftTrigger,
            Self::RightTrigger => Source::RightTrigger,
        }
    }

    /// Steam's name for it in a new preset entry.
    fn name(self) -> &'static str {
        match self {
            Self::LeftStick => "joystick",
            Self::RightStick => "right_joystick",
            Self::LeftTrigger => "left_trigger",
            Self::RightTrigger => "right_trigger",
        }
    }

    pub fn control(self) -> Control {
        match self {
            Self::LeftStick => Control::LeftStick,
            Self::RightStick => Control::RightStick,
            Self::LeftTrigger => Control::LT,
            Self::RightTrigger => Control::RT,
        }
    }

    pub fn is_stick(self) -> bool {
        matches!(self, Self::LeftStick | Self::RightStick)
    }
}

/// An action set or layer of a layout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Set {
    pub title: String,
    pub layer: bool,
}

/// `doc` with something to edit: a layout without any sets (Water's plain
/// remaps, or none at all) gets the plain gamepad underneath.
pub fn editable(doc: &LayoutDocument) -> LayoutDocument {
    if blocks(doc.mappings(), "preset").next().is_some() {
        return doc.clone();
    }
    let mut full = LayoutDocument::parse(GAMEPAD).expect("built-in layout");
    if let Some(title) = doc.title() {
        full.set_title(title);
    }
    for (input, output) in doc.overrides() {
        full.set_binding(input, &output);
    }
    set_rumble(&mut full, rumble(doc));
    full
}

/// Water's own key for a layout's vibration; Steam keeps this outside layouts.
const RUMBLE: &str = "water_rumble";

pub fn rumble(doc: &LayoutDocument) -> Option<bool> {
    doc.mappings().str(RUMBLE).map(|v| v != "0")
}

pub fn set_rumble(doc: &mut LayoutDocument, on: Option<bool>) {
    let m = doc.mappings_mut();
    match on {
        Some(on) => put(m, RUMBLE, Value::Str(if on { "1" } else { "0" }.into())),
        None => m.0.retain(|(k, _)| !k.eq_ignore_ascii_case(RUMBLE)),
    }
}

fn blocks<'a>(node: &'a Obj, name: &'a str) -> impl Iterator<Item = &'a Obj> {
    node.iter().filter(move |(k, _)| k.eq_ignore_ascii_case(name)).filter_map(|(_, v)| v.as_obj())
}

/// The presets in Steam's order, as positions among the document's `preset` blocks.
fn order(m: &Obj) -> Vec<usize> {
    let ids: Vec<u32> = blocks(m, "preset").map(|p| p.str("id").and_then(|id| id.parse().ok()).unwrap_or(u32::MAX)).collect();
    let mut order: Vec<usize> = (0..ids.len()).collect();
    order.sort_by_key(|&i| ids[i]);
    order
}

fn preset(m: &Obj, set: usize) -> Option<&Obj> {
    let at = *order(m).get(set)?;
    blocks(m, "preset").nth(at)
}

pub fn sets(doc: &LayoutDocument) -> Vec<Set> {
    let m = doc.mappings();
    let presets: Vec<&Obj> = blocks(m, "preset").collect();
    order(m).into_iter().map(|i| {
        let name = presets[i].str("name").unwrap_or_default();
        let find = |key| m.obj(key).and_then(|sets| sets.obj(name));
        let layer = find("action_layers");
        let title = layer.or_else(|| find("actions")).and_then(|s| s.str("title"))
            .filter(|t| !t.is_empty() && !t.starts_with('#')).unwrap_or(name);
        Set { title: title.to_string(), layer: layer.is_some() }
    }).collect()
}

/// The preset entry `"<group id>" "<source> active"` of a source.
fn entry(preset: &Obj, source: Source, state: &str) -> impl Iterator<Item = String> {
    preset.obj("group_source_bindings").into_iter().flat_map(Obj::iter).filter_map(move |(id, value)| {
        let mut words = value.as_str()?.split_whitespace();
        let matches = Source::parse(words.next()?) == Some(source)
            && words.next()?.eq_ignore_ascii_case(state)
            && words.next().is_none();
        matches.then(|| id.to_string())
    })
}

fn group_by_id<'a>(m: &'a Obj, id: &str) -> Option<&'a Obj> {
    blocks(m, "group").find(|g| g.str("id") == Some(id))
}

fn group(doc: &LayoutDocument, set: usize, part: Part) -> Option<&Obj> {
    active(doc, set, part.source())
}

fn active(doc: &LayoutDocument, set: usize, source: Source) -> Option<&Obj> {
    let m = doc.mappings();
    let id = entry(preset(m, set)?, source, "active").last()?;
    group_by_id(m, &id)
}

/// The mode a part is in, or `None` where the set leaves it alone.
pub fn mode(doc: &LayoutDocument, set: usize, part: Part) -> Option<String> {
    Some(group(doc, set, part)?.str("mode").unwrap_or_default().to_ascii_lowercase())
}

fn settings(doc: &LayoutDocument, set: usize, part: Part) -> Settings {
    group(doc, set, part).map(Settings::of).unwrap_or_default()
}

pub fn text(doc: &LayoutDocument, set: usize, part: Part, key: &str) -> Option<String> {
    settings(doc, set, part).text(key).map(str::to_string)
}

pub fn number(doc: &LayoutDocument, set: usize, part: Part, key: &str) -> Option<f32> {
    settings(doc, set, part).number(key)
}

/// How the part turns its movement into output, as the engine will run it.
pub fn response(doc: &LayoutDocument, set: usize, part: Part) -> Response {
    let settings = settings(doc, set, part);
    if part.is_stick() { Response::from_settings(&settings) } else { Response::for_trigger(&settings) }
}

/// The value stored under `key`, replacing every spelling of it.
fn put(node: &mut Obj, key: &str, value: Value) {
    node.0.retain(|(k, _)| !k.eq_ignore_ascii_case(key));
    node.0.push((key.to_string(), value));
}

fn child<'a>(node: &'a mut Obj, name: &str) -> &'a mut Obj {
    if node.obj(name).is_none() {
        put(node, name, Value::Obj(Obj::default()));
    }
    node.0.iter_mut()
        .find_map(|(k, v)| match v {
            Value::Obj(o) if k.eq_ignore_ascii_case(name) => Some(o),
            _ => None,
        })
        .expect("just added")
}

fn nth_block<'a>(node: &'a mut Obj, name: &str, at: usize) -> Option<&'a mut Obj> {
    node.0.iter_mut()
        .filter_map(|(k, v)| match v {
            Value::Obj(o) if k.eq_ignore_ascii_case(name) => Some(o),
            _ => None,
        })
        .nth(at)
}

/// Change one setting, or take it out with `None`. Does nothing where the set
/// has no group for the part; give it a mode first.
pub fn set_setting(doc: &mut LayoutDocument, set: usize, part: Part, key: &str, value: Option<&str>) {
    let Some(id) = group(doc, set, part).and_then(|g| g.str("id")).map(str::to_string) else { return };
    let m = doc.mappings_mut();
    let Some(at) = blocks(m, "group").position(|g| g.str("id") == Some(id.as_str())) else { return };
    let Some(node) = nth_block(m, "group", at) else { return };
    let settings = child(node, "settings");
    match value {
        Some(value) => put(settings, key, Value::Str(value.to_string())),
        None => settings.0.retain(|(k, _)| !k.eq_ignore_ascii_case(key)),
    }
}

/// Switch a part to another mode. As in Steam, each mode keeps its own group,
/// so switching back finds the old settings again.
pub fn set_mode(doc: &mut LayoutDocument, set: usize, part: Part, new: &str) {
    if mode(doc, set, part).as_deref() == Some(new) {
        return;
    }
    let m = doc.mappings();
    let Some(&at) = order(m).get(set) else { return };
    let Some(preset_node) = blocks(m, "preset").nth(at) else { return };
    let current = entry(preset_node, part.source(), "active").last();
    let kept = entry(preset_node, part.source(), "inactive")
        .find(|id| group_by_id(m, id).and_then(|g| g.str("mode")).is_some_and(|mode| mode.eq_ignore_ascii_case(new)));

    let (id, created) = match kept {
        Some(id) => (id, None),
        None => {
            let next = blocks(m, "group").filter_map(|g| g.str("id")?.parse::<u32>().ok()).max().map_or(0, |n| n + 1);
            let id = next.to_string();
            // The click and the outer ring stay what they were.
            let mut inputs = Obj::default();
            let old = current.as_deref().and_then(|id| group_by_id(m, id)).and_then(|g| g.obj("inputs"));
            for (name, value) in old.into_iter().flat_map(Obj::iter) {
                if new != "none" && (name.eq_ignore_ascii_case("click") || name.eq_ignore_ascii_case("edge")) {
                    inputs.0.push((name.to_string(), value.clone()));
                }
            }
            if new == "dpad" {
                for (name, command) in [("dpad_north", "DPAD_UP"), ("dpad_south", "DPAD_DOWN"), ("dpad_east", "DPAD_RIGHT"), ("dpad_west", "DPAD_LEFT")] {
                    let binding = Obj::default().with("binding", format!("xinput_button {command}"));
                    let press = Obj::default().with_obj("bindings", binding);
                    inputs = inputs.with_obj(name, Obj::default().with_obj("activators", Obj::default().with_obj("Full_Press", press)));
                }
            }
            let mut node = Obj::default().with("id", id.clone()).with("mode", new).with_obj("inputs", inputs);
            if super::menu_kind(new).is_some() {
                // A menu without places would have nothing to pick.
                // A radial menu's first entry is its middle, so it takes one more.
                let count = if new == "radial_menu" { "5" } else { "4" };
                node = node.with_obj("settings", Obj::default().with("touch_menu_button_count", count));
            }
            (id, Some(node))
        }
    };

    let m = doc.mappings_mut();
    if let Some(node) = created {
        // Groups come before the presets that name them.
        let before = m.0.iter().position(|(k, _)| k.eq_ignore_ascii_case("preset")).unwrap_or(m.0.len());
        m.0.insert(before, ("group".into(), Value::Obj(node)));
    }
    let Some(preset_node) = nth_block(m, "preset", at) else { return };
    let entries = child(preset_node, "group_source_bindings");
    if let Some(current) = current {
        put(entries, &current, Value::Str(format!("{} inactive", part.name())));
    }
    put(entries, &id, Value::Str(format!("{} active", part.name())));
}

/// Water's own remap of a whole stick or trigger, which wins over the layout.
pub fn remapped(doc: &LayoutDocument, part: Part) -> Option<Output> {
    doc.overrides().find(|(input, _)| *input == part.control()).map(|(_, output)| output)
}

// ------------------------------------------------------------------ presses

/// The kinds of press, by the names Steam writes.
pub const PRESS_KINDS: [&str; 7] = ["Full_Press", "Long_Press", "Double_Press", "Start_Press", "release", "Soft_Press", "chord"];

/// One way of pressing an input and what it then does, as the layout stores it.
#[derive(Debug, Clone, PartialEq)]
pub struct Press {
    kind: String,
    node: Obj,
}

impl Press {
    pub fn new(command: &str) -> Self {
        let bindings = Obj::default().with("binding", command);
        Self { kind: PRESS_KINDS[0].to_string(), node: Obj::default().with_obj("bindings", bindings) }
    }

    /// One of [`PRESS_KINDS`], or the layout's own word for one this list lacks.
    pub fn kind(&self) -> &str {
        PRESS_KINDS.iter().find(|k| k.eq_ignore_ascii_case(&self.kind)).copied().unwrap_or(&self.kind)
    }

    pub fn set_kind(&mut self, kind: &str) {
        self.kind = kind.to_string();
    }

    pub fn commands(&self) -> Vec<String> {
        blocks(&self.node, "bindings").flat_map(Obj::iter)
            .filter(|(k, _)| k.eq_ignore_ascii_case("binding"))
            .filter_map(|(_, v)| v.as_str().map(str::to_string))
            .collect()
    }

    pub fn set_commands(&mut self, commands: &[String]) {
        let bindings = commands.iter().fold(Obj::default(), |o, c| o.with("binding", c.clone()));
        put(&mut self.node, "bindings", Value::Obj(bindings));
    }

    pub fn text(&self, key: &str) -> Option<String> {
        Settings::of(&self.node).text(key).map(str::to_string)
    }

    pub fn number(&self, key: &str) -> Option<f32> {
        Settings::of(&self.node).number(key)
    }

    pub fn set(&mut self, key: &str, value: Option<&str>) {
        let settings = child(&mut self.node, "settings");
        match value {
            Some(value) => put(settings, key, Value::Str(value.to_string())),
            None => settings.0.retain(|(k, _)| !k.eq_ignore_ascii_case(key)),
        }
    }
}

fn input_node<'a>(group: &'a Obj, input: &str) -> Option<&'a Obj> {
    group.obj("inputs")?.obj(input)
}

/// The ways `input` of `source` (Steam's names) is bound in a set.
pub fn presses(doc: &LayoutDocument, set: usize, source: &str, input: &str) -> Vec<Press> {
    let Some(source) = Source::parse(source) else { return Vec::new() };
    // Water's own remap of a button wins over every set.
    if let Some(output) = override_of(doc, source, input) {
        return vec![Press::new(&command_text(&Command::Output(output)))];
    }
    active(doc, set, source)
        .and_then(|group| input_node(group, input))
        .and_then(|node| node.obj("activators"))
        .into_iter().flat_map(Obj::iter)
        .filter_map(|(kind, node)| Some(Press { kind: kind.to_string(), node: node.as_obj()?.clone() }))
        .collect()
}

fn controls_of(source: Source, input: &str) -> impl Iterator<Item = Control> {
    let input = input.to_ascii_lowercase();
    // A trigger's own remap is of its full pull.
    Control::ALL.iter().copied().filter(move |control| {
        let (from, name) = control.steam();
        let name = if source.trigger_side().is_some() && name == "edge" { "click" } else { name };
        !name.is_empty() && name == input && Source::parse(from) == Some(source)
    })
}

fn override_of(doc: &LayoutDocument, source: Source, input: &str) -> Option<Output> {
    let control = controls_of(source, input).next()?;
    doc.overrides().find(|(c, _)| *c == control).map(|(_, output)| output)
}

/// The mode a new group gets for a source that had none.
fn plain_mode(source: Source) -> &'static str {
    match source {
        Source::Diamond => "four_buttons",
        Source::Dpad => "dpad",
        Source::Switch => "switches",
        Source::LeftTrigger | Source::RightTrigger => "trigger",
        Source::LeftStick | Source::RightStick => "joystick_move",
        Source::LeftPad | Source::RightPad | Source::CenterPad | Source::Gyro => "buttons",
    }
}

fn source_name(source: Source) -> &'static str {
    match source {
        Source::Diamond => "button_diamond",
        Source::Dpad => "dpad",
        Source::Switch => "switch",
        Source::LeftStick => "joystick",
        Source::RightStick => "right_joystick",
        Source::LeftTrigger => "left_trigger",
        Source::RightTrigger => "right_trigger",
        Source::LeftPad => "left_trackpad",
        Source::RightPad => "right_trackpad",
        Source::CenterPad => "center_trackpad",
        Source::Gyro => "gyro",
    }
}

/// The id of the group a source runs in a set, made if there is none.
fn group_for(doc: &mut LayoutDocument, set: usize, source: Source) -> Option<String> {
    if let Some(id) = active(doc, set, source).and_then(|g| g.str("id")) {
        return Some(id.to_string());
    }
    let at = *order(doc.mappings()).get(set)?;
    let id = next_group_id(doc.mappings()).to_string();
    let m = doc.mappings_mut();
    add_group(m, Obj::default().with("id", id.clone()).with("mode", plain_mode(source)).with_obj("inputs", Obj::default()));
    let preset_node = nth_block(m, "preset", at)?;
    put(child(preset_node, "group_source_bindings"), &id, Value::Str(format!("{} active", source_name(source))));
    Some(id)
}

fn next_group_id(m: &Obj) -> u32 {
    blocks(m, "group").filter_map(|g| g.str("id")?.parse::<u32>().ok()).max().map_or(0, |n| n + 1)
}

/// Groups come before the presets that name them.
fn add_group(m: &mut Obj, group: Obj) {
    let before = m.0.iter().position(|(k, _)| k.eq_ignore_ascii_case("preset")).unwrap_or(m.0.len());
    m.0.insert(before, ("group".into(), Value::Obj(group)));
}

fn write_input(doc: &mut LayoutDocument, set: usize, source: Source, input: &str, presses: &[Press]) {
    let Some(id) = group_for(doc, set, source) else { return };
    let m = doc.mappings_mut();
    let Some(at) = blocks(m, "group").position(|g| g.str("id") == Some(id.as_str())) else { return };
    let Some(node) = nth_block(m, "group", at) else { return };
    let inputs = child(node, "inputs");
    if presses.is_empty() {
        inputs.0.retain(|(k, _)| !k.eq_ignore_ascii_case(input));
        return;
    }
    let activators = presses.iter().fold(Obj::default(), |o, press| o.with_obj(&press.kind, press.node.clone()));
    put(child(inputs, input), "activators", Value::Obj(activators));
}

/// Bind `input` of `source` in a set. No presses leaves it unbound.
pub fn set_presses(doc: &mut LayoutDocument, set: usize, source: &str, input: &str, presses: &[Press]) {
    let Some(source) = Source::parse(source) else { return };
    // A remap of Water's own would hide the change: move it into every set first.
    if let Some(output) = override_of(doc, source, input) {
        let press = Press::new(&command_text(&Command::Output(output)));
        for other in 0..sets(doc).len() {
            if other != set && active(doc, other, source).is_some() {
                write_input(doc, other, source, input, std::slice::from_ref(&press));
            }
        }
        for control in controls_of(source, input).collect::<Vec<_>>() {
            doc.clear_binding(control);
        }
    }
    write_input(doc, set, source, input, presses);
}

/// The mode any source is in, by Steam's name for the source.
pub fn source_mode(doc: &LayoutDocument, set: usize, source: &str) -> Option<String> {
    let group = active(doc, set, Source::parse(source)?)?;
    Some(group.str("mode").unwrap_or_default().to_ascii_lowercase())
}

/// A setting of the group any source runs, such as a menu's size.
pub fn source_number(doc: &LayoutDocument, set: usize, source: &str, key: &str) -> Option<f32> {
    Settings::of(active(doc, set, Source::parse(source)?)?).number(key)
}

pub fn set_source_setting(doc: &mut LayoutDocument, set: usize, source: &str, key: &str, value: &str) {
    let Some(source) = Source::parse(source) else { return };
    let Some(id) = group_for(doc, set, source) else { return };
    let m = doc.mappings_mut();
    let Some(at) = blocks(m, "group").position(|g| g.str("id") == Some(id.as_str())) else { return };
    let Some(node) = nth_block(m, "group", at) else { return };
    put(child(node, "settings"), key, Value::Str(value.to_string()));
}

// ------------------------------------------------------------------ commands

/// What one command of a press does.
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    Output(Output),
    Screenshot,
    Keyboard,
    QuitGame,
    /// Sets and layers by their place in [`sets`].
    HoldLayer(usize),
    AddLayer(usize),
    RemoveLayer(usize),
    ChangeSet(usize),
    NextSet,
    PreviousSet,
    /// Anything else, kept as it is.
    Other(String),
}

pub fn parse_command(text: &str) -> Command {
    let raw = text.split(',').next().unwrap_or_default().trim();
    let mut words = raw.split_whitespace();
    let other = || Command::Other(raw.to_string());
    if words.next().is_some_and(|verb| verb.eq_ignore_ascii_case("controller_action")) {
        let action = words.next().unwrap_or_default().to_ascii_lowercase();
        let number: usize = words.next().and_then(|n| n.parse().ok()).unwrap_or(0);
        let place = |make: fn(usize) -> Command| number.checked_sub(1).map_or_else(other, make);
        return match action.as_str() {
            "empty_binding" | "empty_sub_command" => Command::Output(Output::Unassigned),
            "screenshot" => Command::Screenshot,
            "show_keyboard" => Command::Keyboard,
            "quit_application" => Command::QuitGame,
            "change_preset" if number == CHANGE_PRESET_NEXT => Command::NextSet,
            "change_preset" if number == CHANGE_PRESET_PREVIOUS => Command::PreviousSet,
            "change_preset" => place(Command::ChangeSet),
            "add_layer" => place(Command::AddLayer),
            "hold_layer" => place(Command::HoldLayer),
            "remove_layer" => place(Command::RemoveLayer),
            _ => other(),
        };
    }
    Output::parse(text).map_or_else(other, Command::Output)
}

/// A command in Steam's own words.
pub fn command_text(command: &Command) -> String {
    let action = |name: &str| format!("controller_action {name}");
    let numbered = |name: &str, n: usize| format!("controller_action {name} {n} 0 0");
    match command {
        Command::Output(output) => output_text(output),
        Command::Screenshot => action("screenshot"),
        Command::Keyboard => action("show_keyboard"),
        Command::QuitGame => action("quit_application"),
        Command::HoldLayer(at) => numbered("hold_layer", at + 1),
        Command::AddLayer(at) => numbered("add_layer", at + 1),
        Command::RemoveLayer(at) => numbered("remove_layer", at + 1),
        Command::ChangeSet(at) => numbered("CHANGE_PRESET", at + 1),
        Command::NextSet => numbered("CHANGE_PRESET", CHANGE_PRESET_NEXT),
        Command::PreviousSet => numbered("CHANGE_PRESET", CHANGE_PRESET_PREVIOUS),
        Command::Other(raw) => raw.clone(),
    }
}

fn output_text(output: &Output) -> String {
    match output {
        Output::Unassigned => "controller_action empty_binding".into(),
        Output::Pad(control) => {
            let name = match control {
                Control::LB => "SHOULDER_LEFT",
                Control::RB => "SHOULDER_RIGHT",
                Control::LT => "TRIGGER_LEFT",
                Control::RT => "TRIGGER_RIGHT",
                Control::L3 => "JOYSTICK_LEFT",
                Control::R3 => "JOYSTICK_RIGHT",
                Control::Start => "START",
                Control::Back => "SELECT",
                Control::Up => "DPAD_UP",
                Control::Down => "DPAD_DOWN",
                Control::Left => "DPAD_LEFT",
                Control::Right => "DPAD_RIGHT",
                other => other.name(),
            };
            format!("xinput_button {name}")
        }
        Output::MouseButton(button) => {
            let name = ["LEFT", "RIGHT", "MIDDLE", "BACK", "FORWARD"].get(usize::from(*button).wrapping_sub(1));
            name.map_or_else(|| output.encode(), |name| format!("mouse_button {name}"))
        }
        Output::Wheel(notches) => format!("mouse_wheel SCROLL_{}", if *notches > 0 { "UP" } else { "DOWN" }),
        _ => output.encode(),
    }
}

/// The name the player gave a command: what an on-screen menu calls it.
pub fn command_name(command: &str) -> &str {
    command.split(',').nth(1).unwrap_or_default().trim()
}

/// The command under another name. Commas and quotes can't be stored in one.
pub fn named_command(command: &str, name: &str) -> String {
    let mut parts = command.splitn(3, ',');
    let words = parts.next().unwrap_or_default();
    let icon = parts.nth(1).unwrap_or_default();
    let name: String = name.chars().filter(|c| !c.is_control() && !matches!(c, ',' | '"')).take(64).collect();
    format!("{words}, {name},{icon}")
}

// ------------------------------------------------------------------ sets and layers

fn names(m: &Obj, at: usize) -> String {
    blocks(m, "preset").nth(at).and_then(|p| p.str("name")).unwrap_or_default().to_string()
}

/// Add an action set that starts as a copy of `from`, or an empty layer of it.
/// Returns its place in [`sets`].
pub fn add_set(doc: &mut LayoutDocument, title: &str, layer: bool, from: usize) -> usize {
    let m = doc.mappings();
    let count = blocks(m, "preset").count();
    let Some(&source_at) = order(m).get(from) else { return from };
    let id = blocks(m, "preset").filter_map(|p| p.str("id")?.parse::<u32>().ok()).max().map_or(0, |n| n + 1);
    let used = |name: &str| blocks(m, "preset").any(|p| p.str("name").is_some_and(|n| n.eq_ignore_ascii_case(name)));
    let name = (1..).map(|n| format!("Water_{n}")).find(|name| !used(name)).expect("a free name");

    let mut entries = Obj::default();
    let mut copies = Vec::new();
    if !layer {
        let mut next = next_group_id(m);
        let preset_node = blocks(m, "preset").nth(source_at).expect("listed");
        for (group_id, state) in preset_node.obj("group_source_bindings").into_iter().flat_map(Obj::iter) {
            let (Some(group), Some(state)) = (group_by_id(m, group_id), state.as_str()) else { continue };
            let mut copy = group.clone();
            put(&mut copy, "id", Value::Str(next.to_string()));
            entries = entries.with(&next.to_string(), state);
            copies.push(copy);
            next += 1;
        }
    }
    let parent = names(m, source_at);

    let m = doc.mappings_mut();
    for copy in copies {
        add_group(m, copy);
    }
    let node = Obj::default().with("id", id.to_string()).with("name", name.clone()).with_obj("group_source_bindings", entries);
    m.0.push(("preset".into(), Value::Obj(node)));
    let mut info = Obj::default().with("title", title).with("legacy_set", "1");
    if layer {
        info = info.with("set_layer", "1").with("parent_set_name", parent);
    }
    put(child(m, if layer { "action_layers" } else { "actions" }), &name, Value::Obj(info));
    count
}

pub fn rename_set(doc: &mut LayoutDocument, set: usize, title: &str) {
    let m = doc.mappings();
    let Some(&at) = order(m).get(set) else { return };
    let name = names(m, at);
    let layer = m.obj("action_layers").is_some_and(|l| l.get(&name).is_some());
    let m = doc.mappings_mut();
    let list = child(m, if layer { "action_layers" } else { "actions" });
    put(child(list, &name), "title", Value::Str(title.to_string()));
}

/// Take a set or layer out, along with the commands that led to it. The last
/// action set stays.
pub fn remove_set(doc: &mut LayoutDocument, set: usize) {
    let all = sets(doc);
    let Some(gone) = all.get(set) else { return };
    if !gone.layer && all.iter().filter(|s| !s.layer).count() < 2 {
        return;
    }
    let m = doc.mappings();
    let order = order(m);
    let name = names(m, order[set]);
    // Ids follow the order, so the numbers in commands stay the places.
    let ids: Vec<usize> = (0..order.len()).map(|at| {
        let place = order.iter().position(|&o| o == at).expect("every preset is listed");
        place - usize::from(place > set)
    }).collect();

    let m = doc.mappings_mut();
    let mut at = 0;
    m.0.retain_mut(|(key, value)| {
        let Value::Obj(node) = value else { return true };
        if !key.eq_ignore_ascii_case("preset") {
            return true;
        }
        let here = at;
        at += 1;
        if here == order[set] {
            return false;
        }
        put(node, "id", Value::Str(ids[here].to_string()));
        true
    });
    for list in ["actions", "action_layers"] {
        if m.obj(list).is_some() {
            child(m, list).0.retain(|(k, _)| !k.eq_ignore_ascii_case(&name));
        }
    }
    for (key, value) in &mut m.0 {
        if key.eq_ignore_ascii_case("group")
            && let Value::Obj(group) = value
        {
            renumber(group, set);
        }
    }
}

/// Fix the commands under `node` after the set at `gone` was removed.
fn renumber(node: &mut Obj, gone: usize) {
    node.0.retain_mut(|(key, value)| match value {
        Value::Obj(inner) => {
            renumber(inner, gone);
            true
        }
        Value::Str(text) if key.eq_ignore_ascii_case("binding") => {
            let command = parse_command(text);
            let moved = |at: usize, make: fn(usize) -> Command| (at != gone).then(|| make(at - usize::from(at > gone)));
            let new = match command {
                Command::HoldLayer(at) => moved(at, Command::HoldLayer),
                Command::AddLayer(at) => moved(at, Command::AddLayer),
                Command::RemoveLayer(at) => moved(at, Command::RemoveLayer),
                Command::ChangeSet(at) => moved(at, Command::ChangeSet),
                _ => return true,
            };
            let Some(new) = new else { return false };
            let label = text.split_once(',').map_or(String::new(), |(_, rest)| format!(",{rest}"));
            *text = command_text(&new) + &label;
            true
        }
        Value::Str(_) => true,
    });
}
