//! The tile grid. Only rows on screen are laid out (`show_rows`), and the tiles on screen are
//! reported to the thumbnail service so they are generated first. Folder tiles can show a
//! mosaic of the models inside them.

use std::cmp::Ordering;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use egui::text::{LayoutJob, TextWrapping};
use egui::{Align, Color32, FontId, Key, Rect, ScrollArea, Sense, TextureOptions, Ui, pos2, vec2};
use meshgrove_core::Kind;
use meshgrove_core::cache::{ThumbCache, ThumbMeta};
use meshgrove_core::checks::{self, Problem};
use meshgrove_core::config::{self, PrintFilter, SortKey, TileLayout};
use meshgrove_core::listing::{self, Entry};
use meshgrove_core::lists::{ListKind, Marks, PrintResult};
use meshgrove_core::printer::{self, Fit, Printer};

use super::icons;
use super::tags::TagStyle;
use super::tile_overlay::{self, Check, FAVORITE_GOLD, PRINTED_GREEN, PrintMark};

mod list;
use super::turntable::HoveredTile;
use crate::thumbs::{self, Job, ThumbResult, ThumbService};
pub use list::ListSettings;

const SPACING: f32 = 8.0;
const PAD: f32 = 6.0;
const LABEL_FONT: f32 = 12.5;

const TEXTURE_OPTIONS: TextureOptions = TextureOptions {
    magnification: egui::TextureFilter::Linear,
    minification: egui::TextureFilter::Linear,
    wrap_mode: egui::TextureWrapMode::ClampToEdge,
    mipmap_mode: Some(egui::TextureFilter::Linear),
};

pub enum Thumb {
    Pending,
    Ready(egui::TextureHandle, ThumbMeta),
    Failed(String),
}

pub enum Action {
    /// Double-click / Enter on an entry (index into the shown entries): folders and archives are
    /// entered, models get a window of their own, other files open in their default app.
    Open(usize),
    /// Open a model with the system's default app (usually a slicer) instead.
    OpenWithDefaultApp(usize),
    /// Go to the folder that contains a search or "include subfolders" result.
    ShowInFolder(usize),
    /// The following act on the selection.
    /// Large preview of the selected model.
    Preview,
    /// Open the selected file with this plugin.
    OpenWithPlugin(String),
    /// A column title of the list view was clicked: sort by it (the same again: the other way round).
    SortBy(SortKey),
    /// Index the selected library folder (or archive) and everything below it again.
    Rescan,
    OpenInSlicer,
    /// Another slicer than the default, by its index in the settings' list.
    OpenInSlicerWith(usize),
    /// An editor by its index in the settings' list.
    OpenInEditor(usize),
    ShowInFileManager,
    CopyPaths,
    /// Copy the files themselves (Ctrl+C), for pasting in Dolphin or the slicer.
    CopyFiles,
    /// Paste the files on the clipboard into the folder entry, or the folder shown (Ctrl+V).
    PasteFiles(Option<usize>),
    /// Cut the files (Ctrl+X): on the clipboard like a copy, and the next paste moves them.
    CutFiles,
    EditTags,
    /// Favourite on, or off when every selected file is one already.
    ToggleFavorite,
    AddToList(i64),
    /// Log a print of the selection.
    Print(PrintResult),
    /// A new list with the selection on it.
    NewList(ListKind, String),
    RemoveFromList(i64),
    Trash,
    /// The selection is done: it leaves the inbox.
    InboxDone,
    /// Ask the user's AI for tags for the selection (suggested in the review).
    SuggestTags,
    /// Suggest moving the selection into the folders of its tags (Settings → Tags).
    PlaceByTag,
    /// Put the selection into the chat's message field.
    MentionInChat,
    /// `meshgrove:<id>` of the selection, for an assistant using the MCP server.
    CopyReference,
    /// Unpack the selected archives into folders named after them, beside them.
    Unpack,
    /// Pack the selection into a new ZIP of this name, beside it.
    Pack(String),
    /// Add the selection to this ZIP nearby.
    AddToArchive(PathBuf),
}

/// What the context menu can offer for the current selection.
#[derive(Default)]
pub struct MenuContext {
    /// The slicers (names) and the default one.
    pub slicers: Vec<String>,
    pub default_slicer: usize,
    /// The mesh editor, if it opens a file of the selection.
    /// The editors that open a file of the selection as (index, name), the default one first.
    pub editors: Vec<(usize, String)>,
    /// Why the selection cannot go to the trash (read-only drive, inside an archive).
    pub trash_blocked: Option<String>,
    pub can_tag: bool,
    /// Placing by tag is on, and the selection is in the library.
    pub can_place: bool,
    /// Lists files can be put on: (id, kind, name).
    pub lists: Vec<(i64, ListKind, String)>,
    /// Every selected file is a favourite.
    pub favorite: bool,
    /// The hand-made list shown now (id, name), for "remove from …".
    pub current_list: Option<(i64, String)>,
    /// The inbox is shown: its files can be ticked off.
    pub inbox: bool,
    /// The selection is one folder or archive of the library, which can be indexed again.
    pub rescan: bool,
    /// The folder shown takes pasted files (a real folder, not an archive or a list).
    pub can_paste: bool,
    /// The selection can be cut: files that could be moved (not read-only, not in an archive).
    pub can_cut: bool,
    /// The chat's AI may see the selection: it can suggest tags and be told about it.
    pub ai_chat: bool,
    /// AI may see some of the selection: references to it can be copied.
    pub ai_refs: bool,
    /// Plugins that open the selection: (id, the menu entry).
    pub plugin_openers: Vec<(String, String)>,
    /// The selection is archives of the library, whose folder can be written.
    pub can_unpack: bool,
    /// The selection is files and folders of one library folder (not inside an archive).
    pub can_pack: bool,
    /// The name offered for a new ZIP of the selection.
    pub pack_name: String,
    /// ZIPs in the selection's folder it could be added to: (path, name).
    pub archives_nearby: Vec<(PathBuf, String)>,
}

pub struct GalleryOutput {
    pub action: Option<Action>,
    /// Model tile under the pointer, for the hover turntable.
    pub hovered: Option<HoveredTile>,
    /// The visible part of the grid (for clipping overlays).
    pub viewport: Rect,
}

/// How the shown entries are filtered and ordered.
#[derive(Clone, PartialEq)]
pub struct Arrange {
    pub filter: String,
    pub only_models: bool,
    pub sort: SortKey,
    pub descending: bool,
    pub print: PrintFilter,
    /// The entries come in an order of their own (the last prints, newest first): no sorting.
    pub keep_order: bool,
    /// Files Meshgrove shows before the others, whatever the sorting.
    pub supported_first: bool,
}

#[derive(Default)]
pub struct Gallery {
    /// Files cut (Ctrl+X) and not pasted yet: shown faded.
    pub cut: Vec<PathBuf>,
    keys: Vec<Option<String>>,
    /// Folder entry index → thumbnail keys of the files previewed in its mosaic.
    mosaics: HashMap<usize, Vec<String>>,
    thumbs: HashMap<String, Thumb>,
    shown: Vec<usize>,
    /// The focused entry (details panel, keyboard).
    pub selected: Option<usize>,
    /// Multi-selection (Ctrl/Shift-click, Ctrl+A); contains `selected` when not empty.
    marked: BTreeSet<usize>,
    anchor: Option<usize>,
    /// Files with duplicates in the library → size of their duplicate group.
    duplicates: HashMap<PathBuf, usize>,
    visible: HashSet<String>,
    scroll_to_selected: bool,
    last_offset: f32,
    last_viewport_h: f32,
    /// Tile width as drawn: eases towards the laid-out width when it changes.
    shown_tile: f32,
    /// The tile that stays put on screen while the size animates, and its height from the
    /// viewport's top.
    zoom_anchor: Option<(usize, f32)>,
    /// Geometry of the previous frame (columns, tile width and height, scroll area), to place the anchor.
    last_layout: Option<(usize, f32, f32, Rect)>,
    /// Show the containing folder under each name (search results, flattened views).
    pub show_folders: bool,
    /// A tile was being dragged last frame: the wheel then zooms its preview, not the grid.
    tile_dragged: bool,
    /// The tile size the list view was last drawn with: a change sizes its previews again.
    last_list_tile: Option<f32>,
    /// The printers model tiles are checked against, the main one first.
    pub printers: Vec<Printer>,
    /// Favourite, print and tag marks of library files.
    marks: HashMap<PathBuf, Marks>,
    /// A print list is shown: its copies wanted and done per file.
    list_counts: HashMap<PathBuf, (u32, u32)>,
    pub tag_style: TagStyle,
    /// Which marks the tiles show where, and their names.
    pub layout: TileLayout,
    /// Tags a tile shows at most.
    pub tile_tag_count: usize,
    /// Colour dots instead of names on the tiles.
    pub tag_dots: bool,
    /// Folder tiles with more than four pictures fade through them.
    pub cycle_previews: bool,
    /// Soonest moment (seconds from now) a cycling folder tile needs a redraw.
    next_cycle: std::cell::Cell<Option<f32>>,
}

impl Gallery {
    pub fn with_printers(printers: Vec<Printer>) -> Gallery {
        Gallery { printers, ..Default::default() }
    }

    /// New contents. Thumbnails already loaded for files that are still shown are kept,
    /// so refreshing a folder does not flicker; everything else is queued.
    pub fn set_entries(&mut self, entries: &[Entry], mosaics: HashMap<usize, Vec<Entry>>, service: &ThumbService) {
        let key = |e: &Entry| ThumbCache::key(&e.path, e.size, e.modified, None);
        self.keys = entries.iter().map(|e| thumbs::has_thumbnail(e.kind).then(|| key(e))).collect();
        let mut jobs: Vec<Job> = entries
            .iter()
            .zip(&self.keys)
            .filter_map(|(e, k)| Some(Job { key: k.clone()?, path: e.path.clone(), kind: e.kind, background: false }))
            .collect();
        self.mosaics.clear();
        for (index, files) in mosaics {
            let keys = files.iter().map(key).collect();
            jobs.extend(files.into_iter().map(|f| Job { key: key(&f), path: f.path, kind: f.kind, background: false }));
            self.mosaics.insert(index, keys);
        }
        let mut old = std::mem::take(&mut self.thumbs);
        for job in &jobs {
            let thumb = old.remove(&job.key).unwrap_or(Thumb::Pending);
            self.thumbs.insert(job.key.clone(), thumb);
        }
        // Only what is not on screen yet needs the pipeline (cache hits are cheap, but not free).
        jobs.retain(|j| matches!(self.thumbs.get(&j.key), Some(Thumb::Pending)));
        service.set_jobs(jobs);
        self.visible.clear();
    }

    /// Forgets the selection and scroll position (a different folder or result set).
    pub fn reset_view(&mut self) {
        self.selected = None;
        self.marked.clear();
        self.anchor = None;
        self.last_offset = 0.0;
        self.scroll_to_selected = false;
    }

    pub fn apply_filter(&mut self, entries: &[Entry], arrange: &Arrange) {
        self.shown = arranged(entries, arrange, &self.marks, &self.list_counts);
        if self.selected.is_some_and(|s| !self.shown.contains(&s)) {
            self.selected = None;
        }
        let shown: HashSet<usize> = self.shown.iter().copied().collect();
        self.marked.retain(|i| shown.contains(i));
    }

    /// Eases the drawn tile width towards `target` (so Ctrl+wheel and the slider glide).
    fn animate_tile(&mut self, ctx: &egui::Context, target: f32) -> f32 {
        if self.shown_tile <= 0.0 {
            self.shown_tile = target;
        }
        let diff = target - self.shown_tile;
        if diff.abs() < 0.3 {
            self.shown_tile = target;
        } else {
            let dt = ctx.input(|i| i.unstable_dt).min(0.05);
            self.shown_tile += diff * (1.0 - (-dt * 7.0).exp());
            ctx.request_repaint();
        }
        self.shown_tile
    }

    /// While the size animates: the scroll offset that keeps one tile where it was on screen,
    /// so zooming does not lose orientation. That tile is the one closest to the pointer (or the
    /// one in the middle of the view when the pointer is elsewhere, as when dragging the slider).
    fn zoom_scroll(&mut self, ui: &Ui, cols: usize, tile_h: f32, animating: bool) -> Option<f32> {
        let (old_cols, old_w, old_h, rect) = self.last_layout?;
        if !animating {
            self.zoom_anchor = None;
            return None;
        }
        if self.shown.is_empty() {
            return None;
        }
        let top_of = |pos: usize, cols: usize, h: f32| (pos / cols) as f32 * (h + SPACING);
        if self.zoom_anchor.is_none() {
            let pointer = ui.input(|i| i.pointer.hover_pos()).filter(|p| rect.contains(*p));
            let p = pointer.unwrap_or(rect.center());
            let row = ((p.y - rect.top() + self.last_offset) / (old_h + SPACING)).floor().max(0.0) as usize;
            let col = (((p.x - rect.left()) / (old_w + SPACING)).floor().max(0.0) as usize).min(old_cols - 1);
            let pos = (row * old_cols + col).min(self.shown.len() - 1);
            self.zoom_anchor = Some((pos, top_of(pos, old_cols, old_h) + old_h / 2.0 - self.last_offset));
        }
        let (pos, y) = self.zoom_anchor?;
        Some((top_of(pos, cols, tile_h) + tile_h / 2.0 - y).max(0.0))
    }

    pub fn shown_count(&self) -> usize {
        self.shown.len()
    }

    pub fn select(&mut self, entry: Option<usize>) {
        self.selected = entry;
        self.marked = entry.into_iter().collect();
        self.anchor = entry;
        self.scroll_to_selected = entry.is_some();
    }

    /// The entries actions apply to: the multi-selection, or the focused entry.
    pub fn selection(&self) -> Vec<usize> {
        if self.marked.is_empty() { self.selected.into_iter().collect() } else { self.marked.iter().copied().collect() }
    }

    pub fn set_marks(&mut self, marks: HashMap<PathBuf, Marks>) {
        self.marks = marks;
    }

    pub fn marks_of(&self, path: &Path) -> Option<&Marks> {
        self.marks.get(path)
    }

    /// Copies wanted and done of the shown print list's files (empty for other views).
    pub fn set_list_counts(&mut self, counts: HashMap<PathBuf, (u32, u32)>) {
        self.list_counts = counts;
    }

    /// Cut and waiting to be pasted elsewhere.
    pub(super) fn is_cut(&self, e: &Entry) -> bool {
        self.cut.contains(&e.path)
    }

    pub fn list_counts_of(&self, path: &Path) -> Option<(u32, u32)> {
        self.list_counts.get(path).copied()
    }

    pub fn set_duplicates(&mut self, duplicates: HashMap<PathBuf, usize>) {
        self.duplicates = duplicates;
    }

    pub fn is_marked(&self, entry: usize) -> bool {
        self.marked.contains(&entry) || self.selected == Some(entry)
    }

    /// A click on an entry: Shift extends the selection from the anchor, Ctrl toggles.
    pub fn click(&mut self, entry: usize, modifiers: egui::Modifiers) {
        if modifiers.shift
            && let Some(anchor) = self.anchor
            && let (Some(a), Some(b)) =
                (self.shown.iter().position(|&i| i == anchor), self.shown.iter().position(|&i| i == entry))
        {
            self.marked = self.shown[a.min(b)..=a.max(b)].iter().copied().collect();
            self.selected = Some(entry);
        } else if modifiers.command {
            if self.marked.is_empty() {
                self.marked.extend(self.selected);
            }
            if !self.marked.insert(entry) {
                self.marked.remove(&entry);
            }
            self.selected = Some(entry);
            self.anchor = Some(entry);
        } else {
            self.select(Some(entry));
            self.scroll_to_selected = false;
        }
    }

    /// Marks every shown entry (Ctrl+A).
    pub fn select_all(&mut self) {
        self.marked = self.shown.iter().copied().collect();
    }

    /// The selection again after the entries were rebuilt: `marked` by their new indices,
    /// `focus` the focused one (or the last marked one when it is gone).
    pub fn restore(&mut self, focus: Option<usize>, marked: Vec<usize>) {
        self.marked = marked.into_iter().filter(|i| self.shown.contains(i)).collect();
        self.selected = focus.filter(|i| self.shown.contains(i)).or_else(|| self.marked.iter().next_back().copied());
        self.anchor = self.selected;
    }

    pub fn thumb(&self, entry: usize) -> Option<&Thumb> {
        self.keys.get(entry)?.as_ref().and_then(|k| self.thumbs.get(k))
    }

    /// Takes one finished thumbnail from the service (foreground results carry a picture).
    pub fn accept(&mut self, ctx: &egui::Context, result: &ThumbResult) {
        match result {
            ThumbResult::Ready { job, image: Some(image), meta } => {
                if let Some(slot) = self.thumbs.get_mut(&job.key) {
                    *slot =
                        Thumb::Ready(ctx.load_texture(job.key.as_str(), image.clone(), TEXTURE_OPTIONS), meta.clone());
                }
            }
            ThumbResult::Ready { image: None, .. } => {}
            ThumbResult::Failed { job, error, .. } => {
                if let Some(slot) = self.thumbs.get_mut(&job.key) {
                    *slot = Thumb::Failed(error.clone());
                }
            }
        }
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        entries: &[Entry],
        tile: f32,
        service: &ThumbService,
        menu: &MenuContext,
    ) -> GalleryOutput {
        let avail = ui.available_width();
        // Where the tiles end up: whole columns, stretched a little so every row ends flush on the right.
        let target_cols = (((avail + SPACING) / (tile + SPACING)).floor() as usize).max(1);
        let target_w = ((avail + SPACING) / target_cols as f32 - SPACING).max(tile.min(avail));
        // The drawn width glides there; in between the columns follow the width, so the tiles
        // grow continuously (the right edge is ragged until they arrive).
        let tile_w = self.animate_tile(ui.ctx(), target_w);
        let settled = tile_w == target_w;
        let cols =
            if settled { target_cols } else { (((avail + SPACING) / (tile_w + SPACING)).floor() as usize).max(1) };
        let tile_h = tile_height(ui.ctx(), tile_w, self.layout.name_lines, self.show_folders);
        let rows = self.shown.len().div_ceil(cols);
        let zoom_offset = self.zoom_scroll(ui, cols, tile_h, !settled);

        let mut action = self.keyboard(ui, cols);
        // Right-clicking the empty part of the gallery: paste into the folder shown. Registered
        // before the tiles, which therefore win where they are.
        if menu.can_paste {
            let background =
                ui.interact(ui.available_rect_before_wrap(), ui.scope_id().with("gallery_bg"), Sense::click());
            super::menus::context(&background, |ui| {
                if super::menus::item(ui, "paste", &t!("menu.paste_files")) {
                    action = Some(Action::PasteFiles(None));
                }
            });
        }

        // (Mouse drags do not scroll by default, so they stay free for turning previews.)
        let wheel_scrolls = !self.tile_dragged;
        let wheel = ui.input(|i| i.smooth_scroll_delta.y);
        let mut area = ScrollArea::vertical()
            .auto_shrink(false)
            .scroll_source(egui::scroll_area::ScrollSource { mouse_wheel: wheel_scrolls, ..Default::default() });
        if std::mem::take(&mut self.scroll_to_selected)
            && let Some(pos) = self.selected.and_then(|s| self.shown.iter().position(|&i| i == s))
        {
            let row_top = (pos / cols) as f32 * (tile_h + SPACING);
            let row_bottom = row_top + tile_h;
            if row_top < self.last_offset {
                area = area.vertical_scroll_offset(row_top);
            } else if row_bottom > self.last_offset + self.last_viewport_h {
                area = area.vertical_scroll_offset(row_bottom - self.last_viewport_h);
            }
        }

        if let Some(offset) = zoom_offset {
            area = area.vertical_scroll_offset(offset);
        }

        ui.spacing_mut().item_spacing = vec2(SPACING, SPACING);
        let mut visible = HashSet::new();
        let mut hovered = None;
        let mut tile_dragged = false;
        let output = area.show_rows(ui, tile_h, rows, |ui, row_range| {
            for row in row_range {
                let row_entries: Vec<usize> = self.shown.iter().skip(row * cols).take(cols).copied().collect();
                ui.horizontal(|ui| {
                    for entry in row_entries {
                        visible.extend(self.keys.get(entry).cloned().flatten());
                        visible.extend(self.mosaics.get(&entry).into_iter().flatten().cloned());
                        let response = if self.is_cut(&entries[entry]) {
                            ui.scope(|ui| {
                                ui.multiply_opacity(0.45);
                                self.tile(ui, &entries[entry], entry, tile_w, tile_h)
                            })
                            .inner
                        } else {
                            self.tile(ui, &entries[entry], entry, tile_w, tile_h)
                        };
                        if response.clicked() {
                            let modifiers = ui.input(|i| i.modifiers);
                            self.click(entry, modifiers);
                        }
                        if response.secondary_clicked() && !self.is_marked(entry) {
                            self.select(Some(entry));
                            self.scroll_to_selected = false;
                        }
                        if response.double_clicked() {
                            action = Some(Action::Open(entry));
                        }
                        entry_menu(&response, entry, &entries[entry], self.show_folders, menu, &mut action);
                        let e = &entries[entry];
                        // Held button counts too: press-and-scroll without moving should zoom as well.
                        let held = response.dragged() || response.is_pointer_button_down_on();
                        tile_dragged |= held;
                        if (response.hovered() || held) && crate::meshes::turntable(e.kind) {
                            let selected = self.is_marked(entry);
                            let drag = if response.dragged_by(egui::PointerButton::Primary) {
                                response.drag_delta()
                            } else {
                                egui::Vec2::ZERO
                            };
                            hovered = Some(HoveredTile {
                                path: e.path.clone(),
                                kind: e.kind,
                                image_rect: image_rect(response.rect),
                                // Opaque, or the still thumbnail would show through the
                                // selection's translucent tint.
                                background: over(
                                    tile_background(ui.visuals(), selected, true),
                                    ui.visuals().panel_fill,
                                ),
                                drag,
                                dragging: held,
                                wheel,
                            });
                        }
                    }
                });
            }
        });
        if let Some(wait) = self.next_cycle.take() {
            ui.ctx().request_repaint_after(std::time::Duration::from_secs_f32(wait.max(0.016)));
        }
        self.tile_dragged = tile_dragged;
        self.last_offset = output.state.clamped_offset().y;
        self.last_viewport_h = output.inner_rect.height();
        self.last_layout = Some((cols, tile_w, tile_h, output.inner_rect));

        if visible != self.visible {
            service.set_visible(|k| visible.contains(k));
            self.visible = visible;
        }
        GalleryOutput { action, hovered, viewport: output.inner_rect }
    }

    fn keyboard(&mut self, ui: &Ui, cols: usize) -> Option<Action> {
        if ui.ctx().egui_wants_keyboard_input() {
            return None;
        }
        // Ctrl+V arrives as a paste event; an empty folder takes files too.
        if ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Paste(_)))) {
            return Some(Action::PasteFiles(None));
        }
        if self.shown.is_empty() {
            return None;
        }
        let pos = self.selected.and_then(|s| self.shown.iter().position(|&i| i == s));
        let last = self.shown.len() - 1;
        let target = ui.input(|i| {
            let p = pos?;
            if i.key_pressed(Key::ArrowRight) {
                Some((p + 1).min(last))
            } else if i.key_pressed(Key::ArrowLeft) {
                Some(p.saturating_sub(1))
            } else if i.key_pressed(Key::ArrowDown) {
                Some((p + cols).min(last))
            } else if i.key_pressed(Key::ArrowUp) {
                Some(p.saturating_sub(cols))
            } else if i.key_pressed(Key::Home) {
                Some(0)
            } else if i.key_pressed(Key::End) {
                Some(last)
            } else {
                None
            }
        });
        let any_arrow = ui.input(|i| {
            [Key::ArrowRight, Key::ArrowLeft, Key::ArrowDown, Key::ArrowUp, Key::Home, Key::End]
                .iter()
                .any(|k| i.key_pressed(*k))
        });
        if let Some(t) = target.or_else(|| (any_arrow && pos.is_none()).then_some(0)) {
            self.select(Some(self.shown[t]));
        }
        if ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, Key::A)) {
            self.select_all();
        }
        // Ctrl+C and Ctrl+X arrive as copy and cut events, not as key presses.
        if self.selected.is_some() && ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Copy))) {
            return Some(Action::CopyFiles);
        }
        if self.selected.is_some() && ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Cut))) {
            return Some(Action::CutFiles);
        }
        if ui.input(|i| i.key_pressed(Key::Enter)) {
            return self.selected.map(Action::Open);
        }
        None
    }

    /// The four cells of a folder tile. With more pictures than cells (and cycling on) every
    /// cell, staggered, fades into the next picture now and then.
    fn cycled(&self, ctx: &egui::Context, index: usize, ready: &[icons::Preview]) -> Vec<icons::MosaicCell> {
        const PERIOD: f32 = 5.0; // seconds a picture stays
        const FADE: f32 = 1.2; // seconds the fade takes
        const STAGGER: f32 = 0.9; // seconds between neighbouring cells
        if !self.cycle_previews || ready.len() <= 4 {
            return ready.iter().take(4).map(|&p| (p, None)).collect();
        }
        let n = ready.len();
        // Folders do not change in lockstep.
        let t = ctx.input(|i| i.time) as f32 + (index % 7) as f32 * 1.3;
        let mut wake = f32::MAX;
        let cells = (0..4)
            .map(|i| {
                let local = (t - i as f32 * STAGGER) / PERIOD;
                let step = local.floor().max(0.0) as usize;
                let frac = local - local.floor();
                let fade_from = 1.0 - FADE / PERIOD;
                let now = ready[(step * 4 + i) % n];
                if frac < fade_from {
                    wake = wake.min((fade_from - frac) * PERIOD);
                    (now, None)
                } else {
                    wake = wake.min(0.033);
                    let x = ((frac - fade_from) / (1.0 - fade_from)).clamp(0.0, 1.0);
                    let smooth = x * x * (3.0 - 2.0 * x);
                    (now, Some((ready[((step + 1) * 4 + i) % n], smooth)))
                }
            })
            .collect();
        self.next_cycle.set(Some(self.next_cycle.get().map_or(wake, |w| w.min(wake))));
        cells
    }

    fn tile(&self, ui: &mut Ui, entry: &Entry, index: usize, w: f32, h: f32) -> egui::Response {
        // Dragging on a model tile turns the hover preview by hand.
        let (rect, response) = ui.allocate_exact_size(vec2(w, h), Sense::click_and_drag());
        if !ui.is_rect_visible(rect) {
            return response;
        }
        let visuals = ui.visuals();
        let selected = self.is_marked(index);
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 6.0, tile_background(visuals, selected, response.hovered()));
        if selected && let Some(frame) = selection_frame(visuals) {
            painter.rect_stroke(rect, 6.0, frame, egui::StrokeKind::Inside);
        }

        let img = image_rect(rect);
        let ink = visuals.text_color();
        let paper = visuals.widgets.inactive.bg_fill;
        match (entry.kind, self.thumb(index)) {
            (Kind::Folder | Kind::Archive, _) if entry.is_dir() || self.mosaics.contains_key(&index) => {
                let ready: Vec<icons::Preview> = self
                    .mosaics
                    .get(&index)
                    .into_iter()
                    .flatten()
                    .filter_map(|k| match self.thumbs.get(k) {
                        Some(Thumb::Ready(t, _)) => Some((t.id(), t.size_vec2())),
                        _ => None,
                    })
                    .collect();
                let previews = self.cycled(ui.ctx(), index, &ready);
                let color = if entry.is_dir() { icons::folder_color() } else { icons::ARCHIVE_AMBER };
                if previews.is_empty() && entry.is_dir() {
                    icons::folder(&painter, img);
                } else if previews.is_empty() {
                    icons::file(&painter, img, &icons::extension_label(&entry.name), paper, ink);
                } else {
                    icons::folder_mosaic(&painter, img, &previews, visuals.extreme_bg_color, color);
                }
            }
            (_, Some(Thumb::Ready(texture, _))) => {
                let fit = fit_inside(texture.size_vec2(), img);
                painter.image(texture.id(), fit, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
            }
            (_, Some(Thumb::Pending)) => {
                icons::file(&painter, img, "", paper.linear_multiply(0.5), ink.linear_multiply(0.3));
                // One name for all tiles: a folder being read shows one animation, not a mix.
                let side = (w * 0.22).clamp(16.0, 36.0);
                let mark = Rect::from_center_size(img.center(), vec2(side, side));
                super::loading::paint_at(ui, mark, egui::Id::unique("tile-loading"));
            }
            (_, Some(Thumb::Failed(_))) => {
                icons::file(&painter, img, "⚠", paper, visuals.warn_fg_color);
            }
            (_, None) => icons::file(&painter, img, &icons::extension_label(&entry.name), paper, ink),
        }
        let marks = self.marks.get(&entry.path);
        let overlays = self.overlays(entry, index, marks);
        let look = tile_overlay::Look {
            layout: &self.layout,
            tag_dots: self.tag_dots,
            tag_count: self.tile_tag_count,
            tag_style: &self.tag_style,
        };
        tile_overlay::paint(&painter, img, &overlays, &look, visuals);

        // Archive members carry their inner path in `name`; show just the file name.
        let name = tile_name(listing::file_name(&entry.path), self.layout.name_extension || entry.is_dir());
        let name_bottom =
            paint_name(&painter, pos2(rect.center().x, img.bottom() + 4.0), w - 4.0, name, self.layout.name_lines, ink);
        let folder = entry.path.parent().map(listing::file_name).unwrap_or_default();
        if self.show_folders {
            let weak = visuals.weak_text_color();
            let mut job =
                LayoutJob::simple(format!("📁 {folder}"), FontId::proportional(LABEL_FONT - 1.5), weak, w - 4.0);
            job.wrap = name_wrap(w - 4.0, 1);
            job.halign = Align::Center;
            painter.galley(pos2(rect.center().x, name_bottom + 1.0), painter.layout_job(job), weak);
        }

        response.on_hover_text_at_pointer(self.tooltip(entry, index))
    }

    /// The marks a tile has to show over its picture.
    fn overlays<'a>(&self, entry: &Entry, index: usize, marks: Option<&'a Marks>) -> tile_overlay::Overlays<'a> {
        let thumb = self.thumb(index);
        let labelled = entry.kind.is_model() || matches!(entry.kind, Kind::Gcode | Kind::Text);
        let label = icons::extension_label(&entry.name);
        let file_type = (!label.is_empty()
            && (labelled || (entry.kind == Kind::Archive && self.mosaics.contains_key(&index))))
        .then_some(label);
        let mut filaments = match thumb {
            Some(Thumb::Ready(_, meta)) if entry.kind.is_model() => meta.filaments.clone(),
            _ => Vec::new(),
        };
        // Two slots with the same colour look like one filament on a tile.
        let mut seen = HashSet::new();
        filaments.retain(|c| seen.insert(*c));
        let check = match self.bed_fit(entry, index) {
            Some((Fit::Rotated(angle), _)) => Some(Check::Rotated(format!("{}°", super::details::angle(angle)))),
            Some((Fit::TooBig(_), _)) => Some(Check::TooBig),
            _ if self.other_printer(index).is_some() => Some(Check::OtherPrinter),
            _ => {
                let (problems, flagged) = self.check_problems(entry, index);
                (flagged || !problems.is_empty()).then_some(Check::Problem)
            }
        };
        let print = match (self.list_counts.get(&entry.path), marks) {
            (Some(&(wanted, done)), _) => Some(PrintMark::List { done, wanted }),
            (None, Some(m)) if m.last_failed => Some(PrintMark::Failed),
            (None, Some(m)) if m.printed > 0 => Some(PrintMark::Printed(m.printed)),
            _ => None,
        };
        tile_overlay::Overlays {
            file_type,
            filaments,
            duplicates: self.duplicates.get(&entry.path).copied(),
            tags: marks.map_or(&[], |m| m.tags.as_slice()),
            check,
            favorite: marks.is_some_and(|m| m.favorite),
            print,
        }
    }

    /// Name, folder and whatever the badges of a tile (or the cells of a row) stand for.
    fn tooltip(&self, entry: &Entry, index: usize) -> String {
        let mut tooltip = listing::file_name(&entry.path);
        if let Some(parent) = entry.path.parent() {
            tooltip += &format!("\n{}", parent.display());
        }
        if let Some(n) = self.duplicates.get(&entry.path) {
            tooltip += &format!("\n{}", t!("gallery.duplicate_hint", count = n));
        }
        if let Some(marks) = self.marks.get(&entry.path).filter(|m| !m.tags.is_empty()) {
            tooltip += &format!("\n🏷 {}", marks.tags.join(", "));
        }
        let (problems, flagged) = self.check_problems(entry, index);
        for p in &problems {
            tooltip += &format!("\n⚠ {}", super::details::problem_text(p));
        }
        if flagged && problems.is_empty() {
            tooltip += &format!("\n⚠ {}", t!("checks.tile_hint"));
        }
        if let Some((fit @ (Fit::Rotated(_) | Fit::TooBig(_)), printer)) = self.bed_fit(entry, index) {
            tooltip += &format!("\n{}", super::details::fit_text(fit, &printer.name));
        }
        if let Some(printer) = self.other_printer(index) {
            tooltip += &format!("\n⚠ {}", t!("gcode.other_printer", printer = printer, bed = self.printer_names()));
        }
        if let Some(Thumb::Failed(error)) = self.thumb(index) {
            tooltip += &format!("\n⚠ {error}");
        }
        tooltip
    }

    /// How a model tile's size (known once its thumbnail facts are in) fits the printers: the
    /// best of them ([`printer::best_fit`]).
    fn bed_fit(&self, entry: &Entry, index: usize) -> Option<(Fit, &Printer)> {
        if !entry.kind.is_model() {
            return None;
        }
        match self.thumb(index)? {
            Thumb::Ready(_, meta) => printer::best_fit(meta.size_mm?, &self.printers),
            _ => None,
        }
    }

    /// What the printability check says about a model tile: the problems known from its
    /// thumbnail (the check made with it, its size), and whether the library flagged its content.
    /// Fitting the printers is the bed badge's business.
    pub fn check_problems(&self, entry: &Entry, index: usize) -> (Vec<Problem>, bool) {
        let flagged = self.marks.get(&entry.path).is_some_and(|m| m.problem);
        if !entry.kind.is_model() {
            return (Vec::new(), false);
        }
        let Some(Thumb::Ready(_, meta)) = self.thumb(index) else { return (Vec::new(), flagged) };
        let problems = checks::problems(entry.kind, meta.size_mm, meta.checks.as_deref(), &[], config::model_units());
        (problems, flagged)
    }

    /// The printer a G-code file was sliced for, when it is none of the user's printers.
    fn other_printer(&self, index: usize) -> Option<&str> {
        let Thumb::Ready(_, meta) = self.thumb(index)? else { return None };
        let printer = meta.gcode.as_ref()?.printer.as_deref()?;
        (!self.printers.is_empty() && printer::printer_for_gcode(printer, &self.printers).is_none()).then_some(printer)
    }

    /// "Kobra S1, A1 mini"
    fn printer_names(&self) -> String {
        self.printers.iter().map(|p| p.name.as_str()).collect::<Vec<_>>().join(", ")
    }
}

/// The rows of a context menu. Clicked items end up in `action`; `section` draws a separator
/// before the next row only when something came before it, so a group that has nothing to offer
/// (no tags without a library, no AI) leaves no stray line behind.
struct MenuRows<'a> {
    action: &'a mut Option<Action>,
    rows_since_separator: bool,
}

impl MenuRows<'_> {
    /// A row with its icon (a name from the kit's icon set).
    fn item(&mut self, ui: &mut Ui, icon: &str, text: std::borrow::Cow<str>, act: Action) {
        if super::menus::item(ui, icon, &text) {
            *self.action = Some(act);
        }
        self.rows_since_separator = true;
    }

    /// A row that opens something with the program `program`: its own icon, or `icon`.
    fn program(&mut self, ui: &mut Ui, program: &str, icon: &str, text: std::borrow::Cow<str>, act: Action) {
        if super::menus::item_program(ui, program, icon, &text) {
            *self.action = Some(act);
        }
        self.rows_since_separator = true;
    }

    fn submenu(&mut self, ui: &mut Ui, icon: &str, text: std::borrow::Cow<str>, add: impl FnOnce(&mut Ui, &mut Self)) {
        super::menus::submenu(ui, icon, &text, |ui| add(ui, self));
        self.rows_since_separator = true;
    }

    fn section(&mut self, ui: &mut Ui) {
        if self.rows_since_separator {
            super::menus::separator(ui);
            self.rows_since_separator = false;
        }
    }
}

/// The context menu of a tile or list row (`entry`, which is `e`); what it offers depends on the
/// selection (`menu`). Clicked items end up in `action`. The rows come in groups: opening, tags
/// and lists, files, AI, trash; the rarer ways to open a file sit under "Open with".
pub(super) fn entry_menu(
    response: &egui::Response,
    entry: usize,
    e: &Entry,
    show_folders: bool,
    menu: &MenuContext,
    action: &mut Option<Action>,
) {
    let sliceable = meshgrove_core::formats::opens_in_slicer(&e.name);
    let model = e.kind.is_model();
    let printable = e.kind.is_printable();
    let viewable = crate::meshes::viewable(e.kind);
    // Stays open on clicks inside: "Add to list" has a name field.
    super::menus::context(response, |ui| {
        let mut rows = MenuRows { action, rows_since_separator: false };
        // In the inbox, ticking off comes first.
        if menu.inbox {
            rows.item(ui, "activate", t!("inbox.done_one"), Action::InboxDone);
            rows.section(ui);
        }
        // Opening: the usual ways on top, the rest under "Open with".
        rows.item(ui, "open", t!("menu.open"), Action::Open(entry));
        if viewable {
            rows.item(ui, "inspect", t!("menu.preview"), Action::Preview);
        }
        let slicer = if sliceable { menu.slicers.get(menu.default_slicer) } else { None };
        if let Some(slicer) = slicer {
            rows.program(ui, slicer, "explode", t!("menu.open_in_slicer", name = slicer), Action::OpenInSlicer);
        }
        let other_slicers: Vec<(usize, &String)> = if slicer.is_some() {
            menu.slicers.iter().enumerate().filter(|(i, _)| *i != menu.default_slicer).collect()
        } else {
            Vec::new()
        };
        let editors: &[(usize, String)] = if model { &menu.editors } else { &[] };
        if viewable || !editors.is_empty() || !other_slicers.is_empty() || !menu.plugin_openers.is_empty() {
            rows.submenu(ui, "play", t!("menu.open_with"), |ui, rows| {
                if viewable {
                    rows.item(ui, "open", t!("menu.default_app"), Action::OpenWithDefaultApp(entry));
                }
                for (index, editor) in editors {
                    rows.program(ui, editor, "edit", editor.into(), Action::OpenInEditor(*index));
                }
                for (i, other) in &other_slicers {
                    rows.program(ui, other, "explode", (*other).into(), Action::OpenInSlicerWith(*i));
                }
                for (id, label) in &menu.plugin_openers {
                    rows.item(ui, "settings_plug", label.into(), Action::OpenWithPlugin(id.clone()));
                }
            });
        }
        // Tags, favourites, the print log and lists.
        rows.section(ui);
        if menu.can_tag {
            rows.item(ui, "checkpoint", t!("menu.edit_tags"), Action::EditTags);
            if menu.can_place {
                rows.item(ui, "move", t!("menu.place_by_tag"), Action::PlaceByTag);
            }
            let star = if menu.favorite { t!("menu.unfavorite") } else { t!("menu.favorite") };
            rows.item(ui, "star", star, Action::ToggleFavorite);
            if printable {
                rows.item(ui, "activate", t!("menu.printed"), Action::Print(PrintResult::Printed));
                rows.item(ui, "status_error", t!("menu.failed"), Action::Print(PrintResult::Failed));
            }
            rows.submenu(ui, "list", t!("menu.add_to_list"), |ui, rows| {
                for (id, kind, name) in &menu.lists {
                    let icon = if *kind == ListKind::Print { "list" } else { "feature_group" };
                    rows.item(ui, icon, name.into(), Action::AddToList(*id));
                }
                if !menu.lists.is_empty() {
                    super::menus::separator(ui);
                }
                let mut name = ui.data_mut(|d| d.get_temp::<String>(new_list_id())).unwrap_or_default();
                super::menus::inset(ui, |ui| {
                    super::settings_kit::text_field(ui, &mut name, &t!("lists.name_hint"), 220.0);
                });
                let typed = name.trim().to_owned();
                ui.data_mut(|d| d.insert_temp(new_list_id(), name));
                if !typed.is_empty() {
                    rows.item(ui, "new", t!("lists.new_print_with"), Action::NewList(ListKind::Print, typed.clone()));
                    rows.item(ui, "new", t!("lists.new_collection_with"), Action::NewList(ListKind::Collection, typed));
                }
            });
            if let Some((id, name)) = &menu.current_list {
                rows.item(ui, "close", t!("menu.remove_from_list", list = name), Action::RemoveFromList(*id));
            }
        }
        // Files: the clipboard, the path, the folder on disk.
        rows.section(ui);
        rows.item(ui, "copy", t!("menu.copy_files"), Action::CopyFiles);
        if menu.can_cut {
            rows.item(ui, "cut", t!("menu.cut_files"), Action::CutFiles);
        }
        if menu.can_paste {
            // Into the folder under the pointer, otherwise into the one shown.
            let into = (e.kind == Kind::Folder).then_some(entry);
            rows.item(ui, "paste", t!("menu.paste_files"), Action::PasteFiles(into));
        }
        rows.item(ui, "text", t!("menu.copy_path"), Action::CopyPaths);
        rows.item(
            ui,
            "folder",
            t!("menu.show_in_file_manager", manager = crate::i18n::file_manager()),
            Action::ShowInFileManager,
        );
        if show_folders {
            rows.item(ui, "capture", t!("menu.show_in_folder"), Action::ShowInFolder(entry));
        }
        if menu.rescan {
            rows.item(ui, "compute", t!("menu.rescan"), Action::Rescan);
        }
        // Archives: unpacked beside themselves, the selection packed into a new ZIP or added
        // to one nearby. Only ZIP is written.
        rows.section(ui);
        if menu.can_unpack {
            rows.item(ui, "export", t!("menu.unpack"), Action::Unpack);
        }
        if menu.can_pack {
            rows.submenu(ui, "import", t!("menu.pack"), |ui, rows| {
                let mut name =
                    ui.data_mut(|d| d.get_temp::<String>(pack_name_id())).unwrap_or_else(|| menu.pack_name.clone());
                super::menus::inset(ui, |ui| {
                    super::settings_kit::text_field(ui, &mut name, &t!("menu.pack_name_hint"), 220.0);
                });
                let typed = name.trim().to_owned();
                ui.data_mut(|d| d.insert_temp(pack_name_id(), name));
                if !typed.is_empty() {
                    rows.item(ui, "import", t!("menu.pack_as", name = typed.clone()), Action::Pack(typed));
                }
            });
            if !menu.archives_nearby.is_empty() {
                rows.submenu(ui, "box", t!("menu.add_to_archive"), |ui, rows| {
                    for (path, name) in &menu.archives_nearby {
                        rows.item(ui, "box", name.into(), Action::AddToArchive(path.clone()));
                    }
                });
            }
        }
        // AI
        rows.section(ui);
        if menu.ai_chat {
            rows.item(ui, "assistant", t!("actions.menu_tags"), Action::SuggestTags);
            rows.item(ui, "agent_chat", t!("actions.menu_mention"), Action::MentionInChat);
        }
        if menu.ai_refs {
            rows.item(ui, "agent_link", t!("actions.menu_reference"), Action::CopyReference);
        }
        rows.section(ui);
        let blocked = menu.trash_blocked.as_deref();
        if super::menus::item_if(ui, "delete", &t!("menu.trash"), blocked.is_none(), blocked.unwrap_or_default(), true)
        {
            *rows.action = Some(Action::Trash);
        }
    });
    if matches!(action, Some(Action::NewList(..))) {
        response.ctx.data_mut(|d| d.remove::<String>(new_list_id()));
    }
    if matches!(action, Some(Action::Pack(..))) {
        response.ctx.data_mut(|d| d.remove::<String>(pack_name_id()));
    }
}

fn pack_name_id() -> egui::Id {
    egui::Id::unique("gallery-pack-name")
}

/// A frame around what is chosen, in themes whose highlight can hardly be told from the pane
/// behind it (the 1-bit themes, SolidCraft 95): none where the highlight shows by itself.
pub(super) fn selection_frame(visuals: &egui::Visuals) -> Option<egui::Stroke> {
    let tint = over(tile_background(visuals, true, false), visuals.panel_fill);
    let apart = |a: u8, b: u8| a.abs_diff(b);
    let (t, p) = (tint, visuals.panel_fill);
    let most = apart(t.r(), p.r()).max(apart(t.g(), p.g())).max(apart(t.b(), p.b()));
    (most < 16).then(|| egui::Stroke::new(2.0, solidcraft_ui_kit::primary_mark()))
}

fn tile_background(visuals: &egui::Visuals, selected: bool, hovered: bool) -> Color32 {
    if selected {
        visuals.selection.bg_fill.linear_multiply(0.55)
    } else if hovered {
        visuals.widgets.hovered.weak_bg_fill
    } else {
        Color32::TRANSPARENT
    }
}

/// Memory slot of the name typed for a new list in the context menu.
fn new_list_id() -> egui::Id {
    egui::Id::unique("gallery-new-list-name")
}

/// `top` painted over `bottom`, fully opaque (egui colours are premultiplied).
fn over(top: Color32, bottom: Color32) -> Color32 {
    let keep = 255 - u16::from(top.a());
    let mix = |t: u8, b: u8| (u16::from(t) + u16::from(b) * keep / 255).min(255) as u8;
    Color32::from_rgb(mix(top.r(), bottom.r()), mix(top.g(), bottom.g()), mix(top.b(), bottom.b()))
}

/// A tile's name, without its extension unless `extension`.
pub(super) fn tile_name(name: String, extension: bool) -> String {
    match name.rsplit_once('.') {
        Some((stem, _)) if !extension && !stem.is_empty() => stem.to_owned(),
        _ => name,
    }
}

/// Wrapping of the text below a tile: `rows` lines, the last one cut with "…".
fn name_wrap(max_width: f32, rows: usize) -> TextWrapping {
    TextWrapping { max_width, max_rows: rows, break_anywhere: true, overflow_character: Some('…') }
}

/// Height of a tile `width` wide: the picture and `name_lines` of name, plus the folder line.
pub(super) fn tile_height(ctx: &egui::Context, width: f32, name_lines: u8, folders: bool) -> f32 {
    let rows_of_text = f32::from(name_lines) + if folders { 1.0 } else { 0.0 };
    let label_h = rows_of_text * ctx.fonts_mut(|f| f.row_height(&FontId::proportional(LABEL_FONT))) + 4.0;
    width + label_h + PAD
}

/// Paints a tile's name in up to `lines` lines centred below `top`; returns where it ends.
pub(super) fn paint_name(
    painter: &egui::Painter,
    top: egui::Pos2,
    width: f32,
    name: String,
    lines: u8,
    ink: Color32,
) -> f32 {
    if lines == 0 {
        return top.y;
    }
    let mut job = LayoutJob::simple(name, FontId::proportional(LABEL_FONT), ink, width);
    job.wrap = name_wrap(width, usize::from(lines));
    job.halign = Align::Center;
    let galley = painter.layout_job(job);
    let bottom = top.y + galley.size().y;
    painter.galley(top, galley, ink);
    bottom
}

/// The square thumbnail area at the top of a tile.
pub(super) fn image_rect(tile: Rect) -> Rect {
    let side = tile.width() - 2.0 * PAD;
    Rect::from_min_size(tile.min + vec2(PAD, PAD), vec2(side, side))
}

/// Indices of the entries to show, in display order: matching the filter text (case-insensitive)
/// and the model-only switch, folders first, then sorted. Folders stay visible with "only models"
/// so you can still navigate.
fn arranged(
    entries: &[Entry],
    a: &Arrange,
    marks: &HashMap<PathBuf, Marks>,
    list_counts: &HashMap<PathBuf, (u32, u32)>,
) -> Vec<usize> {
    let needle = a.filter.trim().to_lowercase();
    // Folders stay, as with "models only", so one can still navigate.
    let printed = |e: &Entry| marks.get(&e.path).is_some_and(|m| m.printed > 0);
    let failed = |e: &Entry| marks.get(&e.path).is_some_and(|m| m.last_failed);
    let by_print = |e: &Entry| match a.print {
        PrintFilter::All => true,
        PrintFilter::Unprinted => e.is_dir() || (e.kind.is_printable() && !printed(e)),
        PrintFilter::Printed => e.is_dir() || printed(e),
        PrintFilter::Failed => e.is_dir() || failed(e),
    };
    let mut shown: Vec<usize> = (0..entries.len())
        .filter(|&i| {
            let e = &entries[i];
            (!a.only_models || e.is_dir() || e.kind.is_printable())
                && (needle.is_empty() || e.name.to_lowercase().contains(&needle))
                && by_print(e)
        })
        .collect();
    if a.keep_order {
        return shown;
    }
    shown.sort_by(|&x, &y| {
        let (ex, ey) = (&entries[x], &entries[y]);
        let by_name = || listing::natural_cmp(&ex.name, &ey.name);
        let order = match a.sort {
            SortKey::Name => by_name(),
            SortKey::Modified => ex.modified.cmp(&ey.modified).then_with(by_name),
            SortKey::Size => ex.size.cmp(&ey.size).then_with(by_name),
            SortKey::Type => icons::extension_label(&ex.name).cmp(&icons::extension_label(&ey.name)).then_with(by_name),
        };
        let order = if a.descending { order.reverse() } else { order };
        // Folders stay on top whatever the direction, then (if wanted) the files Meshgrove shows;
        // on a print list, finished entries sink.
        let finished = |e: &Entry| list_counts.get(&e.path).is_some_and(|&(wanted, done)| done >= wanted);
        let unsupported = |e: &Entry| a.supported_first && e.kind == Kind::Other;
        ey.is_dir()
            .cmp(&ex.is_dir())
            .then(unsupported(ex).cmp(&unsupported(ey)))
            .then(finished(ex).cmp(&finished(ey)))
            .then(order)
            .then(Ordering::Equal)
    });
    shown
}

/// Largest rect with the image's aspect ratio that fits centred in `area`.
pub(super) fn fit_inside(size: egui::Vec2, area: Rect) -> Rect {
    let scale = (area.width() / size.x).min(area.height() / size.y);
    Rect::from_center_size(area.center(), size * scale)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, SystemTime};

    fn entry(name: &str, kind: Kind, size: u64, age: u64) -> Entry {
        Entry {
            name: name.into(),
            path: name.into(),
            kind,
            size,
            modified: Some(SystemTime::UNIX_EPOCH + Duration::from_secs(1000 - age)),
        }
    }

    fn arrange(filter: &str, only_models: bool, sort: SortKey, descending: bool) -> Arrange {
        Arrange {
            filter: filter.into(),
            only_models,
            sort,
            descending,
            print: PrintFilter::All,
            keep_order: false,
            supported_first: false,
        }
    }

    fn entries() -> [Entry; 5] {
        [
            entry("dragon_photo.jpg", Kind::Image, 50, 1),
            entry("Dragon.stl", Kind::Stl, 900, 30),
            entry("bases", Kind::Folder, 0, 99),
            entry("plate.3mf", Kind::ThreeMf, 10, 5),
            entry("arms", Kind::Folder, 0, 1),
        ]
    }

    #[test]
    fn filter_by_text_and_model_switch() {
        let e = entries();
        assert_eq!(
            arranged(&e, &arrange("", false, SortKey::Name, false), &HashMap::new(), &HashMap::new()),
            [4, 2, 1, 0, 3]
        );
        assert_eq!(
            arranged(&e, &arrange("DRAGON", false, SortKey::Name, false), &HashMap::new(), &HashMap::new()),
            [1, 0]
        );
        assert_eq!(
            arranged(&e, &arrange("", true, SortKey::Name, false), &HashMap::new(), &HashMap::new()),
            [4, 2, 1, 3]
        );
        assert_eq!(
            arranged(&e, &arrange(" dragon ", true, SortKey::Name, false), &HashMap::new(), &HashMap::new()),
            [1]
        );
    }

    #[test]
    fn supported_files_come_before_the_others() {
        let mut e = entries().to_vec();
        e.push(entry("aa_setup.exe", Kind::Other, 5000, 2));
        e.push(entry("zz_notes.svg", Kind::Other, 1, 3));
        let order = |sort, descending, supported_first| {
            let a = Arrange { supported_first, ..arrange("", false, sort, descending) };
            arranged(&e, &a, &HashMap::new(), &HashMap::new())
        };
        assert_eq!(order(SortKey::Name, false, false), [4, 2, 5, 1, 0, 3, 6]);
        assert_eq!(order(SortKey::Name, false, true), [4, 2, 1, 0, 3, 5, 6]);
        // Whatever the sorting and its direction: folders, then the shown files, then the rest.
        assert_eq!(order(SortKey::Size, true, true), [2, 4, 1, 0, 3, 5, 6]);
    }

    #[test]
    fn print_filter_and_finished_list_entries() {
        let e = entries();
        let mut marks = HashMap::new();
        marks.insert(PathBuf::from("Dragon.stl"), Marks { printed: 2, ..Default::default() });
        marks.insert(PathBuf::from("plate.3mf"), Marks { last_failed: true, ..Default::default() });
        let by = |print| Arrange { print, ..arrange("", false, SortKey::Name, false) };
        let none = HashMap::new();
        assert_eq!(arranged(&e, &by(PrintFilter::Printed), &marks, &none), [4, 2, 1], "folders stay");
        assert_eq!(arranged(&e, &by(PrintFilter::Unprinted), &marks, &none), [4, 2, 3], "models only, failed counts");
        assert_eq!(arranged(&e, &by(PrintFilter::Failed), &marks, &none), [4, 2, 3]);
        // On a print list the finished Dragon sinks below the plate still to print.
        let mut counts = HashMap::new();
        counts.insert(PathBuf::from("Dragon.stl"), (2, 2));
        counts.insert(PathBuf::from("plate.3mf"), (3, 1));
        let shown = arranged(&e, &arrange("", true, SortKey::Name, false), &HashMap::new(), &counts);
        assert_eq!(shown, [4, 2, 3, 1]);
    }

    #[test]
    fn sorting_keeps_folders_first() {
        let e = entries();
        assert_eq!(
            arranged(&e, &arrange("", false, SortKey::Size, false), &HashMap::new(), &HashMap::new()),
            [4, 2, 3, 0, 1]
        );
        assert_eq!(
            arranged(&e, &arrange("", false, SortKey::Size, true), &HashMap::new(), &HashMap::new()),
            [2, 4, 1, 0, 3]
        );
        assert_eq!(
            arranged(&e, &arrange("", false, SortKey::Modified, true), &HashMap::new(), &HashMap::new()),
            [4, 2, 0, 3, 1],
            "newest first"
        );
        assert_eq!(
            arranged(&e, &arrange("", false, SortKey::Type, false), &HashMap::new(), &HashMap::new()),
            [4, 2, 3, 0, 1]
        );
    }

    #[test]
    fn fit_keeps_aspect_ratio() {
        let r = fit_inside(egui::vec2(400.0, 200.0), Rect::from_min_size(pos2(0.0, 0.0), egui::vec2(100.0, 100.0)));
        assert_eq!(r, Rect::from_min_max(pos2(0.0, 25.0), pos2(100.0, 75.0)));
    }

    #[test]
    fn selection_cover_is_opaque() {
        let panel = Color32::from_gray(27);
        let tint = Color32::from_rgb(0, 92, 128).linear_multiply(0.55);
        let cover = over(tint, panel);
        assert_eq!(cover.a(), 255, "the still thumbnail must not show through");
        assert_eq!(over(Color32::TRANSPARENT, panel), panel);
        assert_eq!(over(Color32::from_rgb(1, 2, 3), panel), Color32::from_rgb(1, 2, 3));
        assert!(cover.b() > panel.b() && cover.r() < panel.r() + 1);
    }
}
