//! Right panel: 3D view of the selected model (or a large preview) and its facts.

use std::path::PathBuf;
use std::sync::Arc;

use egui::{Grid, Key, RichText, Ui};
use meshgrove_core::Kind;
use meshgrove_core::checks::{self, MeshChecks, Problem};
use meshgrove_core::config;
use meshgrove_core::listing::Entry;
use meshgrove_core::lists::{ListInfo, ListKind, PrintResult, PrintStatus};
use meshgrove_core::loaders::gcode::GcodeFacts;
use meshgrove_core::printer::{self, Fit, Printer};
use meshgrove_render::Renderer;

use super::gallery::Thumb;
use super::suggest::{self, Candidate};
use super::tags::{self, Group, TagStyle};
use super::viewer::ModelViewer;
use crate::i18n;
use crate::meshes::{self, ModelInfo};
use crate::text_preview::{TextPreview, TextState};

pub enum ModelStatus {
    Idle,
    Loading,
    Ready(Arc<ModelInfo>),
    Failed(String),
}

/// Tags of the selection and the library, for the tag editor.
pub struct TagEditor<'a> {
    /// Outside the library: the folder shown could become part of it, right from here.
    pub can_add_folder: bool,
    /// The selection lies in the library (tags live in its index).
    pub enabled: bool,
    pub on_selection: &'a [(String, usize)],
    pub all: &'a [(String, usize)],
    pub input: &'a mut String,
    pub focus: bool,
    /// Existing tags stay listed below the field while nothing is typed.
    pub idle_chips: bool,
    /// Tags the user's AI suggested for the selection (✨ asks for them), and whether it is being
    /// asked; `None` without an AI endpoint for the selection.
    pub ai: Option<(&'a [String], bool)>,
}

/// The selection's note (shared by all selected files, or `mixed`).
pub struct NoteEditor<'a> {
    pub enabled: bool,
    pub text: &'a mut String,
    pub mixed: bool,
}

#[derive(Default)]
pub struct DetailsOutput {
    pub clicked_plate: Option<usize>,
    pub add_tag: Option<String>,
    pub remove_tag: Option<String>,
    /// The note text was edited this frame.
    pub note_changed: bool,
    /// "Add this folder to the library" was clicked.
    pub add_folder: bool,
    /// Result of a viewer tool (picture saved, …) for the status bar.
    pub message: Option<String>,
    /// "Open in slicer" was clicked.
    pub open_in_slicer: Option<usize>,
    /// "Open in" the mesh editor was clicked.
    pub open_in_editor: Option<usize>,
    /// A plugin's entry for the selection was clicked: the plugin's id.
    pub open_with_plugin: Option<String>,
    /// The star was clicked.
    pub toggle_favorite: bool,
    /// A list chip was clicked.
    pub open_list: Option<i64>,
    /// "Printed" or "failed" was clicked.
    pub print: Option<PrintResult>,
    pub undo_print: bool,
    /// New number of copies on the shown print list.
    pub quantity: Option<u32>,
    /// A file to open in its default app (a folder's readme).
    pub open_file: Option<PathBuf>,
    /// ✨ in the tag editor: ask the AI for tags.
    pub ai_tags: bool,
}

/// The selection's print log and, on a shown print list, its copies.
pub struct PrintInfo<'a> {
    /// The selection is in the library.
    pub enabled: bool,
    pub status: &'a PrintStatus,
    /// On a shown print list: its name and the copies wanted and done.
    pub on_list: Option<(&'a str, u32, u32)>,
}

/// The lists holding the selection, for the info pane.
pub struct ListsOfSelection<'a> {
    /// Lists with how many of the selected files each holds.
    pub lists: &'a [(ListInfo, usize)],
    /// Every selected file is a favourite.
    pub favorite: bool,
}

pub struct DetailsContext<'a> {
    pub entry: Option<&'a Entry>,
    /// Number and total size of the selected files (the multi-selection, or just `entry`).
    pub selection: (usize, u64),
    pub tags: TagEditor<'a>,
    pub note: NoteEditor<'a>,
    /// The printers models are checked against, the main one first.
    pub printers: &'a [Printer],
    /// The slicers models can be handed to.
    pub slicers: super::SlicerList<'a>,
    pub editors: super::EditorList<'a>,
    /// The plugins that open the selection: (id, what their button says).
    pub plugin_openers: &'a [(String, String)],
    pub lists: ListsOfSelection<'a>,
    pub print: PrintInfo<'a>,
    pub tag_style: &'a TagStyle,
    pub thumb: Option<&'a Thumb>,
    pub model: &'a ModelStatus,
    /// The stored printability check of the selected file's content, and whether one is
    /// coming (the file is in the library, so the background check gets to it).
    pub checks: (Option<&'a MeshChecks>, bool),
    /// Plate previews of a 3MF project (plate number, texture).
    pub plates: &'a [(usize, egui::TextureHandle)],
    pub viewer: &'a mut ModelViewer,
    pub text: &'a mut TextPreview,
    pub render_state: &'a egui_wgpu::RenderState,
    pub renderer: &'a Renderer,
}

/// The "Preview" pane: file name and the 3D view (or a large picture: photos, G-code previews),
/// filling the pane.
pub fn preview(ui: &mut Ui, cx: DetailsContext<'_>) -> DetailsOutput {
    let mut out = DetailsOutput::default();
    let Some(entry) = cx.entry else {
        ui.centered_and_justified(|ui| ui.weak(t!("details.none_selected")));
        return out;
    };
    let (count, total_size) = cx.selection;
    ui.add_space(4.0);
    if count > 1 {
        let text = t!("details.multi", count = i18n::count(count), size = i18n::file_size(total_size));
        ui.label(RichText::new(text).strong().color(ui.visuals().selection.stroke.color));
    }
    ui.add(
        egui::Label::new(RichText::new(meshgrove_core::listing::file_name(&entry.path)).heading().strong()).truncate(),
    );
    ui.add_space(4.0);

    if meshes::viewable(entry.kind) {
        let hint = ui.text_style_height(&egui::TextStyle::Small) + 6.0;
        let mut size = ui.available_size();
        size.y = (size.y - hint).max(80.0);
        let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
        match cx.model {
            ModelStatus::Loading if !cx.viewer.has_mesh() => {
                child.centered_and_justified(|ui| crate::ui::loading::mark_sized(ui, 44.0));
            }
            // G-code that draws no toolpaths still has the slicer's picture.
            ModelStatus::Failed(_) if entry.kind == Kind::Gcode && matches!(cx.thumb, Some(Thumb::Ready(..))) => {
                if let Some(Thumb::Ready(texture, _)) = cx.thumb {
                    child.add(egui::Image::new(texture).fit_to_exact_size(rect.size()).corner_radius(4.0));
                }
            }
            ModelStatus::Failed(e) => {
                child.centered_and_justified(|ui| ui.colored_label(ui.visuals().error_fg_color, e));
            }
            _ => out.message = cx.viewer.ui(&mut child, cx.render_state, cx.renderer),
        }
        ui.add(egui::Label::new(RichText::new(t!("viewer.hint")).weak()).truncate());
    } else if entry.kind == Kind::Image
        && let Some(Thumb::Ready(texture, _)) = cx.thumb
    {
        ui.add(egui::Image::new(texture).fit_to_exact_size(ui.available_size()).corner_radius(4.0));
    } else if entry.kind == Kind::Text {
        text_view(ui, cx.text, None);
    } else if entry.kind == Kind::Folder {
        text_view(ui, cx.text, Some(&mut out));
    }
    out
}

/// A readme or note: Markdown formatted (links open in the browser), other text as it is.
/// For a folder's readme (`folder` gets the click) its name and an "Open" button come first.
fn text_view(ui: &mut Ui, preview: &mut TextPreview, folder: Option<&mut DetailsOutput>) {
    let text = match &preview.state {
        TextState::Ready(text) => text,
        TextState::Loading => {
            ui.centered_and_justified(|ui| crate::ui::loading::mark_sized(ui, 44.0));
            return;
        }
        TextState::Failed(e) => {
            ui.colored_label(ui.visuals().error_fg_color, e);
            return;
        }
        TextState::Idle => return,
    };
    if let Some(out) = folder {
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("📄 {}", meshgrove_core::listing::file_name(&text.path))).weak());
            if super::settings_kit::bar_button(ui, &t!("text.open")).clicked() {
                out.open_file = Some(text.path.clone());
            }
        });
        ui.add_space(2.0);
    }
    egui::Frame::new().fill(ui.visuals().extreme_bg_color).corner_radius(4.0).inner_margin(10.0).show(ui, |ui| {
        egui::ScrollArea::both().id_salt("text_preview").auto_shrink(false).show(ui, |ui| {
            let nfo = text.path.extension().is_some_and(|e| e.eq_ignore_ascii_case("nfo"));
            if text.markdown {
                egui_commonmark::CommonMarkViewer::new().show(ui, &mut preview.cache, &text.body);
            } else if nfo {
                // Scene .nfo files are ASCII art: monospaced and never wrapped.
                ui.add(egui::Label::new(RichText::new(&text.body).monospace()).extend());
            } else {
                ui.add(egui::Label::new(&text.body).wrap());
            }
            if text.truncated {
                ui.add_space(8.0);
                ui.weak(t!("text.truncated"));
            }
        });
    });
}

/// The "Info" pane: facts, plates, tags, note and path of the selection.
pub fn info(ui: &mut Ui, cx: DetailsContext<'_>) -> DetailsOutput {
    let mut out = DetailsOutput::default();
    // Without a selection the preview pane says what to do; once is enough.
    let Some(entry) = cx.entry else { return out };
    let (count, _) = cx.selection;
    // The bar shows without the pointer on it: tags and the note lie below the facts, out of
    // sight in a small pane, and nothing else says so.
    ui.spacing_mut().scroll.dormant_handle_opacity = 0.6;
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        ui.add_space(4.0);
        facts(ui, entry, cx.thumb, cx.model, cx.printers, cx.checks);
        (out.open_in_slicer, out.open_in_editor, out.open_with_plugin) =
            open_buttons(ui, entry, cx.slicers, cx.editors, cx.plugin_openers);
        if !cx.plates.is_empty() {
            let active = match cx.model {
                ModelStatus::Ready(info) => info.plate,
                _ => None,
            };
            out.clicked_plate = plates(ui, cx.plates, active);
        }
        // What can be changed is one of the kit's forms (its fields and their frames); the
        // facts above keep their tight rows.
        super::settings_kit::pane(ui, |ui| {
            lists_row(ui, &cx.lists, cx.tags.enabled, count, &mut out);
            if entry.kind.is_printable() {
                print_row(ui, &cx.print, &mut out);
            }
            tag_editor(ui, cx.tags, cx.tag_style, count, &mut out);
            note_editor(ui, cx.note, &mut out);
        });
        ui.add_space(6.0);
        ui.add(egui::Label::new(RichText::new(entry.path.display().to_string()).small().weak()).wrap());
    });
    out
}

/// "Open in Anycubic Slicer Next" and "Open in FreeCAD" for a model, as far as the slicers and
/// the mesh editors open its kind; with several of either a ▾ lists the others. After them the
/// plugins that take the selection, each with its own words ("Apply texture …"), as in the
/// context menu. Which was clicked: (index of the slicer, index of the editor, id of the plugin).
pub fn open_buttons(
    ui: &mut Ui,
    entry: &Entry,
    slicers: super::SlicerList<'_>,
    editors: super::EditorList<'_>,
    plugins: &[(String, String)],
) -> (Option<usize>, Option<usize>, Option<String>) {
    let slicers =
        if meshgrove_core::formats::opens_in_slicer(&entry.name) { slicers } else { super::SlicerList::default() };
    let usable = editors.usable(entry.kind);
    let mut clicked = (None, None, None);
    if slicers.is_empty() && usable.is_empty() && plugins.is_empty() {
        return clicked;
    }
    ui.add_space(8.0);
    // The kit's buttons, as high as the ▾ beside them. Each program has its row, with the ▾ for
    // the alternatives right behind it; a name too long for the pane is cut short.
    let more = solidcraft_theme::Tokens::get().control_height + 2.0;
    let button = |ui: &mut Ui, text: std::borrow::Cow<str>, beside: f32| {
        let room = (ui.available_width() - beside).max(60.0);
        super::settings_kit::bar_button_within(ui, &text, room).on_hover_text(text)
    };
    // With the programs' icons on, every button has a picture in front: the program's own
    // icon, or our sign for a program without one and for a plugin (plugins bring no icon of
    // their own yet). So all the buttons start in one line.
    let icons = super::program_icons::enabled();
    let icon = |ui: &mut Ui, program: Option<&str>, sign: &str| {
        if !icons {
            return;
        }
        let t = solidcraft_theme::Tokens::get();
        let (slot, _) = ui.allocate_exact_size(egui::vec2(22.0, t.control_height), egui::Sense::hover());
        let at = egui::Rect::from_center_size(slot.center(), egui::vec2(20.0, 20.0));
        if !program.is_some_and(|name| super::program_icons::paint(ui, at, name)) {
            solidcraft_ui_kit::icons::paint_ink(ui.painter(), at.shrink(2.0), sign, t.form_dim);
        }
        ui.add_space(3.0);
    };
    let row = |ui: &mut Ui, add: &mut dyn FnMut(&mut Ui)| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            add(ui);
        });
    };
    if let Some(name) = slicers.names.get(slicers.default) {
        let others = slicers.names.len() > 1;
        row(ui, &mut |ui| {
            icon(ui, Some(name), "explode");
            if button(ui, t!("menu.open_in_slicer", name = name), if others { more } else { 0.0 }).clicked() {
                clicked.0 = Some(slicers.default);
            }
            if others {
                super::menus::button(ui, "▾", |ui| {
                    for (i, other) in slicers.names.iter().enumerate().filter(|(i, _)| *i != slicers.default) {
                        let label = t!("menu.open_in_slicer", name = other);
                        if super::menus::item_program(ui, other, "explode", &label) {
                            clicked.0 = Some(i);
                        }
                    }
                })
                .response
                .on_hover_text(t!("menu.open_in_other_slicer"));
            }
        });
    }
    if let Some((index, name)) = usable.first() {
        let others = usable.len() > 1;
        row(ui, &mut |ui| {
            icon(ui, Some(name), "edit");
            if button(ui, t!("menu.open_in_editor", name = name), if others { more } else { 0.0 }).clicked() {
                clicked.1 = Some(*index);
            }
            if others {
                super::menus::button(ui, "▾", |ui| {
                    for (index, other) in &usable[1..] {
                        let label = t!("menu.open_in_editor", name = other);
                        if super::menus::item_program(ui, other, "edit", &label) {
                            clicked.1 = Some(*index);
                        }
                    }
                })
                .response
                .on_hover_text(t!("menu.open_in_other_editor"));
            }
        });
    }
    // A row per plugin, like the programs: its sign in front, then its button.
    for (id, label) in plugins {
        row(ui, &mut |ui| {
            icon(ui, None, "settings_plug");
            if button(ui, label.into(), 0.0).clicked() {
                clicked.2 = Some(id.clone());
            }
        });
    }
    clicked
}

/// The star and the lists holding the selection (library files only; the tag section says so).
fn lists_row(ui: &mut Ui, lists: &ListsOfSelection, enabled: bool, count: usize, out: &mut DetailsOutput) {
    if !enabled {
        return;
    }
    ui.add_space(10.0);
    ui.label(RichText::new(t!("lists.title")).weak());
    ui.horizontal_wrapped(|ui| {
        use super::settings_kit::bar_button_if;
        // The star is drawn as switched on while the selection is a favourite.
        let (star, hint) = if lists.favorite {
            (format!("★ {}", t!("lists.favorite")), t!("lists.unfavorite_hint"))
        } else {
            (format!("☆ {}", t!("lists.favorite")), t!("lists.favorite_hint"))
        };
        if bar_button_if(ui, &star, true, lists.favorite).on_hover_text(hint).clicked() {
            out.toggle_favorite = true;
        }
        for (list, n) in lists.lists.iter().filter(|(l, _)| !matches!(l.kind, ListKind::Favorites | ListKind::Recent)) {
            let icon = if list.kind == ListKind::Print { "🖶" } else { "📁" };
            let label = if count > 1 && *n < count {
                format!("{icon} {} ({n}/{count})", list.name)
            } else {
                format!("{icon} {}", list.name)
            };
            if bar_button_if(ui, &label, true, false).on_hover_text(t!("lists.open_hint")).clicked() {
                out.open_list = Some(list.id);
            }
        }
    });
}

/// What the print log says, the print buttons and, on a print list, the copies.
fn print_row(ui: &mut Ui, print: &PrintInfo, out: &mut DetailsOutput) {
    if !print.enabled {
        return;
    }
    ui.add_space(10.0);
    ui.label(RichText::new(t!("print.title")).weak());
    let status = print.status;
    let summary = match (status.last, status.last_printed) {
        (Some((PrintResult::Failed, at)), _) => {
            t!("print.last_failed", date = i18n::datetime(at), count = status.printed).into_owned()
        }
        (_, Some(at)) => t!("print.printed_times", count = status.printed, date = i18n::datetime(at)).into_owned(),
        _ => t!("print.never").into_owned(),
    };
    ui.label(summary);
    ui.horizontal_wrapped(|ui| {
        use super::settings_kit::bar_button;
        if bar_button(ui, &t!("print.mark_printed")).clicked() {
            out.print = Some(PrintResult::Printed);
        }
        if bar_button(ui, &t!("print.mark_failed")).clicked() {
            out.print = Some(PrintResult::Failed);
        }
        if status.last.is_some() && bar_button(ui, &t!("print.undo")).on_hover_text(t!("print.undo_hint")).clicked() {
            out.undo_print = true;
        }
    });
    if let Some((list, wanted, done)) = print.on_list {
        ui.horizontal(|ui| {
            ui.label(t!("print.on_list", list = list));
            if super::settings_kit::small_if(ui, wanted > 1, "−", &t!("print.fewer")).clicked() {
                out.quantity = Some(wanted - 1);
            }
            ui.label(super::settings_kit::strong(wanted.to_string()));
            if super::settings_kit::small(ui, "+", &t!("print.more")).clicked() {
                out.quantity = Some(wanted + 1);
            }
            ui.weak(t!("print.copies_done", done = done));
        });
    }
}

fn tag_editor(ui: &mut Ui, ed: TagEditor<'_>, style: &TagStyle, count: usize, out: &mut DetailsOutput) {
    ui.add_space(10.0);
    ui.label(RichText::new(t!("tags.title")).weak());
    if !ed.enabled {
        ui.label(t!("tags.only_library"));
        if ed.can_add_folder && super::settings_kit::action(ui, t!("sidebar.add_root"), true).clicked() {
            out.add_folder = true;
        }
        return;
    }
    ui.horizontal_wrapped(|ui| {
        for (tag, n) in ed.on_selection {
            let label =
                if count > 1 && *n < count { format!("{tag} ({n}/{count})  ✖") } else { format!("{tag}  ✖") };
            if tags::chip(ui, style, tag, &label).on_hover_text(t!("tags.remove_hint")).clicked() {
                out.remove_tag = Some(tag.clone());
            }
        }
    });
    let on_all = |tag: &str| ed.on_selection.iter().any(|(t, n)| t.eq_ignore_ascii_case(tag) && *n >= count);
    let mut field = None;
    ui.horizontal(|ui| {
        // Suggested tags by group, the most used own tags first.
        // Every tag with a dot in its colour, as in the sidebar.
        super::menus::button(ui, "▾", |ui| {
            use super::menus;
            super::scroll_menu(ui, "tag-menu", |ui| {
                let own: Vec<&String> = ed
                    .all
                    .iter()
                    .filter(|(t, _)| style.group_of(t) == Group::Own && !on_all(t))
                    .take(10)
                    .map(|(t, _)| t)
                    .collect();
                if !own.is_empty() {
                    menus::heading(ui, &Group::Own.title());
                    for tag in own {
                        if menus::swatch(ui, style.colors(tag).0, tag) {
                            out.add_tag = Some(tag.clone());
                        }
                    }
                    menus::separator(ui);
                }
                for group in Group::SUGGESTED {
                    menus::submenu(ui, "checkpoint", &group.title(), |ui| {
                        super::scroll_menu(ui, "tag-group", |ui| {
                            for tag in tags::suggested(group, style).into_iter().filter(|t| !on_all(t)) {
                                if menus::swatch(ui, style.colors(&tag).0, &tag) {
                                    out.add_tag = Some(tag);
                                }
                            }
                        });
                    });
                }
            });
        })
        .response
        .on_hover_text(t!("tags.suggestions_hint"));
        match ed.ai {
            Some((_, true)) => {
                crate::ui::loading::mark(ui).on_hover_text(t!("actions.tags_asking"));
            }
            Some((_, false))
                if super::settings_kit::bar_button(ui, "✨").on_hover_text(t!("actions.tags_hint")).clicked() =>
            {
                out.ai_tags = true;
            }
            _ => {}
        }
        // The kit's field, as high as the two buttons before it.
        let hint = t!("tags.add_hint");
        field = Some(super::settings_kit::text_field_named(ui, "info-tag-field", ed.input, &hint, f32::INFINITY));
    });
    let Some(field) = field else { return };
    if ed.focus {
        field.request_focus();
    }
    // Existing tags and suggestions that match what is typed (all existing ones while the field
    // is empty): the ones that start with it first. Up/Down pick one, Enter takes it.
    // The AI's tags (asked for with ✨) come first, also while nothing is typed.
    let needle = ed.input.trim().to_lowercase();
    let candidate =
        |tag: String, existing: bool, ai: bool| Candidate { label: tag, detail: String::new(), existing, value: ai };
    let in_library = |tag: &str| ed.all.iter().any(|(t, _)| t.eq_ignore_ascii_case(tag));
    let mut all: Vec<Candidate<bool>> = ed
        .ai
        .map(|(tags, _)| {
            tags.iter().filter(|t| !on_all(t)).map(|t| candidate(t.clone(), in_library(t), true)).collect()
        })
        .unwrap_or_default();
    let from_ai = all.len();
    if !needle.is_empty() || ed.idle_chips {
        for (tag, _) in ed.all.iter().filter(|(tag, _)| !on_all(tag)) {
            if !all.iter().any(|c| c.label.eq_ignore_ascii_case(tag)) {
                all.push(candidate(tag.clone(), true, false));
            }
        }
    }
    if !needle.is_empty() {
        for group in Group::SUGGESTED {
            for tag in tags::suggested(group, style) {
                if !on_all(&tag) && !all.iter().any(|c| c.label.eq_ignore_ascii_case(&tag)) {
                    all.push(candidate(tag, false, false));
                }
            }
        }
    }
    let candidates: Vec<(String, bool, bool)> =
        suggest::rank(&needle, all, 8 + from_ai).into_iter().map(|c| (c.label, c.existing, c.value)).collect();
    // While something is typed the matches float under the field, as in the review: nothing
    // below moves when they come and go. A click on the list is a click outside the field to
    // egui; the list is kept for that frame and the field gets the keyboard back.
    let typing = !needle.is_empty();
    let held_id = field.id.with("list-held");
    let held = ui.data(|d| d.get_temp::<bool>(held_id)).unwrap_or(false);
    let floating = typing && (field.has_focus() || field.lost_focus() || held);
    let picked = suggest::highlight(ui, field.id.with("pick"), &needle, candidates.len(), field.has_focus());
    let mut take = None;
    if field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
        if let Some((tag, ..)) = picked.and_then(|i| candidates.get(i)) {
            take = Some(tag.clone());
        } else if !ed.input.trim().is_empty() {
            take = Some(ed.input.trim().to_owned());
        }
    }
    let mut down = false;
    if floating && !candidates.is_empty() {
        let rows: Vec<suggest::Offer> = candidates
            .iter()
            .map(|(tag, existing, ai)| suggest::Offer {
                name: tag.clone(),
                about: match (*ai, *existing) {
                    (true, _) => t!("actions.tag_from_ai").into_owned(),
                    (false, true) => match ed.all.iter().find(|(t, _)| t.eq_ignore_ascii_case(tag)) {
                        Some((_, files)) => t!("review.tag_files", count = *files).into_owned(),
                        None => String::new(),
                    },
                    (false, false) => t!("review.tag_suggested").into_owned(),
                },
                dot: Some(style.colors(tag).0),
            })
            .collect();
        let place = (field.rect.left_bottom() + egui::vec2(0.0, 2.0), egui::Align2::LEFT_TOP);
        let width = field.rect.width().clamp(200.0, 320.0);
        let (clicked, on_list) = suggest::floating_list(ui, field.id.with("tags"), place, width, &rows, picked);
        down = on_list;
        if let Some(i) = clicked {
            take = Some(candidates[i].0.clone());
        }
    }
    ui.data_mut(|d| d.insert_temp(held_id, down));
    // With nothing typed, the AI's tags and (when the settings say so) the library's own stay
    // as chips under the field, to take with one click.
    if !typing && !candidates.is_empty() {
        ui.horizontal_wrapped(|ui| {
            for (i, (tag, existing, ai)) in candidates.iter().enumerate() {
                let label = match (*ai, *existing) {
                    (true, _) => format!("+ {tag} ✨"),
                    (false, true) => format!("+ {tag}"),
                    (false, false) => format!("+ {tag} ✱"),
                };
                let mut response = tags::chip(ui, style, tag, &label);
                if *ai {
                    response = response.on_hover_text(t!("actions.tag_from_ai"));
                } else if !*existing {
                    response = response.on_hover_text(t!("tags.suggestion_unused"));
                }
                if picked == Some(i) || response.has_focus() {
                    ui.painter().rect_stroke(
                        response.rect.expand(1.5),
                        9.0,
                        egui::Stroke::new(1.5, ui.visuals().strong_text_color()),
                        egui::StrokeKind::Outside,
                    );
                }
                if response.clicked() {
                    take = Some(tag.clone());
                }
            }
        });
    }
    if let Some(tag) = take {
        out.add_tag = Some(tag);
        ed.input.clear();
        field.request_focus();
    }
}

fn note_editor(ui: &mut Ui, ed: NoteEditor<'_>, out: &mut DetailsOutput) {
    if !ed.enabled {
        return; // the tag section already explains that this needs the library
    }
    ui.add_space(10.0);
    ui.label(RichText::new(t!("notes.title")).weak());
    let hint = if ed.mixed { t!("notes.mixed_hint") } else { t!("notes.hint") };
    // The kit has one line fields; several lines are egui's in the same fill and frame.
    let field = egui::TextEdit::multiline(ed.text)
        .hint_text(hint)
        .desired_rows(3)
        .desired_width(f32::INFINITY)
        .background_color(solidcraft_theme::Tokens::get().input_fill());
    out.note_changed = ui.add(field).changed();
}

/// "45" or "22,5" — rotation angles for the bed check.
pub fn angle(degrees: f32) -> String {
    if degrees.fract() == 0.0 { format!("{degrees:.0}") } else { i18n::decimal(degrees) }
}

/// "passt auf Anycubic Kobra S1", "passt nur gedreht (45°) …", "zu groß für …: X +12,0 mm".
pub fn fit_text(fit: Fit, bed: &str) -> String {
    match fit {
        Fit::Fits => t!("bed.fits", bed = bed),
        Fit::Rotated(a) => t!("bed.rotated", bed = bed, angle = angle(a)),
        Fit::TooBig(over) => {
            let parts: Vec<String> = ["X", "Y", "Z"]
                .iter()
                .zip(over)
                .filter(|(_, mm)| *mm > 0.0)
                .map(|(axis, mm)| format!("{axis} +{}", i18n::length(mm)))
                .collect();
            let over = if parts.is_empty() { t!("bed.diagonal").into_owned() } else { parts.join(", ") };
            t!("bed.too_big", bed = bed, over = over)
        }
    }
    .into_owned()
}

pub fn facts(
    ui: &mut Ui,
    entry: &Entry,
    thumb: Option<&Thumb>,
    model: &ModelStatus,
    printers: &[Printer],
    (checks, coming): (Option<&MeshChecks>, bool),
) {
    Grid::new("details_facts").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
        let kind = if meshgrove_core::formats::is_sliced_project(&entry.name) {
            t!("kind.gcode_3mf").into_owned()
        } else {
            kind_name(entry.kind)
        };
        fact(ui, &t!("details.type"), &kind);
        if !entry.is_dir() {
            fact(ui, &t!("details.file_size"), &i18n::file_size(entry.size));
        }
        if let Some(modified) = entry.modified {
            fact(ui, &t!("details.modified"), &i18n::datetime(modified));
        }
        let meta = match thumb {
            Some(Thumb::Ready(_, meta)) => Some(meta),
            _ => None,
        };
        let info = match model {
            ModelStatus::Ready(info) => Some(info.as_ref()),
            _ => None,
        };
        let size = info.map(|i| i.size_mm).or_else(|| meta.and_then(|m| m.size_mm).map(glam::Vec3::from));
        // Toolpaths are drawn from no triangles.
        let triangles =
            info.map(|i| i.triangles).or_else(|| meta.and_then(|m| m.triangles)).filter(|_| entry.kind != Kind::Gcode);
        // The model window has no thumbnail: there the loaded G-code (of the shown plate) tells.
        let project = meta.and_then(|m| m.gcode.as_deref());
        let gcode = project.or_else(|| info.and_then(|i| i.gcode.as_deref()));
        if let Some(size) = size {
            fact(ui, &t!("details.dimensions"), &i18n::dimensions(size));
            // G-code is placed already; whether it suits the printer is told by its printer row.
            match printers {
                _ if gcode.is_some() => {}
                [] => {}
                [only] => {
                    let fit = printer::fit(size.to_array(), &only.bed());
                    ui.label(RichText::new(t!("bed.label")).weak());
                    let text = fit_text(fit, &only.name);
                    match fit {
                        Fit::Fits => ui.add(egui::Label::new(format!("✔ {text}")).wrap()),
                        Fit::Rotated(_) => ui.colored_label(ui.visuals().warn_fg_color, format!("↻ {text}")),
                        Fit::TooBig(_) => ui.colored_label(ui.visuals().error_fg_color, format!("✖ {text}")),
                    };
                    ui.end_row();
                }
                many => {
                    ui.label(RichText::new(t!("bed.label_many")).weak());
                    printer_fits(ui, size.to_array(), many);
                    ui.end_row();
                }
            }
        }
        if let Some(triangles) = triangles {
            fact(ui, &t!("details.triangles"), &i18n::count(triangles));
        }
        // A thumbnail made just now carries its check before the library has stored it.
        let checks = checks.or_else(|| meta.and_then(|m| m.checks.as_deref()));
        // A file without a thumbnail says why in the problem row below.
        if !matches!(thumb, Some(Thumb::Failed(_))) {
            check_row(ui, entry.kind, size.map(|s| s.to_array()), checks, coming);
        }
        // Only a closed surface has a volume.
        if let Some(volume) = checks.and_then(|c| c.volume_mm3) {
            weight_row(ui, volume);
        }
        if let Some(info) = info
            && let Some(plate) = info.plate
            && info.plate_count > 1
        {
            fact(ui, &t!("details.shown"), &t!("details.plate_of", n = plate, total = info.plate_count));
        }
        if let Some(info) = info {
            for (label, value) in [
                ("details.title", &info.title),
                ("details.designer", &info.designer),
                ("details.application", &info.application),
            ] {
                if let Some(value) = value {
                    fact(ui, &t!(label), value);
                }
            }
        }
        if let Some(gcode) = gcode {
            let swatches =
                info.is_some_and(|i| !i.filaments.is_empty()) || meta.is_some_and(|m| !m.filaments.is_empty());
            gcode_facts(ui, gcode, !swatches, printers);
        }
        // The viewer's plate knows the materials; the thumbnail only the colours of the first
        // plate, G-code the materials of its extruders as well.
        let material = |i: usize| gcode.and_then(|g| g.materials.get(i)).map(String::as_str);
        // The facts of a sliced project with several plates are those of all plates: so are its
        // filaments then.
        let all_plates = project.is_some() && info.is_some_and(|i| i.plate_count > 1);
        let filaments: Vec<(Option<u32>, [u8; 3], Option<&str>)> = match info {
            Some(info) if !info.filaments.is_empty() && !all_plates => {
                info.filaments.iter().map(|f| (Some(f.slot), f.color, f.material.as_deref())).collect()
            }
            _ => meta
                .map(|m| m.filaments.iter().enumerate().map(|(i, &c)| (None, c, material(i))).collect())
                .unwrap_or_default(),
        };
        if !filaments.is_empty() {
            ui.label(RichText::new(t!("details.filaments")).weak());
            filament_swatches(ui, &filaments);
            ui.end_row();
        }
        if meta.is_some_and(|m| m.embedded) {
            fact(ui, &t!("details.preview"), &t!("details.preview_embedded"));
        }
        if let Some(Thumb::Failed(error)) = thumb {
            ui.label(RichText::new(t!("details.problem")).weak());
            ui.colored_label(ui.visuals().warn_fg_color, error);
            ui.end_row();
        }
    });
}

/// The printability check: "✔ geschlossen · 1 Teil · 41,2 cm³", or one warning per problem.
/// Whether it fits a printer is the printer row's business.
fn check_row(ui: &mut Ui, kind: Kind, size: Option<[f32; 3]>, c: Option<&MeshChecks>, coming: bool) {
    let problems: Vec<Problem> = checks::problems(kind, size, c, &[], config::model_units());
    let waiting = c.is_none() && coming && checks::checked(kind);
    if problems.is_empty() && c.is_none() && !waiting {
        return;
    }
    ui.label(RichText::new(t!("checks.label")).weak());
    ui.vertical(|ui| {
        if waiting {
            ui.weak(t!("checks.pending"));
        }
        if problems.is_empty()
            && let Some(c) = c
        {
            let mut parts = vec![t!("checks.sound").into_owned(), parts_text(c.shells)];
            if let Some(v) = c.volume_mm3 {
                parts.push(volume_text(v));
            }
            let mut text = format!("✔ {}", parts.join(" · "));
            if c.skipped.is_some() {
                text = format!("✔ {}", t!("checks.skipped"));
            }
            ui.add(egui::Label::new(text).wrap());
        }
        for p in &problems {
            ui.colored_label(ui.visuals().warn_fg_color, format!("⚠ {}", problem_text(p)))
                .on_hover_text(t!("checks.hint"));
        }
    });
    ui.end_row();
}

/// About what the model weighs printed solid ("≈ 52 g PLA, massiv"), how that is reckoned in
/// its tooltip: real prints with infill are lighter.
fn weight_row(ui: &mut Ui, volume_mm3: f64) {
    let filament = config::filament();
    let (material, density) = (filament.name(), i18n::short_decimal(filament.density() as f32));
    let text = t!("details.weight_solid", grams = grams_text(filament.solid_grams(volume_mm3)), material = material);
    ui.label(RichText::new(t!("details.weight")).weak());
    ui.add(egui::Label::new(text).wrap()).on_hover_text(t!(
        "details.weight_hint",
        material = material,
        density = density
    ));
    ui.end_row();
}

/// "9,9" below ten grams, whole grams above ("52", "1.234").
fn grams_text(grams: f64) -> String {
    if grams < 10.0 { i18n::decimal(grams as f32) } else { i18n::count(grams.round() as usize) }
}

/// "1 Teil", "3 Teile"
fn parts_text(shells: u32) -> String {
    if shells == 1 { t!("checks.one_part").into_owned() } else { t!("checks.parts", count = shells).into_owned() }
}

/// "41,2 cm³", or cubic inches with imperial units.
fn volume_text(mm3: f64) -> String {
    match config::display_units() {
        config::DisplayUnits::Imperial => format!("{} in³", i18n::decimal((mm3 / 16_387.064) as f32)),
        _ => format!("{} cm³", i18n::decimal((mm3 / 1000.0) as f32)),
    }
}

/// One line about a [`Problem`], for the info pane, tooltips and the inbox.
pub fn problem_text(p: &Problem) -> String {
    match p {
        Problem::Open(1) => t!("checks.open_one"),
        Problem::Open(n) => t!("checks.open", count = i18n::count(*n as usize)),
        Problem::NonManifold(1) => t!("checks.non_manifold_one"),
        Problem::NonManifold(n) => t!("checks.non_manifold", count = i18n::count(*n as usize)),
        Problem::Degenerate(1) => t!("checks.degenerate_one"),
        Problem::Degenerate(n) => t!("checks.degenerate", count = i18n::count(*n as usize)),
        Problem::ManyTriangles(n) => t!("checks.many_triangles", count = i18n::count(*n as usize)),
        Problem::Tiny { max_mm, as_inch_mm } => {
            t!("checks.tiny", size = i18n::length(*max_mm), inch = i18n::length(*as_inch_mm))
        }
        Problem::Huge { max_mm } => t!("checks.huge", size = i18n::length(*max_mm)),
        Problem::FitsNone => t!("checks.fits_none"),
        Problem::Unreadable(e) => t!("checks.unreadable", error = e),
    }
    .into_owned()
}

/// "✔ passt auf Kobra S1, A1 ↻ · ✖ zu groß für A1 mini", each printer's details on hover.
fn printer_fits(ui: &mut Ui, size: [f32; 3], printers: &[Printer]) {
    let fits = printer::fits_all(size, printers);
    let mut ok = Vec::new();
    let mut too_big = Vec::new();
    for (p, fit) in &fits {
        match fit {
            Fit::Fits => ok.push(p.name.clone()),
            Fit::Rotated(_) => ok.push(format!("{} ↻", p.name)),
            Fit::TooBig(_) => too_big.push(p.name.clone()),
        }
    }
    let hover: Vec<String> = fits.iter().map(|(p, fit)| fit_text(*fit, &p.name)).collect();
    ui.vertical(|ui| {
        if !ok.is_empty() {
            ui.add(egui::Label::new(format!("✔ {}", t!("bed.fits_on", printers = ok.join(", ")))).wrap());
        }
        if !too_big.is_empty() {
            let color = if ok.is_empty() { ui.visuals().error_fg_color } else { ui.visuals().weak_text_color() };
            ui.colored_label(color, format!("✖ {}", t!("bed.too_big_for", printers = too_big.join(", "))));
        }
    })
    .response
    .on_hover_text(hover.join("\n"));
}

/// What the slicer wrote into a G-code file; warns when it was sliced for another printer.
/// `materials` adds the materials to the filament row (when no colour swatches show them).
fn gcode_facts(ui: &mut Ui, g: &GcodeFacts, materials: bool, printers: &[Printer]) {
    if let Some(slicer) = &g.slicer {
        fact(ui, &t!("gcode.slicer"), slicer);
    }
    if let Some(printer) = &g.printer {
        ui.label(RichText::new(t!("gcode.printer")).weak());
        match printer::printer_for_gcode(printer, printers) {
            None if !printers.is_empty() => {
                let names: Vec<&str> = printers.iter().map(|p| p.name.as_str()).collect();
                ui.colored_label(ui.visuals().warn_fg_color, format!("⚠ {printer}")).on_hover_text(t!(
                    "gcode.other_printer",
                    printer = printer,
                    bed = names.join(", ")
                ));
            }
            // Several printers: name the one it was matched to when the slicer's name differs.
            Some(p) if printers.len() > 1 && !p.name.eq_ignore_ascii_case(printer) => {
                ui.add(egui::Label::new(format!("{printer} → {}", p.name)).wrap());
            }
            _ => {
                ui.add(egui::Label::new(printer).wrap());
            }
        }
        ui.end_row();
    }
    if let Some(time) = &g.print_time {
        fact(ui, &t!("gcode.print_time"), time);
    }
    let mut used: Vec<String> = Vec::new();
    if materials && !g.materials.is_empty() {
        used.push(g.materials.join(", "));
    }
    if let Some(grams) = g.filament_g {
        used.push(format!("{} g", i18n::decimal(grams)));
    }
    if let Some(metres) = g.filament_m {
        used.push(format!("{} m", i18n::decimal(metres)));
    }
    if !used.is_empty() {
        fact(ui, &t!("gcode.filament_used"), &used.join(" · "));
    }
    let layer = g.layer_height.map(i18n::short_length);
    let layers = match (g.layers, layer) {
        (Some(n), Some(h)) => Some(format!("{} × {h}", i18n::count(n as usize))),
        (Some(n), None) => Some(i18n::count(n as usize)),
        (None, h) => h,
    };
    if let Some(layers) = layers {
        fact(ui, &t!("gcode.layers"), &layers);
    }
    if let Some(nozzle) = g.nozzle {
        fact(ui, &t!("gcode.nozzle"), &i18n::short_length(nozzle));
    }
    // The slicer does not say which currency; the user knows their filament prices.
    if let Some(cost) = g.cost.filter(|c| *c > 0.0) {
        fact(ui, &t!("gcode.cost"), &i18n::money(cost));
    }
}

/// Plate pictures; clicking one shows that plate in the viewer. Returns the clicked plate.
pub fn plates(ui: &mut Ui, plates: &[(usize, egui::TextureHandle)], active: Option<usize>) -> Option<usize> {
    let mut clicked = None;
    ui.add_space(8.0);
    ui.label(RichText::new(t!("details.plates")).weak()).on_hover_text(t!("details.plates_hint"));
    egui::ScrollArea::horizontal().id_salt("plates").show(ui, |ui| {
        ui.horizontal(|ui| {
            for (number, texture) in plates {
                ui.vertical(|ui| {
                    let image = egui::Image::new(texture).fit_to_exact_size(egui::vec2(96.0, 96.0)).corner_radius(4.0);
                    let response = ui.add(image.sense(egui::Sense::click()));
                    if active == Some(*number) {
                        let stroke = egui::Stroke::new(2.0, ui.visuals().selection.stroke.color);
                        ui.painter().rect_stroke(response.rect.expand(2.0), 5.0, stroke, egui::StrokeKind::Outside);
                    }
                    if response.clicked() {
                        clicked = Some(*number);
                    }
                    response.on_hover_ui(|ui| {
                        ui.add(egui::Image::new(texture).fit_to_exact_size(egui::vec2(360.0, 360.0)));
                    });
                    ui.small(t!("details.plate", n = number));
                });
            }
        });
    });
    clicked
}

/// One colour chip per filament (slot number inside, details on hover), then the materials.
fn filament_swatches(ui: &mut Ui, filaments: &[(Option<u32>, [u8; 3], Option<&str>)]) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for &(slot, [r, g, b], material) in filaments {
            let (rect, response) = ui.allocate_exact_size(egui::vec2(20.0, 20.0), egui::Sense::hover());
            let painter = ui.painter();
            painter.rect_filled(rect, 4.0, egui::Color32::from_rgb(r, g, b));
            painter.rect_stroke(rect, 4.0, ui.visuals().widgets.noninteractive.fg_stroke, egui::StrokeKind::Inside);
            if let Some(slot) = slot {
                // Dark digits on light filaments and the other way round.
                let luma = 0.2126 * f32::from(r) + 0.7152 * f32::from(g) + 0.0722 * f32::from(b);
                let ink = if luma > 140.0 { egui::Color32::BLACK } else { egui::Color32::WHITE };
                painter.text(rect.center(), egui::Align2::CENTER_CENTER, slot, egui::FontId::proportional(11.0), ink);
            }
            let hex = format!("#{r:02X}{g:02X}{b:02X}");
            response.on_hover_text(match (slot, material) {
                (Some(n), Some(material)) => t!("details.filament_material", n = n, material = material, color = hex),
                (Some(n), None) => t!("details.filament", n = n, color = hex),
                _ => hex.into(),
            });
        }
        let mut materials: Vec<&str> = filaments.iter().filter_map(|f| f.2).collect();
        materials.dedup();
        materials.sort_unstable();
        materials.dedup();
        if !materials.is_empty() {
            ui.add_space(4.0);
            ui.label(materials.join(", "));
        }
    });
}

fn fact(ui: &mut Ui, label: &str, value: &str) {
    ui.label(RichText::new(label).weak());
    ui.add(egui::Label::new(value).wrap());
    ui.end_row();
}

pub fn kind_name(kind: Kind) -> String {
    match kind {
        Kind::Folder => t!("kind.folder"),
        Kind::Stl => t!("kind.stl"),
        Kind::ThreeMf => t!("kind.3mf"),
        Kind::Step => t!("kind.step"),
        Kind::Obj => t!("kind.obj"),
        Kind::Ply => t!("kind.ply"),
        Kind::Gltf => t!("kind.gltf"),
        Kind::Archive => t!("kind.archive"),
        Kind::Image => t!("kind.image"),
        Kind::Pdf => t!("kind.pdf"),
        Kind::Gcode => t!("kind.gcode"),
        Kind::Text => t!("kind.text"),
        Kind::Other => t!("kind.other"),
    }
    .into_owned()
}
