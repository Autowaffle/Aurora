//! Choosing, adding, naming and removing action sets and layers.

use super::editor_action_button;
use client::LayoutDocument;
use egui::{Ui, vec2};
use i18n::t;
use ui::{Theme, icons, widgets as w};
use vdf::steam_input::editor;

/// The row above the editor's tabs. `set` is the one being edited.
pub fn show(ui: &mut Ui, t: &Theme, doc: &mut LayoutDocument, set: &mut usize) {
    let sets = editor::sets(doc);
    *set = (*set).min(sets.len().saturating_sub(1));
    let Some(current) = sets.get(*set) else { return };
    let layers = sets.iter().filter(|s| s.layer).count();
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        ui.label(w::text_semibold(t!("Action set:"), 12.5, t.text_dim));
        for (i, s) in sets.iter().enumerate() {
            let title = if s.layer { t!("{name} (layer)", name = &s.title) } else { s.title.clone() };
            if editor_action_button(ui, t, None, &title, *set == i).clicked() {
                *set = i;
            }
        }
        if editor_action_button(ui, t, Some(icons::PLUS), t!("Action set"), false).clicked() {
            let title = t!("Set {n}", n = sets.len() - layers + 1);
            *set = editor::add_set(doc, &title, false, *set);
        }
        if editor_action_button(ui, t, Some(icons::PLUS), t!("Layer"), false).clicked() {
            let title = t!("Layer {n}", n = layers + 1);
            *set = editor::add_set(doc, &title, true, *set);
        }
    });
    if sets.len() > 1 {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(w::text_medium(t!("Name:"), 13.0, t.text));
            let mut title = current.title.clone();
            if ui.add(egui::TextEdit::singleline(&mut title).id_salt(("set-name", *set)).desired_width(200.0)).changed() {
                let clean: String = title.chars().filter(|c| !c.is_control() && *c != '"').take(64).collect();
                editor::rename_set(doc, *set, &clean);
            }
            let removable = current.layer || sets.len() - layers > 1;
            if removable && w::button(ui, t, Some(icons::TRASH), t!("Remove"), w::Kind::Ghost, w::Size::Sm).clicked() {
                editor::remove_set(doc, *set);
                *set = 0;
            }
        });
    }
}
