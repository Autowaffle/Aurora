//! A controller in the in-game overlay. The D-pad moves a highlight between
//! items, the left stick moves a pointer, and the one used last is the one
//! shown. A presses it, the right stick scrolls and B backs out.

use crate::bigpicture::{Dir, OverlayPad, dpad_repeat};
use egui::{Event, Id, Key, Modifiers, PointerButton, Pos2, Rect, Vec2};
use std::time::Instant;

/// Points a second at full tilt. The overlay is laid out as a 1080p screen.
const POINTER_SPEED: f32 = 1400.0;
/// Points scrolled a second at full tilt.
const SCROLL_SPEED: f32 = 900.0;
/// Stick travel ignored around the middle, so a worn stick doesn't drift.
const DEADZONE: f32 = 0.2;

#[derive(Clone, Copy)]
enum Tap {
    Move(Dir),
    Confirm(bool),
}

/// Tells the pointer's drawing that the highlight is in use instead.
pub fn highlight_flag() -> Id {
    Id::new("overlay-highlighting")
}

#[derive(Default)]
pub struct Controller {
    pad: OverlayPad,
    /// Presses since the last frame, so quick taps aren't lost.
    taps: Vec<Tap>,
    back: bool,
    repeat: Option<Instant>,
    /// The highlight is in use, not the pointer.
    pub highlighting: bool,
    pointer: Option<Pos2>,
    moving: bool,
    /// The button is being held down through the pointer.
    holding: bool,
    /// The last place the highlight was fully in view.
    in_view: Option<Pos2>,
    /// A dropdown is open: the D-pad steps through it and nothing else.
    pub in_popup: bool,
}

/// Keep focus inside an open dropdown or menu; true while one is. Call during
/// a frame, then move with Tab and Shift+Tab: egui's arrow keys also reach
/// what's underneath.
pub fn hold_focus_in_popup(ctx: &egui::Context) -> bool {
    if !egui::Popup::is_any_open(ctx) {
        return false;
    }
    let popup = ctx.memory(|m| m.layer_ids().find(|l| l.order == egui::Order::Foreground && m.areas().visible_last_frame(l)));
    let Some(popup) = popup else { return false };
    ctx.memory_mut(|m| m.set_modal_layer(popup));
    // The button that opened it lets go, so Tab starts inside.
    let below = ctx.memory(|m| m.focused()).filter(|id| ctx.read_response(*id).is_some_and(|r| r.layer_id.order < popup.order));
    if let Some(id) = below
        && !ctx.text_edit_focused()
    {
        ctx.memory_mut(|m| m.surrender_focus(id));
    }
    true
}

impl Controller {
    pub fn set(&mut self, pad: OverlayPad, now: Instant) {
        if pad.dpad != self.pad.dpad {
            if let Some(dir) = pad.dpad {
                self.taps.push(Tap::Move(dir));
                self.repeat = Some(now + dpad_repeat().0);
            }
        }
        if pad.confirm != self.pad.confirm {
            self.taps.push(Tap::Confirm(pad.confirm));
        }
        self.back |= pad.back && !self.pad.back;
        self.pad = pad;
    }

    pub fn take_back(&mut self) -> bool {
        std::mem::take(&mut self.back)
    }

    /// The mouse was moved by hand: the pointer goes there.
    pub fn mouse_moved(&mut self, at: Pos2) {
        self.pointer = Some(at);
        self.highlighting = false;
    }

    /// Where the pointer is, when it's the one in use.
    pub fn pointer(&self) -> Option<Pos2> {
        self.pointer.filter(|_| !self.highlighting)
    }

    /// Turn what's held into input. `highlighted` is the highlighted item, if
    /// there is one. True while there's more to come.
    pub fn step(&mut self, now: Instant, seconds: f32, screen: Vec2, highlighted: Option<Rect>, events: &mut Vec<Event>) -> bool {
        if let (Some(dir), Some(at)) = (self.pad.dpad, self.repeat)
            && now >= at
        {
            self.taps.push(Tap::Move(dir));
            self.repeat = Some(now + dpad_repeat().1);
        }
        let past = |v: f32| v.signum() * ((v.abs() - DEADZONE) / (1.0 - DEADZONE)).clamp(0.0, 1.0);
        let stick = Vec2::new(past(self.pad.pointer[0]), past(self.pad.pointer[1]));
        let scroll = past(self.pad.scroll);
        let active = stick != Vec2::ZERO || scroll != 0.0;
        // Nothing moved in the time before the stick did.
        let seconds = if self.moving { seconds.min(0.05) } else { 1.0 / 60.0 };
        self.moving = active;
        let key = |key, modifiers, events: &mut Vec<Event>| {
            for pressed in [true, false] {
                events.push(Event::Key { key, physical_key: None, pressed, repeat: false, modifiers });
            }
        };
        let click = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::default() };

        if stick != Vec2::ZERO {
            self.highlighting = false;
            let mut at = self.pointer.unwrap_or_else(|| (screen / 2.0).to_pos2());
            // Squared, for fine control near the middle.
            at += stick * stick.length() * POINTER_SPEED * seconds;
            let at = at.clamp(Pos2::ZERO, screen.to_pos2());
            self.pointer = Some(at);
            events.push(Event::PointerMoved(at));
        }
        for tap in std::mem::take(&mut self.taps) {
            match tap {
                Tap::Move(dir) => {
                    if !self.highlighting {
                        self.highlighting = true;
                        events.push(Event::PointerGone);
                    }
                    let arrow = match dir {
                        Dir::Up => Key::ArrowUp,
                        Dir::Down => Key::ArrowDown,
                        Dir::Left => Key::ArrowLeft,
                        Dir::Right => Key::ArrowRight,
                    };
                    let back = matches!(dir, Dir::Up | Dir::Left);
                    // With nothing highlighted yet, Tab picks the first item.
                    match (self.in_popup, highlighted) {
                        (true, _) => key(Key::Tab, if back { Modifiers::SHIFT } else { Modifiers::NONE }, events),
                        (false, Some(_)) => key(arrow, Modifiers::NONE, events),
                        (false, None) => key(Key::Tab, Modifiers::NONE, events),
                    }
                }
                Tap::Confirm(down) => {
                    if self.highlighting {
                        match highlighted.filter(|_| self.in_popup) {
                            // A real click: a dropdown closes on one, not on Enter.
                            Some(item) if down => {
                                let at = item.center();
                                events.extend([Event::PointerMoved(at), click(at, true), click(at, false)]);
                            }
                            None if down => key(Key::Enter, Modifiers::NONE, events),
                            _ => {}
                        }
                    } else if down || self.holding {
                        let at = *self.pointer.get_or_insert_with(|| (screen / 2.0).to_pos2());
                        self.holding = down;
                        events.push(Event::PointerMoved(at));
                        events.push(click(at, down));
                    }
                }
            }
        }
        if scroll != 0.0 {
            // The wheel works on what's under the pointer.
            let over = if self.highlighting { highlighted.map(|r| r.center()) } else { Some(*self.pointer.get_or_insert_with(|| (screen / 2.0).to_pos2())) };
            if let Some(over) = over {
                events.push(Event::PointerMoved(over));
                events.push(wheel(scroll * SCROLL_SPEED * seconds));
            }
        }
        active || self.pad.dpad.is_some()
    }

    /// Draw the highlight, and bring it into view when it has moved out of its
    /// list. Events returned here go into the next frame.
    pub fn show_highlight(&mut self, ctx: &egui::Context, color: egui::Color32) -> Vec<Event> {
        ctx.data_mut(|d| d.insert_temp(highlight_flag(), self.highlighting));
        if !self.highlighting {
            return Vec::new();
        }
        let Some(item) = ctx.memory(|m| m.focused()).and_then(|id| ctx.read_response(id)) else { return Vec::new() };
        let layer = egui::LayerId::new(egui::Order::Tooltip, Id::new("overlay-highlight"));
        ctx.layer_painter(layer).rect_stroke(item.rect.expand(3.0), 6.0, egui::Stroke::new(2.0, color), egui::StrokeKind::Outside);
        if item.interact_rect.height() >= item.rect.height() - 0.5 {
            self.in_view = Some(item.rect.center());
            return Vec::new();
        }
        let Some(anchor) = self.in_view else { return Vec::new() };
        let by = anchor.y - item.rect.center().y;
        vec![Event::PointerMoved(anchor), wheel(by), Event::PointerGone]
    }
}

fn wheel(points: f32) -> Event {
    Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: Vec2::new(0.0, points),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers: Modifiers::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Vec2 = Vec2::new(1920.0, 1080.0);

    fn pad(dpad: Option<Dir>, stick: f32, confirm: bool) -> OverlayPad {
        OverlayPad { dpad, pointer: [stick, 0.0], confirm, ..Default::default() }
    }

    /// One frame of three buttons side by side; returns which were clicked.
    fn frame(ctx: &egui::Context, controller: &mut Controller) -> Vec<usize> {
        let now = Instant::now();
        let highlighted = ctx.memory(|m| m.focused()).and_then(|id| ctx.read_response(id)).map(|r| r.rect);
        let mut events = Vec::new();
        controller.step(now, 0.016, SCREEN, highlighted, &mut events);
        let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, SCREEN)), events, ..Default::default() };
        let mut clicked = Vec::new();
        let mut output = ctx.run_ui(raw, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                ui.horizontal(|ui| {
                    for i in 0..3 {
                        if ui.button(format!("Button {i}")).clicked() {
                            clicked.push(i);
                        }
                    }
                });
            });
        });
        output.textures_delta.clear();
        clicked
    }

    #[test]
    fn the_dpad_highlights_and_a_presses() {
        let (ctx, mut controller) = (egui::Context::default(), Controller::default());
        frame(&ctx, &mut controller);
        let tap = |controller: &mut Controller, p| {
            controller.set(p, Instant::now());
            let mut clicked = frame(&ctx, controller);
            controller.set(pad(None, 0.0, false), Instant::now());
            clicked.extend(frame(&ctx, controller));
            clicked
        };
        tap(&mut controller, pad(Some(Dir::Right), 0.0, false));
        assert!(controller.highlighting);
        tap(&mut controller, pad(Some(Dir::Right), 0.0, false));
        assert_eq!(tap(&mut controller, pad(None, 0.0, true)), [1]);
    }

    #[test]
    fn the_dpad_stays_inside_an_open_dropdown() {
        let (ctx, mut controller) = (egui::Context::default(), Controller::default());
        let mut picked = 0;
        let mut run = |controller: &mut Controller, dpad, confirm| {
            for p in [pad(dpad, 0.0, confirm), pad(None, 0.0, false), pad(None, 0.0, false)] {
                controller.set(p, Instant::now());
                let highlighted = ctx.memory(|m| m.focused()).and_then(|id| ctx.read_response(id)).map(|r| r.rect);
                let mut events = Vec::new();
                controller.step(Instant::now(), 0.016, SCREEN, highlighted, &mut events);
                let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, SCREEN)), events, ..Default::default() };
                let mut output = ctx.run_ui(raw, |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        egui::ComboBox::from_id_salt("box").show_ui(ui, |ui| {
                            for i in 0..3 {
                                ui.selectable_value(&mut picked, i, format!("Option {i}"));
                            }
                        });
                        for i in 0..6 {
                            let _ = ui.button(format!("A button underneath, number {i}"));
                        }
                    });
                    controller.in_popup = controller.highlighting && hold_focus_in_popup(ui.ctx());
                });
                output.textures_delta.clear();
            }
            (picked, egui::Popup::is_any_open(&ctx))
        };
        run(&mut controller, None, false);
        run(&mut controller, Some(Dir::Down), false); // Highlights the box.
        assert!(run(&mut controller, None, true).1, "A opens it");
        for _ in 0..3 {
            run(&mut controller, Some(Dir::Down), false);
        }
        assert_eq!(run(&mut controller, None, true), (2, false));
    }

    #[test]
    fn the_stick_takes_over_from_the_highlight() {
        let (mut controller, mut events) = (Controller::default(), Vec::new());
        let now = Instant::now();
        controller.set(pad(None, 0.1, false), now);
        assert!(!controller.step(now, 1.0, SCREEN, None, &mut events), "inside the deadzone");
        assert!(events.is_empty());
        controller.set(pad(Some(Dir::Down), 0.0, false), now);
        controller.step(now, 0.016, SCREEN, None, &mut events);
        assert!(controller.highlighting && controller.pointer().is_none());
        controller.set(pad(None, 1.0, false), now);
        assert!(controller.step(now, 1.0, SCREEN, None, &mut events));
        let at = controller.pointer().unwrap();
        assert!(at.x > 960.0 && at.x < 1000.0 && at.y == 540.0, "one frame, not the idle second: {at:?}");
        controller.set(OverlayPad { back: true, ..Default::default() }, now);
        assert!(controller.take_back() && !controller.take_back());
    }

    #[test]
    fn the_highlight_stays_in_view_down_a_long_list() {
        let (ctx, mut controller) = (egui::Context::default(), Controller::default());
        let screen = Vec2::new(400.0, 300.0);
        let mut next = Vec::new();
        let mut run = |controller: &mut Controller, dpad| {
            controller.set(pad(dpad, 0.0, false), Instant::now());
            let highlighted = ctx.memory(|m| m.focused()).and_then(|id| ctx.read_response(id)).map(|r| r.rect);
            let mut events = std::mem::take(&mut next);
            controller.step(Instant::now(), 0.016, screen, highlighted, &mut events);
            let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, screen)), events, ..Default::default() };
            let mut output = ctx.run_ui(raw, |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        for i in 0..40 {
                            let _ = ui.button(format!("Item {i}"));
                        }
                    });
                });
                next = controller.show_highlight(ui.ctx(), egui::Color32::WHITE);
            });
            output.textures_delta.clear();
        };
        run(&mut controller, None);
        for _ in 0..30 {
            run(&mut controller, Some(Dir::Down));
            for _ in 0..30 {
                run(&mut controller, None);
            }
        }
        let item = ctx.memory(|m| m.focused()).and_then(|id| ctx.read_response(id)).expect("still highlighted");
        assert!(item.rect.center().y > 0.0 && item.rect.center().y < 300.0, "{:?}", item.rect);
    }
}
