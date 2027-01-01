//! What a controller layout has on screen over the game: its radial, touch and
//! hotbar menus, and the keyboard. Drawn only; the controller is read and the
//! choice made by the layout itself (see `vdf::steam_input`).

use egui::text::LayoutJob;
use egui::{Align, Color32, Pos2, Rect, Stroke, StrokeKind, Vec2, pos2, vec2};
use i18n::t;
use ui::{Theme, widgets as w};
use vdf::steam_input::{Menu, MenuKind, columns};

const GAP: f32 = 6.0;

/// Where each place of the menu goes, around the origin.
fn places(menu: &Menu, scale: f32, room: f32) -> Vec<Rect> {
    let n = menu.items.len();
    let at = |x: f32, y: f32, size: Vec2| Rect::from_center_size(pos2(x, y), size);
    match menu.kind {
        MenuKind::Radial => {
            let size = vec2(112.0, 52.0) * scale;
            // The first entry is in the middle, the rest round it. Wide enough
            // that neighbours don't touch.
            let outer = n.saturating_sub(1);
            let radius = (outer as f32 * (size.x + GAP) / std::f32::consts::TAU).max(170.0 * scale);
            (0..n).map(|i| {
                if i == 0 {
                    return at(0.0, 0.0, size);
                }
                let angle = (i - 1) as f32 / outer as f32 * std::f32::consts::TAU;
                at(radius * angle.sin(), -radius * angle.cos(), size)
            }).collect()
        }
        MenuKind::Grid => {
            let size = vec2(128.0, 68.0) * scale;
            let per_row = columns(n);
            let rows = n.div_ceil(per_row);
            (0..n).map(|i| {
                let x = (i % per_row) as f32 - (per_row - 1) as f32 / 2.0;
                let y = (i / per_row) as f32 - (rows - 1) as f32 / 2.0;
                at(x * (size.x + GAP), y * (size.y + GAP), size)
            }).collect()
        }
        MenuKind::Hotbar => {
            let width = (112.0 * scale).min(room / n.max(1) as f32 - GAP);
            (0..n).map(|i| {
                let x = i as f32 - (n - 1) as f32 / 2.0;
                at(x * (width + GAP), 0.0, vec2(width, 60.0 * scale))
            }).collect()
        }
        MenuKind::Keyboard => {
            let key = vec2(62.0, 52.0) * scale;
            (0..n).map(|i| {
                // Ten to a row, and then five twice as wide.
                let (column, row, span) = if i < 40 { (i % 10, i / 10, 1) } else { ((i - 40) * 2, 4, 2) };
                let x = column as f32 + span as f32 / 2.0 - 5.0;
                at(x * (key.x + GAP), (row as f32 - 2.0) * (key.y + GAP), vec2(key.x * span as f32 + GAP * (span - 1) as f32, key.y))
            }).collect()
        }
    }
}

fn label(menu: &Menu, place: usize) -> String {
    let text = &menu.items[place];
    if menu.kind != MenuKind::Keyboard || place < 40 {
        return text.clone();
    }
    match text.as_str() {
        "Shift" => t!("Shift").to_string(),
        "Space" => t!("Space").to_string(),
        "Backspace" => t!("Backspace").to_string(),
        "Enter" => t!("Enter").to_string(),
        _ => t!("Close").to_string(),
    }
}

pub(super) fn show(ctx: &egui::Context, t: &Theme, menu: &Menu) {
    if menu.items.is_empty() {
        return;
    }
    let screen = ctx.content_rect();
    let places = places(menu, menu.scale, screen.width() - 32.0);
    let bounds = places.iter().fold(Rect::NOTHING, |all, place| all.union(*place)).expand(GAP * 2.0);
    // Where the layout put it, but all of it on the screen.
    let wanted = screen.min.to_vec2() + vec2(menu.position[0] * screen.width(), menu.position[1] * screen.height());
    let keep = |wanted: f32, low: f32, high: f32| wanted.max(low).min(high.max(low));
    let middle = Pos2::new(
        keep(wanted.x, screen.min.x - bounds.min.x, screen.max.x - bounds.max.x),
        keep(wanted.y, screen.min.y - bounds.min.y, screen.max.y - bounds.max.y),
    );
    let fade = |color: Color32| color.gamma_multiply(menu.opacity);
    egui::Area::new(egui::Id::unique("ov-controller-menu"))
        .fixed_pos(screen.min)
        .interactable(false)
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            let painter = ui.painter();
            if matches!(menu.kind, MenuKind::Keyboard | MenuKind::Grid) {
                painter.rect(bounds.translate(middle.to_vec2()), t.corner_small(), fade(t.chrome), Stroke::new(1.0, fade(t.border)), StrokeKind::Inside);
            }
            for (i, place) in places.iter().enumerate() {
                let place = place.translate(middle.to_vec2());
                let chosen = menu.selected == Some(i);
                let (fill, text) = if chosen { (t.accent, t.on_accent) } else { (t.raised, t.text) };
                painter.rect(place, t.corner_small(), fade(fill), Stroke::new(1.0, fade(t.border)), StrokeKind::Inside);
                let size = if menu.kind == MenuKind::Keyboard { 18.0 } else { 14.0 } * menu.scale;
                // Two lines at most, so a long name stays inside its place.
                let mut job = LayoutJob::simple(label(menu, i), w::font(size), text, place.width() - 8.0);
                job.wrap.max_rows = 2;
                job.halign = Align::Center;
                let words = painter.layout_job(job);
                let at = pos2(place.center().x, place.center().y - words.size().y / 2.0);
                painter.with_clip_rect(place).galley(at, words, text);
            }
        });
}
