use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::Context as _;
use crossbeam_channel::{Receiver, Sender, bounded, unbounded};
use egui::{Button, Key, KeyboardShortcut, Modifiers, RichText, Ui};
use meshgrove_core::cache::{ThumbCache, ThumbMeta};
use meshgrove_core::changes::ChangeInfo;
use meshgrove_core::checks::MeshChecks;
use meshgrove_core::config::{
    Config, DisplayUnits, DoubleClick, DuplicatesKeep, GalleryView, ImportAtStart, ModelUnits, PrintFilter, SortKey,
    TILE_SIZE, TileTags, ViewerOptions,
};
use meshgrove_core::db::Library;
use meshgrove_core::listing::{self, Entry};
use meshgrove_core::lists::{ListInfo, ListKind, PrintResult, PrintStatus};
use meshgrove_core::printer::Printer;
use meshgrove_core::{Kind, archive, archives, copies, query};
use meshgrove_render::Renderer;

use crate::actions;
use crate::checker::{Checker, ShownChecks};
use crate::folder_scan::FolderScanner;
use crate::i18n;
use crate::library::{Applied, LibEvent, LibraryService, ListOp, Transfer};
use crate::meshes::{self, MeshState, MeshStore};
use crate::nav::{Listing, Navigator};
use crate::print_export;
use crate::proposals::ProposalWatcher;
use crate::startup::{self, Programs};
use crate::text_preview::TextPreview;
use crate::thumbs::{ThumbResult, ThumbService};
use crate::ui::details::{
    self, DetailsContext, DetailsOutput, ListsOfSelection, ModelStatus, NoteEditor, PrintInfo, TagEditor,
};
use crate::ui::duplicates::{self, ArchiveInfo, DupAction, GroupInfo, TwinInfo};
use crate::ui::gallery::{Action, Arrange, Gallery, ListSettings, MenuContext};
use crate::ui::import::{self as import_view, ImportGroupInfo};
use crate::ui::inbox::{self as inbox_view, InboxGroupInfo};
use crate::ui::layout::{Layout, Pane};
use crate::ui::model_window::{self, ModelWindow, WindowAction, WindowContext};
use crate::ui::review::{self as review_view, ReviewBatch};
use crate::ui::settings::{AppInfo, SettingsChange, SettingsDialog};
use crate::ui::sidebar::{LibraryInfo, ListExport, Sidebar, SidebarAction};
use crate::ui::tags::{Group, TagStyle};
use crate::ui::turntable::Turntable;
use crate::ui::viewer::SpaceInput;
use crate::ui::viewer::{MeshSource, ModelViewer};
use crate::ui::{EditorList, SlicerList};
use egui_tiles::Tree;

/// Wait this long after the selection settles before loading a model into the viewer,
/// so arrowing through a folder of 200 MB miniatures doesn't load every one of them.
const VIEWER_DEBOUNCE: Duration = Duration::from_millis(250);
const SEARCH_DEBOUNCE: Duration = Duration::from_millis(150);
/// A note is saved this long after the last keystroke.
const NOTE_DEBOUNCE: Duration = Duration::from_millis(800);
const MAX_RESULTS: usize = 5000;
/// Texture uploads per frame; more would stutter when a whole folder comes out of the cache at once.
const UPLOADS_PER_FRAME: usize = 24;
/// New files are counted for the inbox this long after their facts came in (batched).
const INBOX_RECOUNT: Duration = Duration::from_secs(2);

/// Files that were (to be) moved to the trash, and how it went.
type TrashResult = (Vec<PathBuf>, Result<(), String>);

/// Files go to the trash a few at a time, so the views can show how far it got.
const TRASH_CHUNK: usize = 8;

/// A cleanup on its way: the files in the order they go to the trash, and how many are through.
struct TrashRun {
    rx: Receiver<TrashResult>,
    done: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    order: HashMap<PathBuf, usize>,
}

/// What the gallery shows.
enum View {
    /// The current folder, as listed by the navigator.
    Folder,
    /// Library search results.
    Search(Vec<Entry>),
    /// Every file below `root` ("include subfolders"); `None` while the folders are walked.
    Flatten { root: PathBuf, entries: Option<Vec<Entry>> },
    /// Groups of duplicate models from the library index; `ignored`: how many the user keeps
    /// as they are (listed too only on request).
    Duplicates {
        entries: Vec<Entry>,
        groups: Vec<GroupInfo>,
        ignored: usize,
        archives: Vec<ArchiveInfo>,
        twins: Vec<TwinInfo>,
    },
    /// The files of a list (favourites, print list, collection).
    List { id: i64, entries: Vec<Entry> },
    /// New files waiting to be sorted, by the drop they came with.
    Inbox { entries: Vec<Entry>, groups: Vec<InboxGroupInfo> },
    /// What the import folders hold, to bring into the library.
    Import { entries: Vec<Entry>, groups: Vec<ImportGroupInfo> },
    /// AI suggestions waiting for the user (the files they are about as entries).
    Review { entries: Vec<Entry>, batches: Vec<ReviewBatch> },
    /// Accepted changes, to undo or redo.
    History { changes: Vec<ChangeInfo> },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    Folder,
    Library,
}

mod agent;
mod ai_actions;
mod chat;
mod checks;
mod import;
mod inbox;
#[cfg(feature = "plugins")]
mod plugins;
mod review;

pub use agent::{ModelList, endpoint_choices};

/// Which switch to inches the question is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PendingUnits {
    /// How STL, OBJ and PLY coordinates are read.
    Files,
    /// The unit sizes are shown in.
    Display,
}

pub struct App {
    config: Config,
    config_error: Option<String>,
    nav: Navigator,
    view: View,
    sidebar: Sidebar,
    gallery: Gallery,
    thumbs: ThumbService,
    library: LibraryService,
    db_path: PathBuf,
    /// Read connection to the index (search, folder mosaics); the service owns the writer.
    /// Opened after the first scan has created the index.
    index: Option<Library>,
    /// The first scan is through and the index could still not be opened: it is not coming.
    index_missing: bool,
    renderer: Renderer,
    viewer: ModelViewer,
    /// The selected readme or note, or the selected folder's readme.
    text: TextPreview,
    /// Models opened in windows of their own.
    model_windows: Vec<ModelWindow>,
    /// The large preview over the window (Space).
    preview_open: bool,
    /// The 3D mouse reader, and what it reported at the start of this frame.
    spacemouse: crate::spacemouse::SpaceMouse,
    mouse_state: crate::spacemouse::Snapshot,
    /// What the 3D mouse did this frame, for the windows that follow it.
    space: Option<SpaceInput>,
    preview_viewer: ModelViewer,
    /// Models found inside folders on disk, for the folder tiles (when enabled in the settings).
    folder_scan: FolderScanner,
    scan_pending: bool,
    scan_refreshed: Instant,
    model: ModelStatus,
    meshes: MeshStore,
    turntable: Turntable,
    /// Plate preview textures of the model in the viewer.
    plates: Option<(PathBuf, Vec<(usize, egui::TextureHandle)>)>,
    selection_changed: Instant,
    /// Build plate shown in the viewer for multi-plate projects (`None` = default plate).
    viewer_plate: Option<usize>,
    last_selected: Option<usize>,
    search: String,
    scope: Scope,
    /// The scope before a tag in the sidebar switched to searching the library; it comes back
    /// when that search ends.
    scope_before_tags: Option<Scope>,
    search_changed: Option<Instant>,
    focus_search: bool,
    flatten: bool,
    flatten_rx: Option<Receiver<(PathBuf, Vec<Entry>)>>,
    select_after_load: Option<PathBuf>,
    gpu_name: String,
    rate: RateMeter,
    screenshot: Option<crate::screenshot::ScreenshotHook>,
    /// Adds Meshgrove to the AI assistants on this computer while AI is on.
    ai_connect: crate::assist::connect::AiConnect,
    /// Looks for a newer release (once the user said yes) and puts it in place.
    updater: crate::update::Updater,
    /// The slicers models can be sent to and the mesh editors and CAD programs for "open in …",
    /// with the default one of each.
    programs: Programs,
    /// Context-menu facts for `menu_for` (recomputed when the selection changes).
    menu: MenuContext,
    menu_for: Vec<PathBuf>,
    /// Files cut (Ctrl+X): the next paste moves them.
    cut: Vec<PathBuf>,
    selection_tags: Vec<(String, usize)>,
    all_tags: Vec<(String, usize)>,
    tags_dirty: bool,
    /// Favourites, print lists and collections, for the sidebar and the menus.
    lists: Vec<ListInfo>,
    /// Lists holding the selection, with how many of its files each holds.
    selection_lists: Vec<(ListInfo, usize)>,
    /// The selection's print log, summed up.
    selection_print: PrintStatus,
    /// The printability check of the one selected file.
    selection_checks: Option<MeshChecks>,
    /// Lists, tile marks and tag colours must be read again (user data changed).
    marks_dirty: bool,
    /// Background printability checks: the checker, results not stored yet and when they last
    /// were, content already handed over this session, and when to look for more.
    checker: Checker,
    /// The checks of the models in model windows, which may show files the library does not hold.
    shown_checks: ShownChecks,
    checks_done: Vec<(String, MeshChecks)>,
    checks_flushed: Instant,
    checks_queued: HashSet<String>,
    checks_next: Instant,
    /// The chat with the user's own model.
    chat: chat::ChatState,
    /// The AI agents found on this computer, and the search for them while it runs.
    agents: Option<crate::assist::agents::Detection>,
    agents_rx: Option<Receiver<crate::assist::agents::Detection>>,
    /// The AI's tags for the tag editor (✨).
    ai_tags: ai_actions::AiTags,
    egui_ctx: egui::Context,
    /// Watches the suggestion store while AI is on, and its change count last seen.
    proposals: Option<ProposalWatcher>,
    proposals_seen: u64,
    /// Batches of suggestions handed to the library to accept on their own (Settings → AI).
    auto_accepted: HashSet<i64>,
    /// Files waiting in the inbox, and when to count them again (new files were processed).
    inbox_count: usize,
    inbox_due: Option<Instant>,
    /// The import folders (a downloads folder) and what they hold.
    import: import::ImportState,
    /// How tags are drawn (coloured or not, chosen colours).
    tag_style: TagStyle,
    /// Name typed for a new automatic collection (saving a search).
    new_list_name: String,
    tag_input: String,
    focus_tags: bool,
    layout: Layout,
    /// Note of the selection as shown in the editor; saved shortly after the last keystroke.
    note_input: String,
    note_mixed: bool,
    note_edited: Option<Instant>,
    note_dirty: bool,
    /// The printers for the size check (from the settings or the slicers), the main one first.
    printers: Vec<Printer>,
    /// Duplicate groups in the library (for the sidebar) and when to recount them.
    duplicate_groups: usize,
    duplicates_due: Option<Instant>,
    /// Duplicate groups ticked as fine (by every file of theirs) and the copies the user chose
    /// to keep: they outlive the view being built again after a cleanup.
    dupes_picked: HashSet<PathBuf>,
    dupes_keep: HashSet<PathBuf>,
    /// The duplicates view lists the ignored groups too.
    dupes_show_ignored: bool,
    /// The groups that belong to an archive with extracted copies are listed too.
    dupes_show_archive_groups: bool,
    /// Groups just ignored (or watched again) here, before the index has it: key → ignored.
    dupes_ignored_now: HashMap<String, bool>,
    last_processed: usize,
    trash_confirm: Option<Vec<PathBuf>>,
    /// A switch to inches waiting for the answer to the question about imperial units.
    units_confirm: Option<PendingUnits>,
    trash_run: Option<TrashRun>,
    /// Waiting for the trash while a batch is on its way there.
    trash_queue: Vec<PathBuf>,
    /// Short message in the status bar (result of an action) and when it was set.
    toast: Option<(String, Instant)>,
    /// When this run began (nanoseconds since 1970): Ctrl+Y brings back only what was undone since.
    started_ns: i64,
    /// Ctrl+Z or Ctrl+Y handed a change to the library, and its answer is not back yet.
    undo_waiting: bool,
    /// Messages from actions that finish on a thread (e.g. copying files).
    messages: (Sender<String>, Receiver<String>),
    settings: SettingsDialog,
    /// The preview fonts loaded for the settings' font list.
    font_previews: BTreeSet<String>,
    /// The picture behind the file view, once read.
    background: crate::ui::background::Background,
    /// Meshgrove's icon, for its own title bar.
    brand: egui::TextureHandle,
    /// The user's plugins: their panels, jobs and tools.
    #[cfg(feature = "plugins")]
    plugins: crate::plugins::PluginHost,
    /// A path asked for a plugin (a file to open or where to save one).
    #[cfg(feature = "plugins")]
    plugin_prompt: Option<plugins::PathPrompt>,
    /// Panels waiting for the user to choose a folder.
    #[cfg(feature = "plugins")]
    folder_asks: std::collections::VecDeque<plugins::FolderAsk>,
    /// The system's file dialog for a plugin to install, and the one open now.
    #[cfg(feature = "plugins")]
    plugin_dialog: plugins::PluginDialog,
}

impl App {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        config: Config,
        config_error: Option<String>,
        start: Option<PathBuf>,
    ) -> anyhow::Result<App> {
        let rs = cc.wgpu_render_state.as_ref().context("eframe was not started with the wgpu renderer")?;
        startup::mark("window and graphics");
        let mut config = config;
        startup::look(&cc.egui_ctx, &config);
        startup::find_unnamed(&mut config);
        let programs = Programs::of(&config);
        let printers = startup::printers(&config);
        let cache = ThumbCache::new(ThumbCache::default_location().context("no cache directory")?);
        let db_path = Library::default_location().context("no data directory")?;
        let library = LibraryService::start(db_path.clone(), config.library_roots.clone(), cc.egui_ctx.clone());
        let renderer = startup::renderer(rs);
        let thumbs = ThumbService::new(cc.egui_ctx.clone(), cache, startup::thumbnail_gpu(rs, &renderer));
        library.configure(config.clone());
        let (start_dir, select) = match start {
            // A file opens its folder with the file selected; an archive opens like a folder.
            Some(p) if p.is_file() && !meshgrove_core::archive::is_archive_file(&p) => {
                (p.parent().map(Path::to_path_buf).unwrap_or_default(), Some(p))
            }
            Some(p) => (p, None),
            None => (
                config
                    .last_folder
                    .clone()
                    .filter(|p| p.is_dir())
                    .or_else(|| config.library_roots.first().cloned())
                    .or_else(dirs::home_dir)
                    .unwrap_or_else(|| PathBuf::from("/")),
                None,
            ),
        };
        #[allow(unused_mut)]
        let mut app = App {
            nav: Navigator::new(cc.egui_ctx.clone(), start_dir),
            view: View::Folder,
            sidebar: Sidebar::new(),
            gallery: Gallery::with_printers(printers.clone()),
            thumbs,
            library,
            db_path,
            index: None,
            index_missing: false,
            renderer,
            viewer: ModelViewer::new(),
            text: TextPreview::default(),
            model_windows: Vec::new(),
            preview_open: false,
            spacemouse: crate::spacemouse::SpaceMouse::start(cc.egui_ctx.clone()),
            mouse_state: Default::default(),
            space: None,
            preview_viewer: {
                let mut v = ModelViewer::new();
                v.set_quality(config.preview_quality);
                v
            },
            folder_scan: FolderScanner::new(cc.egui_ctx.clone()),
            scan_pending: false,
            scan_refreshed: Instant::now(),
            model: ModelStatus::Idle,
            meshes: MeshStore::new(rs.into(), cc.egui_ctx.clone()),
            turntable: Turntable::default(),
            plates: None,
            selection_changed: Instant::now(),
            viewer_plate: None,
            last_selected: None,
            search: String::new(),
            scope: Scope::Folder,
            scope_before_tags: None,
            search_changed: None,
            focus_search: false,
            flatten: false,
            flatten_rx: None,
            select_after_load: select,
            gpu_name: rs.adapter.get_info().name,
            rate: RateMeter::default(),
            screenshot: crate::screenshot::ScreenshotHook::from_env(),
            // Test and screenshot runs never touch the user's AI assistants.
            ai_connect: crate::assist::connect::AiConnect::new(
                std::env::var_os("MESHGROVE_SCREENSHOT").is_none() && crate::assist::connect::AiConnect::allowed(),
            ),
            updater: crate::update::Updater::new(),
            programs,
            menu: MenuContext::default(),
            menu_for: Vec::new(),
            cut: Vec::new(),
            selection_tags: Vec::new(),
            // As they were when Meshgrove last ran, until the library's index is open: on a
            // large library that takes a while, and the sidebar stood without tags till then.
            all_tags: load_saved_tags(),
            tags_dirty: true,
            lists: Vec::new(),
            selection_lists: Vec::new(),
            selection_print: PrintStatus::default(),
            selection_checks: None,
            marks_dirty: true,
            checker: Checker::start(cc.egui_ctx.clone()),
            shown_checks: ShownChecks::start(cc.egui_ctx.clone()),
            checks_done: Vec::new(),
            checks_flushed: Instant::now(),
            checks_queued: HashSet::new(),
            checks_next: Instant::now(),
            proposals: None,
            proposals_seen: 0,
            auto_accepted: HashSet::new(),
            chat: chat::ChatState::default(),
            ai_tags: ai_actions::AiTags::default(),
            agents: None,
            agents_rx: None,
            egui_ctx: cc.egui_ctx.clone(),
            inbox_count: 0,
            inbox_due: None,
            import: import::ImportState::default(),
            tag_style: TagStyle {
                colored: config.colored_tags,
                themes: config.themes(),
                properties: config.properties(),
                states: config.states(),
                ..Default::default()
            },
            new_list_name: String::new(),
            tag_input: String::new(),
            focus_tags: false,
            layout: Layout::load(),
            note_input: String::new(),
            note_mixed: false,
            note_edited: None,
            note_dirty: true,
            printers,
            duplicate_groups: 0,
            duplicates_due: Some(Instant::now()),
            dupes_picked: HashSet::new(),
            dupes_keep: HashSet::new(),
            dupes_show_ignored: false,
            dupes_show_archive_groups: false,
            dupes_ignored_now: HashMap::new(),
            last_processed: 0,
            trash_confirm: None,
            units_confirm: None,
            trash_run: None,
            trash_queue: Vec::new(),
            toast: None,
            started_ns: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos() as i64),
            undo_waiting: false,
            messages: unbounded(),
            settings: SettingsDialog::default(),
            font_previews: BTreeSet::new(),
            background: Default::default(),
            brand: startup::brand(&cc.egui_ctx),
            #[cfg(feature = "plugins")]
            plugins: crate::plugins::PluginHost::new(cc.egui_ctx.clone()),
            #[cfg(feature = "plugins")]
            plugin_prompt: None,
            #[cfg(feature = "plugins")]
            folder_asks: std::collections::VecDeque::new(),
            #[cfg(feature = "plugins")]
            plugin_dialog: plugins::PluginDialog::new(cc),
            config,
            config_error,
        };
        // The panels' workers prepare and upload their meshes themselves, off the UI thread.
        #[cfg(feature = "plugins")]
        app.plugins.set_gpu(rs.device.clone(), rs.queue.clone());
        #[cfg(feature = "plugins")]
        {
            app.reload_plugins();
            let installed = app.config.plugins.iter().map(|p| p.blake3.clone()).collect();
            crate::plugins::sweep(app.plugins.base().to_path_buf(), app.db_path.clone(), installed);
        }
        Ok(app)
    }

    /// The tools of the user's plugins, for the chat.
    fn plugin_tools(&self) -> Option<std::sync::Arc<dyn meshgrove_core::ai::dispatch::ToolProvider>> {
        #[cfg(feature = "plugins")]
        return self.plugins.tools();
        #[cfg(not(feature = "plugins"))]
        None
    }

    fn save_config(&mut self) {
        self.config.last_folder = Some(self.nav.current().to_path_buf());
        if crate::screenshot::leaves_settings_alone() {
            // A run of the screenshot hook: the settings apply, but the file stays the user's.
        } else if let Err(e) = self.config.save() {
            log::warn!("could not save settings: {e}");
        }
        self.library.configure(self.config.clone());
    }

    /// The entries the gallery currently shows.
    fn entries(&self) -> &[Entry] {
        view_entries(&self.view, &self.nav)
    }

    fn selected_entry(&self) -> Option<&Entry> {
        self.entries().get(self.gallery.selected?)
    }

    fn arrange(&self) -> Arrange {
        let filter = if self.scope == Scope::Folder { self.search.clone() } else { String::new() };
        let recent = |id: i64| self.lists.iter().any(|l| l.id == id && l.kind == ListKind::Recent);
        Arrange {
            filter,
            only_models: self.config.only_models,
            sort: self.config.sort_by,
            descending: self.config.sort_descending,
            print: self.config.print_filter,
            // Views that draw the entries in their own order: a Shift-range follows it.
            keep_order: matches!(self.view, View::Inbox { .. })
                || matches!(self.view, View::List { id, .. } if recent(id)),
            supported_first: self.config.supported_first,
        }
    }

    /// Hands the current entries (and, in folder view, the folders' mosaics) to the gallery.
    fn refresh_gallery(&mut self, reset: bool) {
        if !matches!(self.view, View::List { .. }) {
            self.gallery.set_list_counts(HashMap::new());
        }
        let entries = self.entries().to_vec();
        let mut mosaics = HashMap::new();
        let fp = self.config.folder_previews;
        self.gallery.cycle_previews = fp.enabled && fp.cycle;
        if matches!(self.view, View::Folder) {
            if reset || self.folder_scan.folder() != self.nav.current() {
                self.folder_scan.reset(self.nav.current());
            }
            // More than four candidates only when they are cycled through.
            let limit = if fp.enabled && fp.cycle { 8 } else { 4 };
            for (i, e) in entries.iter().enumerate().filter(|(_, e)| e.is_dir() || e.kind == Kind::Archive) {
                // An archive, or a folder inside one: its members, from the index when it is
                // in the library, else from the archive itself.
                let archived = e.kind == Kind::Archive || meshgrove_core::archive::split(&e.path).is_some();
                let mut preview = match (&self.index, meshgrove_core::archive::split(&e.path)) {
                    (Some(index), Some((archive, inner))) => {
                        index.member_preview(&archive, &inner, limit).unwrap_or_default()
                    }
                    (Some(index), None) => index.folder_preview(&e.path, limit).unwrap_or_default(),
                    (None, _) => Vec::new(),
                };
                if preview.is_empty() && (archived || (fp.enabled && e.is_dir())) {
                    let depth = if archived { 8 } else { fp.depth };
                    preview = self.folder_scan.get_or_request(&e.path, depth, limit).cloned().unwrap_or_default();
                }
                if self.config.only_models {
                    preview.retain(|f| f.kind.is_printable());
                }
                if !preview.is_empty() {
                    mosaics.insert(i, preview);
                }
            }
        }
        // Search hits and subfolder views come from several folders (an archive opens level by
        // level, like a folder).
        self.gallery.show_folders = !matches!(self.view, View::Folder);
        self.gallery.set_entries(&entries, mosaics, &self.thumbs);
        if reset {
            self.gallery.reset_view();
        }
        let arrange = self.arrange();
        self.gallery.apply_filter(&entries, &arrange);
        if let Some(target) = self.select_after_load.take_if(|t| entries.iter().any(|e| e.path == *t)) {
            self.gallery.select(entries.iter().position(|e| e.path == target));
        }
    }

    fn reapply_filter(&mut self) {
        let entries = self.entries().to_vec();
        let arrange = self.arrange();
        self.gallery.apply_filter(&entries, &arrange);
    }

    /// Leaves search results (and the search text) before navigating somewhere.
    fn leave_search(&mut self) {
        if matches!(self.view, View::List { .. }) {
            self.view = View::Folder;
        }
        if matches!(self.view, View::Search(_)) || self.scope == Scope::Library {
            self.search.clear();
            self.search_changed = None;
            self.view = View::Folder;
            if let Some(scope) = self.scope_before_tags.take() {
                self.scope = scope;
            }
        }
    }

    fn navigate(&mut self, path: PathBuf) {
        // Search results, a list, the duplicates … rather than the folder itself.
        let elsewhere = !matches!(self.view, View::Folder | View::Flatten { .. });
        self.leave_search();
        if path == self.nav.current() && elsewhere {
            // The folder is already read; going "there" means showing it again instead (the
            // gallery still holds what was shown).
            self.view = View::Folder;
            self.on_listing_arrived();
            return;
        }
        self.nav.open(path);
    }

    fn open_entry(&mut self, index: usize) {
        let Some(entry) = self.entries().get(index).cloned() else { return };
        if entry.is_dir() || entry.kind == Kind::Archive {
            self.navigate(entry.path);
            return;
        }
        if meshes::viewable(entry.kind) {
            // As set in the settings, where that program opens the model; else its own window.
            let kind = entry.kind;
            match self.config.double_click {
                DoubleClick::Preview => {
                    if self.gallery.selected != Some(index) {
                        self.gallery.select(Some(index));
                    }
                    self.open_preview();
                }
                DoubleClick::Slicer
                    if !self.programs.slicers.is_empty() && meshgrove_core::formats::opens_in_slicer(&entry.name) =>
                {
                    self.open_in_slicer(vec![entry.path]);
                }
                DoubleClick::Editor if self.editor_for(kind).is_some() => {
                    self.open_in_editor(vec![entry.path]);
                }
                DoubleClick::DefaultApp => self.open_with_default_app(&entry),
                _ => self.open_model_window(entry),
            }
            return;
        }
        self.open_with_default_app(&entry);
    }

    /// Shows a model in a window of its own; one that is already open comes to the front.
    fn open_model_window(&mut self, entry: Entry) {
        match self.model_windows.iter_mut().find(|w| w.path() == entry.path) {
            Some(window) => window.raise(),
            None => {
                let mut window = ModelWindow::new(entry);
                if let Some(hook) = &mut self.screenshot {
                    if !hook.measure.is_empty() {
                        window.script_measure(std::mem::take(&mut hook.measure));
                    }
                    if let Some(view) = hook.window_view.take() {
                        window.script_view(&view);
                    }
                }
                self.model_windows.push(window);
            }
        }
    }

    fn open_with_default_app(&mut self, entry: &Entry) {
        // Files inside archives are extracted first so other programs can open them.
        match meshgrove_core::archive::materialize(&entry.path) {
            Ok(file) => {
                if let Err(e) = actions::open_with_default_app(&file) {
                    log::warn!("cannot open {}: {e}", file.display());
                }
            }
            Err(e) => log::warn!("cannot extract {}: {e}", entry.path.display()),
        }
    }

    /// Hands the models among `files` to the default slicer (several at once if it allows).
    fn open_in_slicer(&mut self, files: Vec<PathBuf>) {
        self.open_in_slicer_with(files, self.programs.default_slicer);
    }

    /// Hands the models among `files` to the slicer number `index` of the list.
    fn open_in_slicer_with(&mut self, files: Vec<PathBuf>, index: usize) {
        let Some((message, sent)) = self.programs.open_in_slicer(files, index) else { return };
        let keep = usize::from(self.config.recent_prints);
        if keep > 0 && !sent.is_empty() {
            self.library.list(ListOp::Sent(sent, keep));
        }
        self.toast(message);
    }

    /// The editor to use for a file of this kind: the default one if it opens it, else the first
    /// that does.
    fn editor_for(&self, kind: Kind) -> Option<usize> {
        EditorList { programs: &self.programs.editors, default: self.programs.default_editor }
            .usable(kind)
            .first()
            .map(|(i, _)| *i)
    }

    /// Opens the models among `files` in the editor that suits the first of them.
    fn open_in_editor(&mut self, files: Vec<PathBuf>) {
        let kind = files.first().map(|p| Kind::from_file_name(&listing::file_name(p)));
        if let Some(index) = kind.and_then(|k| self.editor_for(k)) {
            self.open_in_editor_with(files, index);
        }
    }

    /// Opens the models among `files` that the editor number `index` reads.
    fn open_in_editor_with(&mut self, files: Vec<PathBuf>, index: usize) {
        if let Some(message) = self.programs.open_in_editor(files, index) {
            self.toast(message);
        }
    }

    /// Draws the model windows; handles what they ask for and forgets the closed ones.
    fn show_model_windows(&mut self, ctx: &egui::Context, rs: &egui_wgpu::RenderState) {
        if self.model_windows.is_empty() {
            return;
        }
        let mut actions = Vec::new();
        let mut cx = WindowContext {
            meshes: &mut self.meshes,
            checks: &mut self.shown_checks,
            render_state: rs,
            renderer: &self.renderer,
            printers: &self.printers,
            viewer: &self.config.viewer,
            space: self.space.as_ref(),
            free_orbit: self.config.free_orbit,
            slicers: SlicerList { names: &self.programs.slicer_names, default: self.programs.default_slicer },
            editors: EditorList { programs: &self.programs.editors, default: self.programs.default_editor },
            quality: self.config.preview_quality,
            can_log_prints: self.index.is_some(),
            icon: model_window::icon(crate::app_icon),
            own_title_bar: crate::ui::appearance::own_title_bar(self.config.title_bar),
            brand: self.brand.id(),
            standalone: false,
        };
        self.model_windows.retain_mut(|window| window.show(ctx, &mut cx, &mut actions));
        for action in actions {
            match action {
                WindowAction::OpenInSlicer(path, index) => self.open_in_slicer_with(vec![path], index),
                WindowAction::OpenInEditor(path, index) => self.open_in_editor_with(vec![path], index),
                WindowAction::Print(path, result) => self.record_print(vec![path], result),
                WindowAction::Message(message) => self.toast(message),
                // Only a window without the main window behind it asks for this.
                WindowAction::ShowInGallery(_) => {}
                WindowAction::Open(files) => {
                    for entry in files.iter().filter_map(|f| Entry::from_path(f).ok()) {
                        self.open_model_window(entry);
                    }
                }
                WindowAction::ViewerOptions(options) => self.set_viewer_options(options),
            }
        }
    }

    /// What the viewers show besides the model, as the user changed it in one of them: all
    /// follow from the next frame on.
    fn set_viewer_options(&mut self, options: ViewerOptions) {
        if self.config.viewer != options {
            self.config.viewer = options;
            self.save_config();
            self.viewer.follow_options(&self.printers, &self.config.viewer);
            self.preview_viewer.follow_options(&self.printers, &self.config.viewer);
        }
    }

    fn open_preview(&mut self) {
        if self.selected_entry().is_some_and(|e| meshes::viewable(e.kind)) {
            self.preview_viewer.reset_view();
            self.preview_open = true;
        }
    }

    /// Opens the folder containing a search/flatten result, with the file selected.
    fn show_in_folder(&mut self, index: usize) {
        let Some(entry) = self.entries().get(index).cloned() else { return };
        let Some(parent) = entry.path.parent().map(Path::to_path_buf) else { return };
        self.flatten = false;
        self.leave_search();
        self.view = View::Folder;
        self.select_after_load = Some(entry.path);
        if parent == self.nav.current() {
            self.nav.reload();
        } else {
            self.nav.open(parent);
        }
    }

    /// Reads the current folder again; the selected file stays selected. Duplicates and lists
    /// stay on screen while the folder underneath is read.
    fn reload(&mut self) {
        if matches!(self.view, View::Folder) && self.select_after_load.is_none() {
            self.select_after_load = self.selected_entry().map(|e| e.path.clone());
        }
        if matches!(
            self.view,
            View::Duplicates { .. }
                | View::List { .. }
                | View::Inbox { .. }
                | View::Import { .. }
                | View::Review { .. }
                | View::History { .. }
        ) {
            self.nav.refresh();
        } else {
            self.nav.reload();
        }
    }

    fn on_listing_arrived(&mut self) {
        if matches!(self.view, View::Search(_)) {
            return; // the folder changed underneath the results; it is shown when the search ends
        }
        if self.nav.refreshed()
            && matches!(
                self.view,
                View::Duplicates { .. }
                    | View::List { .. }
                    | View::Inbox { .. }
                    | View::Import { .. }
                    | View::Review { .. }
                    | View::History { .. }
            )
        {
            return; // likewise: only the folder underneath was read again
        }
        if self.flatten {
            self.start_flatten();
        } else {
            self.view = View::Folder;
            self.refresh_gallery(true);
        }
    }

    /// Walks every folder below the current one in the background.
    fn start_flatten(&mut self) {
        let root = self.nav.current().to_path_buf();
        self.view = View::Flatten { root: root.clone(), entries: None };
        self.gallery.set_entries(&[], HashMap::new(), &self.thumbs);
        let arrange = self.arrange();
        self.gallery.apply_filter(&[], &arrange);
        let (tx, rx) = bounded(1);
        self.flatten_rx = Some(rx);
        std::thread::Builder::new()
            .name("flatten".into())
            .spawn(move || {
                let mut files = Vec::new();
                // Inside an archive: every member below this level.
                let archived = if meshgrove_core::archive::is_archive_file(&root) {
                    Some((root.clone(), String::new()))
                } else {
                    meshgrove_core::archive::split(&root)
                };
                if let Some((archive, inner)) = archived {
                    let below = if inner.is_empty() { String::new() } else { format!("{inner}/") };
                    files = meshgrove_core::archive::entries(&archive)
                        .unwrap_or_default()
                        .into_iter()
                        .filter(|e| e.name.starts_with(&below))
                        .take(MAX_RESULTS)
                        .collect();
                    let _ = tx.send((root, files));
                    return;
                }
                let mut stack = vec![root.clone()];
                while let Some(dir) = stack.pop() {
                    for e in listing::list_dir(&dir).unwrap_or_default() {
                        if e.is_dir() {
                            stack.push(e.path);
                        } else if files.len() < MAX_RESULTS {
                            files.push(e);
                        }
                    }
                }
                let _ = tx.send((root, files));
            })
            .expect("spawning flatten walker");
    }

    fn poll_flatten(&mut self) {
        let Some(rx) = &self.flatten_rx else { return };
        let Ok((root, files)) = rx.try_recv() else { return };
        self.flatten_rx = None;
        if let View::Flatten { root: wanted, entries } = &mut self.view
            && *wanted == root
        {
            *entries = Some(files);
            self.refresh_gallery(true);
        }
    }

    /// Searches the whole library for `query` (a tag of the sidebar, a reference of the chat);
    /// leaving the search later goes back to where the search field looked before.
    fn search_library(&mut self, query: String) {
        if self.scope != Scope::Library {
            self.scope_before_tags = Some(self.scope);
        }
        self.scope = Scope::Library;
        self.search = query;
        self.run_search();
    }

    fn run_search(&mut self) {
        if self.search.trim().is_empty() {
            if matches!(self.view, View::Search(_)) {
                self.view = View::Folder;
                self.on_listing_arrived();
            }
            return;
        }
        let results = match &self.index {
            Some(index) => index.search(&query::parse(&self.search), MAX_RESULTS).unwrap_or_else(|e| {
                log::warn!("search failed: {e}");
                Vec::new()
            }),
            None => Vec::new(),
        };
        self.view = View::Search(results);
        self.refresh_gallery(true);
    }

    /// Moves finished thumbnails into the gallery and their facts into the library index.
    fn receive_thumbnails(&mut self, ctx: &egui::Context) {
        let mut uploads = 0;
        while uploads < UPLOADS_PER_FRAME {
            let Some(result) = self.thumbs.try_recv() else { return };
            match &result {
                ThumbResult::Ready { job, image, meta } => {
                    uploads += usize::from(image.is_some());
                    self.library.store_meta(job.path.clone(), job.key.clone(), meta.clone());
                    self.note_selection_checks(&job.path, meta.checks.as_deref());
                    self.inbox_due.get_or_insert(Instant::now() + INBOX_RECOUNT);
                }
                ThumbResult::Failed { job, error, content_hash } => {
                    // A broken model is still noted (by content), as unreadable.
                    let checks = content_hash.as_ref().map(|_| Box::new(MeshChecks::unreadable(error)));
                    self.note_selection_checks(&job.path, checks.as_deref());
                    let meta = ThumbMeta { content_hash: content_hash.clone(), checks, ..ThumbMeta::default() };
                    self.library.store_meta(job.path.clone(), job.key.clone(), meta);
                }
            }
            self.gallery.accept(ctx, &result);
        }
        ctx.request_repaint(); // budget used up: more results may be waiting
    }

    fn library_events(&mut self) {
        while let Some(event) = self.library.try_event() {
            match event {
                LibEvent::Scanned { changed } => {
                    let first = self.index.is_none();
                    if first {
                        self.index = Library::open_reader(&self.db_path);
                        self.index_missing = self.index.is_none();
                        if let Some(index) = &mut self.index
                            && let Err(e) = index.set_printers(&self.printers)
                        {
                            log::warn!("printer search filters: {e}");
                        }
                        self.menu_for.clear(); // re-evaluate what the selection allows (tags need the index)
                        // A tag clicked before the index was open (the sidebar shows last
                        // run's tags from the start) found nothing: search again now.
                        if matches!(self.view, View::Search(_)) {
                            self.run_search();
                        }
                        self.duplicates_due = Some(Instant::now());
                        self.marks_dirty = true;
                        if self.config.import.at_start != ImportAtStart::Off {
                            self.start_import_scan();
                        }
                    }
                    if changed.is_empty() && !first {
                        continue; // periodic safety-net scan found nothing new
                    }
                    if changed.iter().any(|d| d == self.nav.current()) {
                        self.reload();
                    } else if matches!(self.view, View::Folder) {
                        self.refresh_gallery(false); // the index may now know the folders' contents
                    }
                    if matches!(self.view, View::Duplicates { .. }) {
                        self.show_duplicates(); // files were added, changed or trashed
                    }
                    if matches!(self.view, View::Inbox { .. }) {
                        self.show_inbox();
                    }
                }
                LibEvent::Pending(jobs) => {
                    if !jobs.is_empty() {
                        log::info!("{} library files need thumbnails/facts", jobs.len());
                    }
                    self.thumbs.set_background(jobs);
                    self.duplicates_due = Some(Instant::now());
                    self.tags_dirty = true;
                    self.marks_dirty = true;
                }
                LibEvent::UserDataChanged => {
                    self.tags_dirty = true;
                    self.marks_dirty = true;
                    self.chat_changed();
                }
                LibEvent::Applied(applied) => {
                    self.chat_changed();
                    if matches!(applied, Applied::Undone { .. } | Applied::Redone { .. } | Applied::Failed(_)) {
                        self.undo_waiting = false;
                    }
                    self.applied(applied);
                }
                LibEvent::Decided { batch, ok } => self.decided(batch, ok),
                LibEvent::ChecksStored => {
                    self.marks_dirty = true;
                    self.tags_dirty = true; // reloads the selection's check too
                }
                LibEvent::Rescanned { dir, folders, changed } => {
                    let folder = listing::file_name(&dir);
                    let message = match changed {
                        0 => t!("toast.rescanned_same", folder = folder, folders = i18n::count(folders)),
                        n => t!("toast.rescanned", folder = folder, folders = i18n::count(folders), changed = n),
                    };
                    self.toast(message.into_owned());
                }
                LibEvent::Transfer(result) => {
                    let message = match result {
                        Ok(Transfer::Exported(path, n)) => {
                            t!("toast.exported", count = n, path = path.display().to_string())
                        }
                        Ok(Transfer::Imported(n)) => {
                            self.note_dirty = true;
                            t!("toast.imported", count = n)
                        }
                        Err(e) => t!("toast.transfer_failed", error = e),
                    };
                    self.toast(message.into_owned());
                }
                LibEvent::Imported { title, report, trash } => {
                    let message = if report.skipped > 0 {
                        t!("import.done_skipped", count = report.applied, skipped = report.skipped, title = title)
                    } else {
                        t!("import.done", count = report.applied, title = title)
                    };
                    self.toast(message.into_owned());
                    if !trash.is_empty() {
                        self.trash_later(trash);
                    }
                    self.start_import_scan(); // what is left there
                    self.classify_imported(&title);
                }
                LibEvent::Copied { dir, report, skipped, moved } => {
                    let (to, skipped, n) = (listing::file_name(&dir), skipped + report.skipped, report.applied);
                    let message = match (moved, skipped > 0) {
                        (true, true) => t!("toast.moved_skipped", count = n, to = to, skipped = skipped),
                        (true, false) => t!("toast.moved", count = n, to = to),
                        (false, true) => t!("toast.pasted_skipped", count = n, to = to, skipped = skipped),
                        (false, false) => t!("toast.pasted", count = n, to = to),
                    };
                    self.toast(message.into_owned());
                    if moved {
                        self.set_cut(Vec::new());
                    }
                    if matches!(self.view, View::Folder | View::Flatten { .. }) {
                        self.reload();
                    }
                }
                LibEvent::Placed { proposed, skipped, explicit } => {
                    if proposed > 0 {
                        self.toast(t!("placement.proposed", count = proposed).into_owned());
                        if explicit {
                            self.show_review();
                        }
                    } else if explicit {
                        self.toast(t!("placement.nothing", count = skipped).into_owned());
                    }
                }
            }
        }
    }

    fn selected_paths(&self) -> Vec<PathBuf> {
        let entries = self.entries();
        self.gallery.selection().into_iter().filter_map(|i| entries.get(i)).map(|e| e.path.clone()).collect()
    }

    fn in_library(&self, path: &Path) -> bool {
        self.config.library_roots.iter().any(|r| path.starts_with(r))
    }

    /// Makes `path` a library folder, from the sidebar or the info pane.
    fn add_library_folder(&mut self, path: PathBuf) {
        if !self.config.library_roots.contains(&path) {
            self.config.library_roots.push(path);
            self.save_config();
            self.library.set_roots(self.config.library_roots.clone());
            self.menu_for.clear(); // what the selection offers changes with it: tags, the note
        }
    }

    /// Context menu and tag facts follow the selection.
    fn update_selection_facts(&mut self) {
        let paths = self.selected_paths();
        if paths != self.menu_for {
            self.save_note(); // belongs to the previous selection
            self.note_dirty = true;
            self.menu = MenuContext {
                slicers: self.programs.slicer_names.clone(),
                default_slicer: self.programs.default_slicer,
                editors: {
                    let kinds: Vec<Kind> = paths.iter().map(|p| Kind::from_file_name(&listing::file_name(p))).collect();
                    EditorList { programs: &self.programs.editors, default: self.programs.default_editor }
                        .usable_for_any(&kinds)
                        .into_iter()
                        .map(|(i, name)| (i, name.to_owned()))
                        .collect()
                },
                trash_blocked: actions::trash_blocked(&paths),
                can_tag: self.index.is_some() && !paths.is_empty() && paths.iter().all(|p| self.in_library(p)),
                can_place: self.config.placement.enabled
                    && self.index.is_some()
                    && !paths.is_empty()
                    && paths.iter().all(|p| self.in_library(p)),
                lists: menu_lists(&self.lists),
                favorite: self.all_favorite(&paths),
                current_list: self.current_list(),
                inbox: matches!(self.view, View::Inbox { .. }),
                rescan: self.index.is_some()
                    && matches!(paths.as_slice(), [p] if self.in_library(p)
                        && (p.is_dir() || Kind::from_file_name(&listing::file_name(p)) == Kind::Archive)),
                can_paste: self.can_paste(),
                can_cut: !paths.is_empty() && actions::trash_blocked(&paths).is_none(),
                ai_chat: self.chat_available() && self.chat_sees(&paths),
                #[cfg(feature = "plugins")]
                plugin_openers: self.plugin_openers(&paths),
                #[cfg(not(feature = "plugins"))]
                plugin_openers: Vec::new(),
                ai_refs: self.config.ai.enabled && self.ai_sees_any(&paths),
                can_unpack: self.index.is_some()
                    && !paths.is_empty()
                    && paths.iter().all(|p| self.in_library(p) && archive::is_archive_file(p)),
                can_pack: self.index.is_some()
                    && !paths.is_empty()
                    && paths.iter().all(|p| self.in_library(p) && archive::split(p).is_none())
                    && paths.iter().all(|p| p.parent() == paths[0].parent()),
                pack_name: match paths.as_slice() {
                    [one] => meshgrove_core::import::stem(&listing::file_name(one)),
                    [first, ..] => first.parent().map(listing::file_name).unwrap_or_default(),
                    [] => String::new(),
                },
                archives_nearby: zips_beside(&paths),
            };
            self.menu_for = paths;
            self.tags_dirty = true;
        }
        if std::mem::take(&mut self.tags_dirty)
            && let Some(index) = &self.index
        {
            let tags = index.all_tags().unwrap_or_default();
            if tags != self.all_tags {
                save_tags(&tags);
            }
            self.all_tags = tags;
            self.selection_tags = index.tags_of(&self.menu_for).unwrap_or_default();
            self.selection_lists = index.lists_of(&self.menu_for).unwrap_or_default();
            self.selection_print = index.print_status(&self.menu_for).unwrap_or_default();
            self.selection_checks = match self.menu_for.as_slice() {
                [one] => index.checks_of(one).unwrap_or_default(),
                _ => None,
            };
        }
        if self.note_edited.is_none()
            && std::mem::take(&mut self.note_dirty)
            && let Some(index) = &self.index
        {
            let (note, mixed) = index.notes_of(&self.menu_for).unwrap_or_default();
            self.note_input = note.unwrap_or_default();
            self.note_mixed = mixed;
        }
    }

    /// Re-reads lists, tile marks and tag colours after user data changed.
    fn refresh_marks(&mut self) {
        if !self.marks_dirty {
            return;
        }
        let Some(index) = &self.index else { return };
        self.marks_dirty = false;
        self.lists = index.lists().unwrap_or_default();
        self.tag_style.chosen = index.tag_colors().unwrap_or_default();
        self.gallery.tag_style = self.tag_style.clone();
        self.gallery.set_marks(index.marks().unwrap_or_default());
        self.menu.lists = menu_lists(&self.lists);
        self.menu.favorite = self.all_favorite(&self.menu_for);
        self.inbox_count = index.inbox_count().unwrap_or_default();
        self.reapply_filter(); // the print filter follows the marks
        if matches!(self.view, View::Inbox { .. }) {
            self.show_inbox(); // files were marked as done (or arrived)
        }
        if let View::List { id, .. } = self.view {
            if self.lists.iter().any(|l| l.id == id) {
                self.show_list(id, false); // its contents may have changed
            } else {
                self.view = View::Folder; // deleted
                self.on_listing_arrived();
            }
        }
    }

    /// Ctrl+D and the star: favourites on, or off when every selected file already is one.
    fn toggle_favorite(&mut self) {
        if !self.menu.can_tag {
            return;
        }
        let paths = self.selected_paths();
        let on = !self.all_favorite(&paths);
        self.library.list(ListOp::Favorite(paths, on));
    }

    /// Writes a print list to the documents folder: a PDF checklist (then opened, to print it)
    /// or a CSV (then shown in the file manager).
    fn export_list(&mut self, id: i64, format: ListExport) {
        let (Some(index), Some(list)) = (&self.index, self.lists.iter().find(|l| l.id == id)) else { return };
        let cache = ThumbCache::default_location().map(ThumbCache::new);
        let rows: Vec<print_export::Row> = index
            .list_entries(id)
            .unwrap_or_default()
            .into_iter()
            .map(|e| {
                let thumb = cache
                    .as_ref()
                    .and_then(|c| c.load(&ThumbCache::key(&e.entry.path, e.entry.size, e.entry.modified, None)))
                    .and_then(Result::ok);
                print_export::Row {
                    name: e.entry.name.clone(),
                    folder: e.entry.path.parent().map(|p| p.display().to_string()).unwrap_or_default(),
                    quantity: e.quantity,
                    done: e.done,
                    size_mm: thumb.as_ref().and_then(|t| t.meta.size_mm),
                    filaments: thumb.as_ref().map(|t| t.meta.filaments.clone()).unwrap_or_default(),
                    picture: thumb.filter(|_| format == ListExport::Pdf).map(|t| t.image),
                }
            })
            .collect();
        let today = meshgrove_core::userdata::date(std::time::SystemTime::now());
        let dir = dirs::document_dir().or_else(dirs::home_dir).unwrap_or_else(|| PathBuf::from("."));
        let stem = format!("{} {} {today}", t!("print.export_file"), print_export::file_name_part(&list.name));
        let copies: u32 = rows.iter().map(|r| r.quantity).sum();
        let result = match format {
            ListExport::Csv => {
                let header = print_export::CsvHeader {
                    name: &t!("print.col_name"),
                    folder: &t!("print.col_folder"),
                    quantity: &t!("print.col_quantity"),
                    done: &t!("print.col_done"),
                    size: &if meshgrove_core::config::display_units() == meshgrove_core::config::DisplayUnits::Imperial
                    {
                        t!("print.col_size_in")
                    } else {
                        t!("print.col_size")
                    },
                    filaments: &t!("print.col_filaments"),
                };
                let separator = if rust_i18n::locale().starts_with("de") { ';' } else { ',' };
                let path = dir.join(format!("{stem}.csv"));
                std::fs::write(&path, print_export::csv(&rows, &header, separator)).map(|_| path)
            }
            ListExport::Pdf => {
                let subtitle = t!("print.pdf_subtitle", date = today, models = rows.len(), copies = copies);
                let text =
                    print_export::PdfText { title: &list.name, subtitle: &subtitle, page: &t!("print.pdf_page") };
                let path = dir.join(format!("{stem}.pdf"));
                print_export::pdf(&rows, &text, print_export::font(system_ui_font()))
                    .map_err(std::io::Error::other)
                    .and_then(|bytes| std::fs::write(&path, bytes))
                    .map(|_| path)
            }
        };
        let message = match result {
            Ok(path) => {
                let shown = match format {
                    ListExport::Pdf => actions::open_with_default_app(&path),
                    ListExport::Csv => actions::show_in_file_manager(std::slice::from_ref(&path)),
                };
                if let Err(e) = shown {
                    log::warn!("could not show the export: {e}");
                }
                t!("toast.list_exported", path = path.display().to_string())
            }
            Err(e) => t!("toast.list_export_failed", error = e.to_string()),
        };
        self.toast(message.into_owned());
    }

    /// The print list shown now, if any.
    fn current_print_list(&self) -> Option<&ListInfo> {
        let View::List { id, .. } = self.view else { return None };
        self.lists.iter().find(|l| l.id == id && l.kind == ListKind::Print)
    }

    /// Logs a print of the models and G-code among `paths`; on a shown print list it counts there too.
    fn record_print(&mut self, paths: Vec<PathBuf>, result: PrintResult) {
        let models: Vec<PathBuf> = paths
            .into_iter()
            .filter(|p| self.in_library(p) && Kind::from_file_name(&listing::file_name(p)).is_printable())
            .collect();
        if models.is_empty() || self.index.is_none() {
            return;
        }
        let message = match result {
            PrintResult::Printed => t!("toast.printed", count = models.len()),
            PrintResult::Failed => t!("toast.print_failed", count = models.len()),
        };
        self.toast(message.into_owned());
        let list = self.current_print_list().map(|l| l.id);
        self.library.list(ListOp::Print(models, result, list));
    }

    /// Every one of `paths` is a favourite.
    fn all_favorite(&self, paths: &[PathBuf]) -> bool {
        !paths.is_empty() && paths.iter().all(|p| self.gallery.marks_of(p).is_some_and(|m| m.favorite))
    }

    /// The hand-made list shown now, for "remove from …".
    fn current_list(&self) -> Option<(i64, String)> {
        let View::List { id, .. } = self.view else { return None };
        self.lists.iter().find(|l| l.id == id && l.query.is_none()).map(|l| (l.id, list_title(l)))
    }

    /// Shows the files of a list; `reset` when opened (rather than refreshed).
    fn show_list(&mut self, id: i64, reset: bool) {
        let Some(index) = &self.index else { return };
        let listed = index.list_entries(id).unwrap_or_default();
        let print_list = self.lists.iter().any(|l| l.id == id && l.kind == ListKind::Print);
        let counts = if print_list {
            listed.iter().map(|e| (e.entry.path.clone(), (e.quantity, e.done))).collect()
        } else {
            HashMap::new()
        };
        let entries: Vec<Entry> = listed.into_iter().map(|e| e.entry).collect();
        if reset {
            self.leave_search();
            self.flatten = false;
        }
        self.view = View::List { id, entries };
        self.menu_for.clear(); // "remove from this list" now applies
        self.refresh_gallery(reset);
        self.gallery.set_list_counts(counts);
        self.reapply_filter(); // finished entries sink
    }

    /// Stores an edited note for the files it was typed for.
    fn save_note(&mut self) {
        if self.note_edited.take().is_some() && self.menu.can_tag {
            self.library.set_note(self.menu_for.clone(), self.note_input.clone());
            self.note_mixed = false;
        }
    }

    /// Recounts duplicates now and then while the library is being processed.
    fn update_duplicates(&mut self) {
        let processed = self.library.status().counts.processed;
        if processed != self.last_processed && self.duplicates_due.is_none() {
            self.duplicates_due = Some(Instant::now() + Duration::from_secs(3));
        }
        let Some(due) = self.duplicates_due else { return };
        if Instant::now() < due {
            return;
        }
        self.duplicates_due = None;
        self.last_processed = processed;
        let Some(index) = &self.index else { return };
        let now = &self.dupes_ignored_now;
        let groups: Vec<_> = index
            .duplicate_groups()
            .unwrap_or_default()
            .into_iter()
            .filter(|g| !now.get(&g.key).copied().unwrap_or(g.ignored))
            .collect();
        self.duplicate_groups = groups.len();
        let map = groups.iter().flat_map(|g| g.files.iter().map(move |f| (f.path.clone(), g.files.len()))).collect();
        self.gallery.set_duplicates(map);
    }

    fn show_duplicates(&mut self) {
        self.show_duplicates_without(&[]);
    }

    /// The duplicate groups, leaving out `gone`: files just moved to the trash, which the index
    /// lists until it has noticed (a moment later, when the view is built again).
    fn show_duplicates_without(&mut self, gone: &[PathBuf]) {
        let Some(index) = &self.index else { return };
        let (mut entries, mut groups) = (Vec::new(), Vec::new());
        let mut ignored = 0;
        for mut g in index.duplicate_groups().unwrap_or_default() {
            g.files.retain(|f| !gone.contains(&f.path));
            if g.files.len() < 2 {
                continue;
            }
            g.ignored = self.dupes_ignored_now.get(&g.key).copied().unwrap_or(g.ignored);
            if g.ignored {
                ignored += 1;
                if !self.dupes_show_ignored {
                    continue;
                }
            }
            let start = entries.len();
            let chosen = g.files.iter().position(|f| self.dupes_keep.contains(&f.path));
            let prefer_packed = self.config.duplicates_keep == DuplicatesKeep::Packed;
            let keep = start + chosen.unwrap_or_else(|| duplicates::suggest_keep(&g.files, prefer_packed));
            let picked = g.files.iter().any(|f| self.dupes_picked.contains(&f.path));
            let (wasted, exact) = (g.wasted(), g.exact);
            entries.extend(g.files);
            let mut group = GroupInfo {
                range: start..entries.len(),
                exact,
                keep,
                wasted,
                blocked: None,
                picked,
                key: g.key,
                ignored: g.ignored,
                in_archive: false,
            };
            group.blocked = blocked_by(&group, &entries);
            group.picked &= group.blocked.is_none() && !group.ignored;
            groups.push(group);
        }
        // The archives with extracted copies, settled as a whole above the groups.
        let mut archives = duplicates::archives_of(&entries, &groups, |a| index.models_below(a).unwrap_or(0));
        for a in &mut archives {
            a.size = a.archive.metadata().map_or(0, |m| m.len());
            a.blocked = actions::trash_blocked(std::slice::from_ref(&a.archive));
            for &gi in &a.groups {
                groups[gi].in_archive = true;
            }
        }
        // Archives that hold the same models: one of a pair can go as a whole.
        let mut twins = duplicates::twins_of(&entries, &groups, |a| index.models_below(a).unwrap_or(0));
        for twin in &mut twins {
            for side in &mut twin.pair {
                side.size = side.archive.metadata().map_or(0, |m| m.len());
                side.blocked = actions::trash_blocked(std::slice::from_ref(&side.archive));
            }
            for &gi in &twin.groups {
                groups[gi].in_archive = true;
            }
        }
        // Folded away, a group is not part of "clean up selected".
        if !self.dupes_show_archive_groups {
            for g in groups.iter_mut().filter(|g| g.in_archive) {
                g.picked = false;
            }
        }
        self.leave_search();
        self.flatten = false;
        self.view = View::Duplicates { entries, groups, ignored, archives, twins };
        self.refresh_gallery(true);
    }

    fn dupes_action(&mut self, action: Option<DupAction>) {
        let View::Duplicates { entries, groups, archives, twins, .. } = &mut self.view else { return };
        match action {
            Some(DupAction::TrashTwin(ti, side)) => {
                if let Some(twin) = twins.get(ti).filter(|t| side < 2 && t.contained(side)) {
                    let archive = twin.pair[side].archive.clone();
                    self.request_trash(vec![archive]);
                }
            }
            Some(DupAction::TrashArchiveCopies(ai)) => {
                let paths = archives.get(ai).map(|a| a.copies.clone()).unwrap_or_default();
                self.request_trash(paths);
            }
            Some(DupAction::TrashArchive(ai)) => {
                if let Some(a) = archives.get(ai).filter(|a| a.complete()) {
                    let archive = a.archive.clone();
                    self.request_trash(vec![archive]);
                }
            }
            Some(DupAction::Ignore(g, on)) => {
                if let Some(group) = groups.get(g) {
                    let key = group.key.clone();
                    self.library.ignore_duplicates(key.clone(), on);
                    // Shown as decided right away; the index writes it a moment later.
                    self.dupes_ignored_now.insert(key, on);
                    self.show_duplicates();
                    self.duplicates_due = Some(Instant::now());
                }
            }
            Some(DupAction::ShowIgnored(on)) => {
                self.dupes_show_ignored = on;
                self.show_duplicates();
            }
            Some(DupAction::ShowArchiveGroups(on)) => {
                self.dupes_show_archive_groups = on;
                self.show_duplicates();
            }
            Some(DupAction::TrashAllArchiveCopies) => {
                let mut paths: Vec<PathBuf> = archives.iter().flat_map(|a| a.copies.iter().cloned()).collect();
                paths.sort();
                paths.dedup();
                self.request_trash(paths);
            }
            Some(DupAction::TrashAllArchives) => {
                let paths: Vec<PathBuf> = archives
                    .iter()
                    .filter(|a| a.complete() && a.blocked.is_none())
                    .map(|a| a.archive.clone())
                    .collect();
                if !paths.is_empty() {
                    self.request_trash(paths);
                }
            }
            Some(DupAction::Select(i)) => self.gallery.select(Some(i)),
            Some(DupAction::Open(i)) => self.open_entry(i),
            Some(DupAction::TrashOthers(g)) => {
                let paths = groups.get(g).map(|g| dupe_others(g, entries)).unwrap_or_default();
                self.request_trash(paths);
            }
            Some(DupAction::Keep(i)) => {
                let Some(group) = groups.iter_mut().find(|g| g.range.contains(&i)) else { return };
                for j in group.range.clone() {
                    self.dupes_keep.remove(&entries[j].path);
                }
                self.dupes_keep.insert(entries[i].path.clone());
                group.keep = i;
                group.blocked = blocked_by(group, entries);
                if group.blocked.is_some() {
                    group.picked = false;
                }
            }
            Some(DupAction::Pick(g, on)) => {
                if let Some(group) = groups.get_mut(g) {
                    pick_dupes(&mut self.dupes_picked, group, entries, on);
                }
            }
            Some(DupAction::PickAll(on)) => {
                let shown = self.dupes_show_archive_groups;
                for group in groups.iter_mut().filter(|g| g.blocked.is_none() && (shown || !g.in_archive)) {
                    pick_dupes(&mut self.dupes_picked, group, entries, on);
                }
            }
            Some(DupAction::TrashPicked) => {
                let paths: Vec<PathBuf> = groups
                    .iter()
                    .filter(|g| g.picked && g.blocked.is_none())
                    .flat_map(|g| dupe_others(g, entries))
                    .collect();
                if !paths.is_empty() {
                    self.request_trash(paths);
                }
            }
            None => {}
        }
    }

    fn handle_action(&mut self, ctx: &egui::Context, action: Action) {
        match action {
            Action::ToggleFavorite => self.toggle_favorite(),
            Action::Print(result) => self.record_print(self.selected_paths(), result),
            Action::AddToList(id) => {
                let paths = self.selected_paths();
                if let Some(list) = self.lists.iter().find(|l| l.id == id) {
                    self.toast(t!("toast.list_added", count = paths.len(), list = list_title(list)).into_owned());
                }
                self.library.list(ListOp::Add(id, paths));
            }
            Action::NewList(kind, name) => {
                let paths = self.selected_paths();
                self.toast(t!("toast.list_added", count = paths.len(), list = name).into_owned());
                self.library.list(ListOp::Create(kind, name, paths));
            }
            Action::RemoveFromList(id) => self.library.list(ListOp::Remove(id, self.selected_paths())),
            Action::Open(index) => self.open_entry(index),
            Action::OpenWithDefaultApp(index) => {
                if let Some(entry) = self.entries().get(index).cloned() {
                    self.open_with_default_app(&entry);
                }
            }
            Action::Preview => self.open_preview(),
            Action::OpenWithPlugin(id) => {
                #[cfg(feature = "plugins")]
                {
                    let paths = self.selected_paths();
                    self.open_with_plugin(&id, &paths);
                }
                #[cfg(not(feature = "plugins"))]
                let _ = id;
            }
            Action::SortBy(key) => {
                if self.config.sort_by == key {
                    self.config.sort_descending = !self.config.sort_descending;
                } else {
                    self.config.sort_by = key;
                    self.config.sort_descending = false;
                }
                self.reapply_filter();
            }
            Action::Rescan => {
                if let [dir] = self.selected_paths().as_slice() {
                    self.library.rescan(dir.clone(), true);
                }
            }
            Action::ShowInFolder(index) => self.show_in_folder(index),
            Action::OpenInSlicer => self.open_in_slicer(self.selected_paths()),
            Action::OpenInSlicerWith(index) => self.open_in_slicer_with(self.selected_paths(), index),
            Action::OpenInEditor(index) => self.open_in_editor_with(self.selected_paths(), index),
            Action::ShowInFileManager => {
                if let Err(e) = actions::show_in_file_manager(&self.selected_paths()) {
                    let manager = i18n::file_manager();
                    self.toast(t!("toast.file_manager_failed", manager = manager, error = e.to_string()).into_owned());
                }
            }
            Action::CopyPaths => {
                let paths = self.selected_paths();
                let text: Vec<String> = paths.iter().map(|p| p.display().to_string()).collect();
                ctx.copy_text(text.join("\n"));
                self.toast(t!("toast.copied", count = paths.len()).into_owned());
            }
            Action::CopyFiles => {
                self.set_cut(Vec::new());
                let paths = self.selected_paths();
                let (tx, ctx) = (self.messages.0.clone(), ctx.clone());
                std::thread::spawn(move || {
                    let message = match actions::copy_files(&paths, false) {
                        Ok(n) => t!("toast.files_copied", count = n, manager = i18n::file_manager()),
                        Err(e) => {
                            // No Wayland data-control support: at least the paths as text.
                            log::warn!("copying files failed: {e}");
                            let text: Vec<String> = paths.iter().map(|p| p.display().to_string()).collect();
                            ctx.copy_text(text.join("\n"));
                            t!("toast.copied", count = paths.len())
                        }
                    };
                    let _ = tx.send(message.into_owned());
                    ctx.request_repaint();
                });
            }
            Action::EditTags => {
                // The tag field is in Info: folded away, it comes back.
                if self.layout.details_folded() {
                    self.layout.show_details(true);
                    self.layout.save();
                }
                self.focus_tags = true;
            }
            Action::Trash => self.request_trash(self.selected_paths()),
            Action::InboxDone => self.library.inbox_done(Some(self.selected_paths())),
            Action::SuggestTags => self.suggest_tags(self.selected_paths()),
            Action::PlaceByTag => self.library.place_by_tag(self.selected_paths()),
            Action::MentionInChat => self.mention_in_chat(self.selected_paths()),
            Action::CopyReference => self.copy_references(&self.selected_paths(), ctx),
            Action::PasteFiles(into) => self.paste_files(ctx, into),
            Action::CutFiles => self.cut_files(ctx),
            Action::Unpack => self.unpack_selection(),
            Action::Pack(name) => self.pack_selection(&name),
            Action::AddToArchive(zip) => self.add_selection_to(&zip),
        }
    }

    /// The library the selection is in, and what is selected.
    fn selection_in_library(&self) -> Option<(PathBuf, Vec<PathBuf>)> {
        let paths = self.selected_paths();
        let root = self.config.library_roots.iter().find(|r| paths.first().is_some_and(|p| p.starts_with(r)))?;
        Some((root.clone(), paths))
    }

    /// Unpacks the selected archives into folders named after them, beside them (the archives
    /// stay), as one change of the history.
    fn unpack_selection(&mut self) {
        let Some((root, paths)) = self.selection_in_library() else { return };
        let mut ops = Vec::new();
        let mut dir = None;
        for path in &paths {
            match archives::plan_unpack(&root, path) {
                Ok((target, payload)) => {
                    dir.get_or_insert_with(|| payload.lands_in(path));
                    ops.extend(archives::to_ops(&target, &payload));
                }
                Err(e) => {
                    self.toast(
                        t!("toast.archive_failed", name = listing::file_name(path), error = e.to_string()).into_owned(),
                    );
                    return;
                }
            }
        }
        let Some(dir) = dir else { return };
        let title = match paths.as_slice() {
            [one] => t!("archive.journal_unpack", name = listing::file_name(one)),
            _ => t!("archive.journal_unpack_many", count = paths.len()),
        };
        self.library.archive(title.into_owned(), ops, root, dir);
    }

    /// Packs the selection into a new ZIP called `name` beside it.
    fn pack_selection(&mut self, name: &str) {
        let Some((root, paths)) = self.selection_in_library() else { return };
        match archives::plan_pack(&root, &paths, name) {
            Ok((target, payload)) => {
                let dir = payload.lands_in(&target.path);
                let zip = match &payload.op {
                    archives::ArchiveOp::Pack { to, .. } => listing::file_name(to),
                    _ => name.to_owned(),
                };
                let title = t!("archive.journal_pack", name = zip).into_owned();
                self.library.archive(title, archives::to_ops(&target, &payload), root, dir);
            }
            Err(e) => self.toast(t!("toast.archive_failed", name = name, error = e.to_string()).into_owned()),
        }
    }

    /// Adds the selection to the ZIP `zip` (at its top).
    fn add_selection_to(&mut self, zip: &Path) {
        let Some((root, paths)) = self.selection_in_library() else { return };
        self.add_to_archive(&root, zip, "", &paths);
    }

    fn add_to_archive(&mut self, root: &Path, zip: &Path, prefix: &str, files: &[PathBuf]) {
        let name = listing::file_name(zip);
        match archives::plan_add(root, zip, prefix, files) {
            Ok((target, payload)) => {
                let dir = payload.lands_in(&target.path);
                let title = t!("archive.journal_add", name = name, count = files.len()).into_owned();
                self.library.archive(title, archives::to_ops(&target, &payload), root.to_path_buf(), dir);
            }
            Err(e) => self.toast(t!("toast.archive_failed", name = name, error = e.to_string()).into_owned()),
        }
    }

    /// The ZIP of the library that is open (or the folder inside it), which pasted files are
    /// added to: (the ZIP, the folder inside it).
    fn paste_archive(&self) -> Option<(PathBuf, String)> {
        let current = self.nav.current();
        if archive::is_archive_file(current) {
            return (archives::is_zip(current) && self.in_library(current))
                .then(|| (current.to_path_buf(), String::new()));
        }
        let (zip, member) = archive::split(current)?;
        (archives::is_zip(&zip) && self.in_library(&zip)).then_some((zip, member))
    }

    /// Ctrl+X: the selection goes on the clipboard like a copy, and the next paste moves it.
    fn cut_files(&mut self, ctx: &egui::Context) {
        let paths = self.selected_paths();
        if let Some(why) = actions::trash_blocked(&paths) {
            if !why.is_empty() {
                self.toast(why);
            }
            return;
        }
        self.set_cut(paths.clone());
        let (tx, ctx) = (self.messages.0.clone(), ctx.clone());
        std::thread::spawn(move || {
            if let Err(e) = actions::copy_files(&paths, true) {
                log::warn!("cutting files to the clipboard failed: {e}");
                let text: Vec<String> = paths.iter().map(|p| p.display().to_string()).collect();
                ctx.copy_text(text.join("\n"));
            }
            let _ = tx.send(t!("toast.files_cut", count = paths.len()).into_owned());
            ctx.request_repaint();
        });
    }

    fn set_cut(&mut self, paths: Vec<PathBuf>) {
        self.gallery.cut = paths.clone();
        self.cut = paths;
    }

    /// Pasted files go into the folder shown: a real folder (not a list), or a ZIP of the
    /// library, which they are added to.
    fn can_paste(&self) -> bool {
        let current = self.nav.current();
        matches!(self.view, View::Folder | View::Flatten { .. })
            && ((meshgrove_core::archive::split(current).is_none()
                && !meshgrove_core::archive::is_archive_file(current)
                && current.is_dir())
                || self.paste_archive().is_some())
    }

    /// Copies the files on the clipboard into `into` (a folder entry) or the folder shown, as a
    /// change of the history. The clipboard is read on a thread: another program answers it.
    fn paste_files(&mut self, ctx: &egui::Context, into: Option<usize>) {
        let into = into.and_then(|i| self.entries().get(i)).map(|e| e.path.clone());
        // Into a ZIP: the folder inside it under the pointer, or the one that is open.
        let zip = match &into {
            Some(p) if !p.is_dir() => {
                archive::split(p).filter(|(zip, _)| archives::is_zip(zip) && self.in_library(zip))
            }
            Some(_) => None,
            None => self.paste_archive(),
        };
        if let Some((zip, prefix)) = zip {
            self.paste_into_archive(ctx, zip, prefix);
            return;
        }
        let dir = match into {
            Some(path) if path.is_dir() => path,
            _ if self.can_paste() => self.nav.current().to_path_buf(),
            _ => return,
        };
        if meshgrove_core::fsinfo::is_read_only(&dir) {
            self.toast(t!("toast.paste_read_only").into_owned());
            return;
        }
        let root = self.config.library_roots.iter().find(|r| dir.starts_with(r)).cloned();
        // The clipboard as text (the paste event): the fallback where its files cannot be read.
        let text = ctx.input(|i| {
            i.events.iter().find_map(|e| if let egui::Event::Paste(t) = e { Some(t.clone()) } else { None })
        });
        let (applier, messages, ctx) = (self.library.applier(), self.messages.0.clone(), ctx.clone());
        let cut = self.cut.clone();
        std::thread::spawn(move || {
            let (mut files, mut moving) = actions::clipboard_files(text.as_deref());
            if files.is_empty() && !cut.is_empty() {
                // Nothing readable on the clipboard (X11, a menu paste): what was cut here.
                files = cut.clone();
            }
            // Cut in Meshgrove, and nothing else copied since: the paste moves.
            moving |= !cut.is_empty() && files.len() == cut.len() && cut.iter().all(|c| files.contains(c));
            let plan = copies::plan(&files, root.as_deref().unwrap_or(&dir), &dir, moving);
            if plan.items.is_empty() {
                let message = if files.is_empty() {
                    t!("toast.paste_nothing", manager = i18n::file_manager())
                } else {
                    t!("toast.paste_nothing_done", skipped = plan.skipped.len())
                };
                let _ = messages.send(message.into_owned());
                ctx.request_repaint();
                return;
            }
            let (to, count) = (listing::file_name(&dir), plan.items.len());
            let title = if moving {
                t!("cut.journal_title", to = to, count = count)
            } else {
                t!("copy.journal_title", to = to, count = count)
            };
            applier.copy_files(plan, title.into_owned(), root.is_some());
        });
    }

    /// Adds the files on the clipboard to the ZIP that is open, below the folder inside it that
    /// is open. Cut files are not moved: an archive takes copies.
    fn paste_into_archive(&mut self, ctx: &egui::Context, zip: PathBuf, prefix: String) {
        let Some(root) = self.config.library_roots.iter().find(|r| zip.starts_with(r)).cloned() else { return };
        let text = ctx.input(|i| {
            i.events.iter().find_map(|e| if let egui::Event::Paste(t) = e { Some(t.clone()) } else { None })
        });
        let (applier, messages, ctx) = (self.library.applier(), self.messages.0.clone(), ctx.clone());
        let cut = self.cut.clone();
        std::thread::spawn(move || {
            let (mut files, moving) = actions::clipboard_files(text.as_deref());
            if files.is_empty() && !cut.is_empty() {
                files = cut.clone();
            }
            let was_cut =
                moving || (!cut.is_empty() && files.len() == cut.len() && cut.iter().all(|c| files.contains(c)));
            let name = listing::file_name(&zip);
            let message = if files.is_empty() {
                t!("toast.paste_nothing", manager = i18n::file_manager()).into_owned()
            } else if was_cut {
                t!("toast.paste_into_archive_cut").into_owned()
            } else {
                match archives::plan_add(&root, &zip, &prefix, &files) {
                    Ok((target, payload)) => {
                        let dir = payload.lands_in(&target.path);
                        let title = t!("archive.journal_add", name = name, count = files.len()).into_owned();
                        applier.archive(title, archives::to_ops(&target, &payload), root, dir);
                        return;
                    }
                    Err(e) => t!("toast.archive_failed", name = name, error = e.to_string()).into_owned(),
                }
            };
            let _ = messages.send(message);
            ctx.request_repaint();
        });
    }

    fn request_trash(&mut self, paths: Vec<PathBuf>) {
        match actions::trash_blocked(&paths) {
            None => self.trash_confirm = Some(paths),
            Some(reason) if !reason.is_empty() => self.toast(reason),
            Some(_) => {}
        }
    }

    fn apply_settings(&mut self, changes: Vec<SettingsChange>) {
        for change in changes {
            match change {
                change @ (SettingsChange::InstallPlugin(_)
                | SettingsChange::PickPlugin
                | SettingsChange::PickTheme
                | SettingsChange::PickBackground
                | SettingsChange::PickFolder(_)
                | SettingsChange::OpenPluginFolder
                | SettingsChange::PluginEnabled { .. }
                | SettingsChange::PluginGrants { .. }
                | SettingsChange::RemovePlugin(_)) => {
                    #[cfg(feature = "plugins")]
                    if self.plugin_setting(change) {
                        self.reload_plugins();
                    }
                    #[cfg(not(feature = "plugins"))]
                    let _ = change;
                }
                SettingsChange::Language(lang) => {
                    i18n::init(lang.as_deref());
                    self.config.language = lang;
                }
                SettingsChange::UiTheme(theme) => self.set_ui_theme(theme),
                SettingsChange::ImportTheme(file) => match crate::ui::appearance::import(&file) {
                    Ok((id, name)) => {
                        self.settings.themes_changed();
                        self.set_ui_theme(Some(id));
                        self.toast(t!("settings.theme_imported", name = name).into_owned());
                    }
                    Err(e) => self.toast(t!("settings.theme_import_failed", error = e).into_owned()),
                },
                SettingsChange::BackgroundPicture(picture) => self.config.background_picture = picture,
                SettingsChange::BackgroundDim(dim) => self.config.background_dim = dim.min(90),
                SettingsChange::RemoveTheme(id) => match crate::ui::appearance::remove(&id) {
                    Ok(()) => {
                        self.settings.themes_changed();
                        // The one on is gone: Meshgrove's own look takes over.
                        if self.config.ui_theme.as_deref() == Some(id.as_str()) {
                            self.set_ui_theme(None);
                        }
                    }
                    Err(e) => self.toast(e),
                },
                SettingsChange::ProgramIcons(on) => self.config.program_icons = on,
                SettingsChange::TitleBar(title_bar) => {
                    self.config.title_bar = title_bar;
                    let own = crate::ui::appearance::own_title_bar(title_bar);
                    self.egui_ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(!own));
                }
                SettingsChange::UiFont(font) => {
                    self.config.ui_font = font;
                    apply_fonts(&self.egui_ctx, self.config.ui_font.as_deref(), &self.font_previews);
                }
                SettingsChange::AddRoot(path) => {
                    if !self.config.library_roots.contains(&path) {
                        self.config.library_roots.push(path);
                        self.library.set_roots(self.config.library_roots.clone());
                    }
                }
                SettingsChange::RemoveRoot(path) => {
                    self.config.library_roots.retain(|r| r != &path);
                    self.config.ai.libraries.retain(|l| l.root != path); // added again later: hidden from AI
                    self.library.set_roots(self.config.library_roots.clone());
                }
                SettingsChange::Slicers { list, default } => {
                    self.programs.default_slicer = Config::default_slicer_index(&list, default.as_deref());
                    self.programs.slicer_names = list.iter().map(|s| s.name.clone()).collect();
                    self.config.slicers = Some(list.clone());
                    self.config.default_slicer = list.get(self.programs.default_slicer).map(|s| s.name.clone());
                    self.programs.slicers = list;
                    self.menu_for.clear();
                    let name = self
                        .programs
                        .slicers
                        .get(self.programs.default_slicer)
                        .map_or_else(|| t!("settings.slicer_none").into_owned(), |s| s.name.clone());
                    self.toast(t!("toast.slicer_set", name = name).into_owned());
                }
                SettingsChange::Editors { list, default } => {
                    self.programs.default_editor = Config::default_slicer_index(&list, default.as_deref());
                    self.config.editors = Some(list.clone());
                    self.config.default_editor = list.get(self.programs.default_editor).map(|e| e.name.clone());
                    self.programs.editors = list;
                    self.menu_for.clear();
                    let name = self
                        .programs
                        .editors
                        .get(self.programs.default_editor)
                        .map_or_else(|| t!("settings.editor_none").into_owned(), |e| e.name.clone());
                    self.toast(t!("toast.editor_set", name = name).into_owned());
                }
                SettingsChange::Printers { list, default } => {
                    self.config.printers = Some(list);
                    self.config.default_printer = default;
                    self.printers = self.config.printers_in_order();
                    self.gallery.printers = self.printers.clone();
                    if let Some(index) = &mut self.index
                        && let Err(e) = index.set_printers(&self.printers)
                    {
                        log::warn!("printer search filters: {e}");
                    }
                    let name = self
                        .printers
                        .first()
                        .map_or_else(|| t!("settings.printer_none").into_owned(), |p| p.name.clone());
                    self.toast(t!("toast.printer_set", name = name).into_owned());
                }
                SettingsChange::FolderPreviews(fp) => {
                    self.config.folder_previews = fp;
                    self.folder_scan.reset(self.nav.current());
                    self.refresh_gallery(false);
                }
                SettingsChange::LockPanes(locked) => self.config.lock_panes = locked,
                SettingsChange::UpdateCheck(on) => self.config.update_check = on,
                SettingsChange::OpenFiles(open) => self.config.open_files = open,
                SettingsChange::CheckForUpdates => self.updater.request_check(),
                SettingsChange::ShowUpdate => self.updater.show(),
                SettingsChange::FoldForPlugins(on) => self.config.fold_for_plugins = on,
                SettingsChange::AiEnabled(on) => {
                    self.config.ai.enabled = on;
                    if !on && matches!(self.view, View::Review { .. } | View::History { .. }) {
                        self.view = View::Folder;
                        self.on_listing_arrived();
                    }
                }
                SettingsChange::AiConnectApps(on) => self.config.ai.connect_apps = on,
                SettingsChange::AiAutoAccept(on) => {
                    // From now on: what waits already stays for the review.
                    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
                    self.config.ai.auto_accept_since = on.then_some(now.as_secs());
                }
                SettingsChange::AiCrossLibraryMoves(on) => self.config.ai.cross_library_moves = on,
                SettingsChange::AiCloudAsk(on) => self.config.ai.cloud_ask = on,
                SettingsChange::AiReviewButton(on) => self.config.ai.review_button_always = on,
                SettingsChange::AiConnectNow => self.ai_connect.connect_now(),
                SettingsChange::AiLibrary(library) => {
                    match self.config.ai.libraries.iter_mut().find(|l| l.root == library.root) {
                        Some(l) => *l = library,
                        None => self.config.ai.libraries.push(library),
                    }
                }
                SettingsChange::ClearAiData => self.clear_ai_data(),
                SettingsChange::Endpoint(endpoint) => {
                    if endpoint.is_none()
                        && let Some(old) = &self.config.ai.endpoint
                    {
                        crate::assist::secret::forget(&old.base_url);
                    }
                    self.toast(match &endpoint {
                        Some(e) => t!("endpoint.applied", model = e.model.clone()).into_owned(),
                        None => t!("endpoint.removed").into_owned(),
                    });
                    self.config.ai.endpoint = endpoint;
                    self.chat.endpoint_models = None;
                }
                SettingsChange::Assistant(id) => self.set_assistant(id),
                SettingsChange::AutoConnect(value) => self.config.ai.auto_connect = value,
                SettingsChange::AddAgent(agent) => {
                    self.config.ai.agents.push(agent);
                }
                SettingsChange::RemoveAgent(id) => {
                    self.config.ai.agents.retain(|a| a.id != id);
                    if self.config.ai.assistant == id {
                        self.config.ai.assistant.clear();
                        self.stop_agent();
                    }
                }
                SettingsChange::EndpointKey { url, key } => {
                    let kept = crate::assist::secret::store(&url, &key);
                    if let Some(e) = self.config.ai.endpoint.as_mut().filter(|e| e.base_url == url) {
                        e.key_in_keyring = matches!(kept, Ok(true));
                    }
                    self.toast(match kept {
                        Ok(true) => t!("endpoint.key_kept").into_owned(),
                        _ => t!("endpoint.key_session").into_owned(),
                    });
                }
                SettingsChange::ShowAiReview => self.show_review(),
                SettingsChange::ShowAiHistory => self.show_history(),
                SettingsChange::Inbox(on) => {
                    self.config.inbox = on;
                    if !on && matches!(self.view, View::Inbox { .. }) {
                        self.view = View::Folder;
                        self.on_listing_arrived();
                    }
                }
                SettingsChange::ImportFolders(folders) => {
                    self.config.import.folders = folders;
                    self.import.scans.clear();
                    self.start_import_scan();
                }
                SettingsChange::ImportTarget { library, landing } => {
                    self.config.import.library = library;
                    self.config.import.landing = landing;
                    self.import.scans.clear(); // whose names are taken depends on the landing folder
                    self.start_import_scan();
                }
                SettingsChange::ImportAtStart(choice) => self.config.import.at_start = choice,
                SettingsChange::ImportArchives(choice) => self.config.import.archives = choice,
                SettingsChange::Placement(on) => self.config.placement.enabled = on,
                SettingsChange::FolderRules(rules) => self.config.placement.rules = rules,
                SettingsChange::PlacementOrder(order) => self.config.placement.order = order,
                SettingsChange::SpaceMouse(config) => self.config.spacemouse = config,
                SettingsChange::FreeOrbit(on) => self.config.free_orbit = on,
                SettingsChange::Filament(filament) => {
                    self.config.filament = filament;
                    meshgrove_core::config::set_filament(filament);
                }
                SettingsChange::ColoredTags(colored) => {
                    self.config.colored_tags = colored;
                    self.tag_style.colored = colored;
                    self.gallery.tag_style = self.tag_style.clone();
                }
                SettingsChange::TileTagLook { count, style } => {
                    self.config.tile_tag_count = count;
                    self.config.tile_tags = style;
                }
                SettingsChange::TileLayout(layout) => self.config.tile_layout = layout,
                SettingsChange::TileSize(size) => {
                    // Saved later, like the slider in the status bar: it changes on every frame of a drag.
                    self.config.tile_size = size;
                    continue;
                }
                SettingsChange::FlatTagList(flat) => self.config.flat_tag_list = flat,
                SettingsChange::RecentPrints(keep) => {
                    self.config.recent_prints = keep;
                    self.library.list(ListOp::KeepRecent(usize::from(keep)));
                }
                SettingsChange::IdleTagChips(on) => self.config.tag_chips_idle = on,
                SettingsChange::Suggestions(group, list) => {
                    match group {
                        Group::Themes => self.config.themes = list,
                        Group::Properties => self.config.properties = list,
                        _ => self.config.states = list,
                    }
                    self.tag_style.themes = self.config.themes();
                    self.tag_style.properties = self.config.properties();
                    self.tag_style.states = self.config.states();
                    self.gallery.tag_style = self.tag_style.clone();
                }
                SettingsChange::ResetLayout => self.layout.reset(),
                SettingsChange::DoubleClick(action) => self.config.double_click = action,
                SettingsChange::DuplicatesKeep(keep) => {
                    self.config.duplicates_keep = keep;
                    // The suggestions follow the setting; what the user chose by hand stays.
                    if matches!(self.view, View::Duplicates { .. }) {
                        self.show_duplicates();
                    }
                }
                SettingsChange::PreviewQuality(quality) => {
                    self.config.preview_quality = quality;
                    self.preview_viewer.set_quality(quality);
                }
                SettingsChange::GltfUnit(unit) => {
                    self.config.gltf_unit = unit;
                    meshgrove_core::config::set_gltf_unit(unit);
                    // New sizes: reload shown glTF models, renew their facts and previews.
                    let is_gltf = |p: &Path| Kind::from_file_name(&listing::file_name(p)) == Kind::Gltf;
                    self.meshes.forget_where(is_gltf);
                    self.library.set_roots(self.config.library_roots.clone());
                    self.refresh_gallery(false);
                    self.menu_for.clear();
                }
                SettingsChange::ModelUnits(units) => match units {
                    ModelUnits::Inches => self.units_confirm = Some(PendingUnits::Files),
                    ModelUnits::Millimetres => self.apply_model_units(units),
                },
                SettingsChange::DisplayUnits(units) => match units {
                    DisplayUnits::Imperial => self.units_confirm = Some(PendingUnits::Display),
                    DisplayUnits::Metric => self.apply_display_units(units),
                },
                SettingsChange::Export(path) => {
                    self.save_note();
                    self.library.export(path);
                }
                SettingsChange::Import(path) => self.library.import(path),
                SettingsChange::OpenBackups => {
                    if let Some(dir) = meshgrove_core::userdata::backup_dir() {
                        let _ = std::fs::create_dir_all(&dir);
                        let _ = actions::open_with_default_app(&dir);
                    }
                }
                SettingsChange::ClearCache => {
                    if let Some(dir) = crate::ui::settings::cache_dir() {
                        for sub in ["thumbs", "step", "extracted"] {
                            let _ = std::fs::remove_dir_all(dir.join(sub));
                        }
                    }
                    self.toast(t!("toast.cache_cleared").into_owned());
                }
            }
            self.save_config();
        }
    }

    /// Puts the interface theme `theme` on (`None`: Meshgrove's own look) and keeps it.
    fn set_ui_theme(&mut self, theme: Option<String>) {
        crate::ui::appearance::apply(&self.egui_ctx, theme.as_deref());
        self.config.ui_theme = theme;
        apply_fonts(&self.egui_ctx, self.config.ui_font.as_deref(), &self.font_previews);
    }

    fn toast(&mut self, message: String) {
        self.toast = Some((message, Instant::now()));
    }

    /// Confirmation dialog for moving files to the trash; the move runs on a thread.
    fn trash_dialog(&mut self, ctx: &egui::Context) {
        let Some(paths) = &self.trash_confirm else { return };
        use crate::ui::dialogs::{self, Dialog, Tone};
        let dialog = Dialog {
            id: "trash-confirm",
            icon: "delete",
            title: &t!("trash.title", count = paths.len()),
            tone: Tone::Danger,
            yes: &t!("trash.confirm"),
            no: &t!("trash.cancel"),
            enter_declines: false,
            cards: 1.5,
        };
        let decision = dialog.show(ctx, true, |ui| {
            for p in paths.iter().take(8) {
                dialogs::entry(ui, &listing::file_name(p));
            }
            if paths.len() > 8 {
                dialogs::quiet(ui, &t!("trash.more", count = paths.len() - 8));
            }
            ui.add_space(4.0);
            dialogs::quiet(ui, &t!("trash.explain"));
        });
        match decision {
            Some(true) => {
                let paths = self.trash_confirm.take().unwrap_or_default();
                self.trash_later(paths);
            }
            Some(false) => self.trash_confirm = None,
            None => {}
        }
    }

    /// Puts `paths` in the trash on a thread, after whatever is on its way there already.
    pub(super) fn trash_later(&mut self, paths: Vec<PathBuf>) {
        self.trash_queue.extend(paths);
        self.start_trash();
    }

    fn start_trash(&mut self) {
        if self.trash_run.is_some() || self.trash_queue.is_empty() {
            return;
        }
        let paths = std::mem::take(&mut self.trash_queue);
        let (tx, rx) = bounded(1);
        let ctx = self.egui_ctx.clone();
        let done = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let order = paths.iter().enumerate().map(|(i, p)| (p.clone(), i)).collect();
        let through = done.clone();
        std::thread::spawn(move || {
            // A few at a time: the view shows how far it got, and what cannot go (a file in
            // use, a drive gone) does not keep the rest from going.
            let mut failed = None;
            for chunk in paths.chunks(TRASH_CHUNK) {
                if let Err(e) = trash::delete_all(chunk) {
                    failed.get_or_insert(e.to_string());
                }
                through.fetch_add(chunk.len(), std::sync::atomic::Ordering::Relaxed);
                ctx.request_repaint();
            }
            let _ = tx.send((paths, failed.map_or(Ok(()), Err)));
            ctx.request_repaint();
        });
        self.trash_run = Some(TrashRun { rx, done, order });
    }

    /// Takes what the 3D mouse did since the last frame and moves the camera of the viewer that
    /// has the focus: the large preview if it is open, else the one in the details pane. The
    /// model windows follow it themselves (`space`).
    fn poll_spacemouse(&mut self, ctx: &egui::Context) {
        self.viewer.set_free_orbit(self.config.free_orbit);
        self.preview_viewer.set_free_orbit(self.config.free_orbit);
        self.viewer.follow_options(&self.printers, &self.config.viewer);
        self.preview_viewer.follow_options(&self.printers, &self.config.viewer);
        self.space = None;
        self.mouse_state = self.spacemouse.snapshot();
        let presses = self.spacemouse.take_presses();
        let config = &self.config.spacemouse;
        // The settings (calibration) read the knob without steering the views behind them.
        if !config.enabled || self.settings.is_open() {
            return;
        }
        let Some(input) = SpaceInput::read(ctx, config, self.mouse_state.raw, presses) else { return };
        if ctx.input(|i| i.viewport().focused == Some(true)) {
            if self.preview_open {
                self.preview_viewer.apply_space(&input);
            } else {
                self.viewer.apply_space(&input);
            }
        }
        self.space = Some(input);
    }

    /// STL, OBJ and PLY are read in this unit from now on: shown models are reloaded, their facts
    /// and previews renewed.
    fn apply_model_units(&mut self, units: ModelUnits) {
        self.config.model_units = units;
        meshgrove_core::config::set_model_units(units);
        let is_raw =
            |p: &Path| matches!(Kind::from_file_name(&listing::file_name(p)), Kind::Stl | Kind::Obj | Kind::Ply);
        self.meshes.forget_where(is_raw);
        self.library.set_roots(self.config.library_roots.clone());
        self.refresh_gallery(false);
        self.menu_for.clear();
    }

    fn apply_display_units(&mut self, units: DisplayUnits) {
        self.config.display_units = units;
        meshgrove_core::config::set_display_units(units);
        self.menu_for.clear();
    }

    /// The question before inches: why metric is easier, and Yes / No.
    fn units_dialog(&mut self, ctx: &egui::Context) {
        let Some(pending) = self.units_confirm else { return };
        use crate::ui::dialogs::{self, Dialog, Tone};
        // Enter and Escape answer No: metric is the safe side.
        let dialog = Dialog {
            id: "units-confirm",
            icon: "dimension",
            title: &t!("units.title"),
            tone: Tone::Warning,
            yes: &t!("units.yes"),
            no: &t!("units.no"),
            enter_declines: true,
            cards: 2.0,
        };
        let decision = dialog.show(ctx, true, |ui| {
            dialogs::say(ui, &t!("units.quote"));
            ui.add_space(6.0);
            dialogs::stress(ui, &t!("units.question"));
        });
        match decision {
            Some(true) => {
                self.units_confirm = None;
                match pending {
                    PendingUnits::Files => self.apply_model_units(ModelUnits::Inches),
                    PendingUnits::Display => self.apply_display_units(DisplayUnits::Imperial),
                }
                self.save_config();
            }
            Some(false) => self.units_confirm = None,
            None => {}
        }
    }

    fn poll_trash(&mut self) {
        let Some(TrashRun { rx, .. }) = &self.trash_run else { return };
        let Ok((paths, result)) = rx.try_recv() else { return };
        self.trash_run = None;
        self.start_trash(); // what came in the meantime
        let message = match &result {
            Ok(()) => t!("toast.trashed", count = paths.len()),
            Err(e) => t!("toast.trash_failed", error = e),
        };
        self.toast(message.into_owned());
        // What is gone, even if moving the rest failed.
        let gone: Vec<PathBuf> = paths.iter().filter(|p| !p.exists()).cloned().collect();
        self.library.changed(paths);
        self.duplicates_due = Some(Instant::now() + Duration::from_secs(2));
        // A search's results, a list and "include subfolders" hold their files themselves:
        // what is gone leaves them here, or it stayed until the view was opened again (and a
        // second try to trash it failed, the file being gone).
        let held = match &mut self.view {
            View::Search(entries) | View::List { entries, .. } | View::Flatten { entries: Some(entries), .. } => {
                entries.retain(|e| !gone.contains(&e.path));
                true
            }
            _ => false,
        };
        match self.view {
            _ if held => self.refresh_gallery(false),
            View::Duplicates { .. } => self.show_duplicates_without(&gone),
            View::Inbox { .. } => self.show_inbox(),
            View::Import { .. } => self.start_import_scan(),
            View::Review { .. } => self.show_review(),
            _ => self.reload(),
        }
    }

    /// The small viewer and the large preview show the same model.
    fn set_viewer_mesh(&mut self, mesh: Option<(std::sync::Arc<meshgrove_render::GpuMesh>, MeshSource)>) {
        self.preview_viewer.set_mesh(mesh.clone());
        self.viewer.set_mesh(mesh);
    }

    /// Keeps the 3D viewer in sync with the selection (debounced, loads run in the mesh store).
    fn update_viewer(&mut self, ctx: &egui::Context) {
        if self.gallery.selected != self.last_selected {
            self.last_selected = self.gallery.selected;
            self.selection_changed = Instant::now();
            self.viewer_plate = None;
        }
        let wanted = self.selected_entry().filter(|e| meshes::viewable(e.kind)).map(|e| (e.path.clone(), e.kind));
        let Some((path, kind)) = wanted else {
            self.set_viewer_mesh(None);
            self.model = ModelStatus::Idle;
            return;
        };
        let waited = self.selection_changed.elapsed();
        if waited < VIEWER_DEBOUNCE {
            ctx.request_repaint_after(VIEWER_DEBOUNCE - waited);
            self.set_viewer_mesh(None);
            self.model = ModelStatus::Loading;
            return;
        }
        match self.meshes.request(&path, kind, self.viewer_plate) {
            MeshState::Loading => {
                self.set_viewer_mesh(None);
                self.model = ModelStatus::Loading;
            }
            MeshState::Growing(mesh) => {
                let source = MeshSource::File { path, kind, plate: self.viewer_plate };
                self.preview_viewer.grow_mesh(mesh.clone(), source.clone());
                self.viewer.grow_mesh(mesh.clone(), source);
                self.model = ModelStatus::Loading;
            }
            MeshState::Failed(e) => {
                let e = e.clone();
                self.set_viewer_mesh(None);
                self.model = ModelStatus::Failed(e);
            }
            MeshState::Ready(loaded) => {
                let loaded = loaded.clone();
                let source = MeshSource::File { path: path.clone(), kind, plate: self.viewer_plate };
                self.set_viewer_mesh(Some((loaded.mesh, source)));
                if self.plates.as_ref().is_none_or(|(p, _)| *p != path) {
                    let textures = loaded
                        .info
                        .plates
                        .iter()
                        .map(|(n, img)| {
                            (*n, ctx.load_texture(format!("plate-{n}"), img.clone(), egui::TextureOptions::LINEAR))
                        })
                        .collect();
                    self.plates = Some((path, textures));
                }
                self.model = ModelStatus::Ready(loaded.info);
            }
        }
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        let typing = ctx.egui_wants_keyboard_input();
        let pressed = |m: Modifiers, k: Key| ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(m, k)));
        // The mouse's back / forward buttons (4 and 5), as in a file manager.
        let (mouse_back, mouse_forward) = ctx.input(|i| {
            (
                i.pointer.button_pressed(egui::PointerButton::Extra1),
                i.pointer.button_pressed(egui::PointerButton::Extra2),
            )
        });
        if mouse_back && !self.preview_open {
            self.leave_search();
            self.nav.back();
        }
        if mouse_forward && !self.preview_open {
            self.leave_search();
            self.nav.forward();
        }
        if pressed(Modifiers::ALT, Key::ArrowLeft) {
            self.leave_search();
            self.nav.back();
        }
        if pressed(Modifiers::ALT, Key::ArrowRight) {
            self.leave_search();
            self.nav.forward();
        }
        if pressed(Modifiers::ALT, Key::ArrowUp) || (!typing && pressed(Modifiers::NONE, Key::Backspace)) {
            self.leave_search();
            self.nav.up();
        }
        if self.preview_open && pressed(Modifiers::NONE, Key::Escape) {
            self.preview_open = false;
        }
        if !typing && pressed(Modifiers::NONE, Key::Space) {
            if self.preview_open {
                self.preview_open = false;
            } else {
                self.open_preview();
            }
        }
        if !typing {
            // The standard views as in the slicers (0–6) and the print bed (B), in the viewer in
            // front: the large preview if it is open, else the one in the preview pane.
            if let Some(index) = ctx.input_mut(crate::ui::viewer::pressed_view) {
                let viewer = if self.preview_open { &mut self.preview_viewer } else { &mut self.viewer };
                viewer.show_preset(index);
            }
            if ctx.input_mut(crate::ui::viewer::pressed_bed) {
                let options = ViewerOptions { bed: !self.config.viewer.bed, ..self.config.viewer.clone() };
                self.set_viewer_options(options);
            }
        }
        if !typing && pressed(Modifiers::NONE, Key::Delete) {
            let paths = self.selected_paths();
            self.request_trash(paths);
        }
        // The history's newest change; a text field keeps these keys for its own undo. egui
        // lets Ctrl+Z match Ctrl+Shift+Z too, so the one with Shift comes first.
        if !typing && (pressed(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z) || pressed(Modifiers::COMMAND, Key::Y)) {
            self.redo_newest();
        }
        if !typing && pressed(Modifiers::COMMAND, Key::Z) {
            self.undo_newest();
        }
        if pressed(Modifiers::COMMAND, Key::Comma) {
            self.settings.open();
        }
        if pressed(Modifiers::COMMAND, Key::Num1) {
            self.config.gallery_view = GalleryView::Grid;
        }
        if pressed(Modifiers::COMMAND, Key::Num2) {
            self.config.gallery_view = GalleryView::List;
        }
        if pressed(Modifiers::NONE, Key::F5) {
            self.reload();
            self.sidebar.refresh();
            match self.view {
                View::Duplicates { .. } => self.show_duplicates(),
                View::List { id, .. } => self.show_list(id, false),
                View::Inbox { .. } => self.show_inbox(),
                View::Import { .. } => self.start_import_scan(),
                View::Review { .. } => self.show_review(),
                View::History { .. } => self.show_history(),
                _ => {}
            }
            // The index too: what the watcher missed (copied on another system, a network share).
            let current = self.nav.current().to_path_buf();
            if matches!(self.view, View::Folder) && self.in_library(&current) {
                self.library.rescan(current, false);
            }
        }
        if pressed(Modifiers::COMMAND | Modifiers::SHIFT, Key::F) {
            self.set_scope(Scope::Library);
            self.focus_search = true;
        }
        if pressed(Modifiers::COMMAND, Key::D) {
            self.toggle_favorite();
        }
        if pressed(Modifiers::COMMAND, Key::F) {
            self.set_scope(Scope::Folder);
            self.focus_search = true;
        }
        if pressed(Modifiers::COMMAND, Key::Plus) || pressed(Modifiers::COMMAND, Key::Equals) {
            self.config.tile_size = (self.config.tile_size + 32.0).min(*TILE_SIZE.end());
        }
        if pressed(Modifiers::COMMAND, Key::Minus) {
            self.config.tile_size = (self.config.tile_size - 32.0).max(*TILE_SIZE.start());
        }
    }

    fn set_scope(&mut self, scope: Scope) {
        if self.scope == scope {
            return;
        }
        self.scope = scope;
        self.scope_before_tags = None; // chosen now, it stays
        match scope {
            Scope::Library => self.search_changed = Some(Instant::now() - SEARCH_DEBOUNCE),
            Scope::Folder => {
                if matches!(self.view, View::Search(_)) {
                    self.view = View::Folder;
                    self.on_listing_arrived();
                } else {
                    self.reapply_filter();
                }
            }
        }
    }

    /// Meshgrove's own title bar, in the theme's colours: the icon, the name and where the window
    /// is, and the window's buttons at the right. Empty space moves the window, a double click
    /// makes it fill the screen and back.
    fn title_bar(&mut self, ui: &mut Ui) {
        let place = self.nav.current().file_name().map(|name| name.to_string_lossy().into_owned());
        let (updater, asked) = (&mut self.updater, self.config.update_check);
        let pill = |ui: &mut Ui, room: egui::Rect| updater.title_pill(ui, room, asked);
        if let Some(action) = crate::ui::appearance::title_bar(ui, self.brand.id(), "Meshgrove", place.as_deref(), pill)
        {
            action.send(ui.ctx());
        }
    }

    /// The update check's question and window; the answer goes into the settings at once.
    fn update_windows(&mut self, ctx: &egui::Context) {
        for event in self.updater.windows(ctx) {
            match event {
                crate::update::Event::Answered(yes) => {
                    self.config.update_check = Some(yes);
                    self.save_config();
                }
                crate::update::Event::Quit => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            }
        }
    }

    fn toolbar(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            let nav_button = |ui: &mut Ui, icon: &str, enabled: bool, tip: std::borrow::Cow<str>| {
                crate::ui::settings_kit::small_if(ui, enabled, icon, &tip).clicked()
            };
            if nav_button(ui, "⬅", self.nav.can_go_back(), t!("nav.back")) {
                self.leave_search();
                self.nav.back();
            }
            if nav_button(ui, "➡", self.nav.can_go_forward(), t!("nav.forward")) {
                self.leave_search();
                self.nav.forward();
            }
            if nav_button(ui, "⬆", self.nav.can_go_up(), t!("nav.up")) {
                self.leave_search();
                self.nav.up();
            }
            if nav_button(ui, "🔄", true, t!("nav.reload")) {
                self.reload();
                self.sidebar.refresh();
            }
            ui.separator();

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if crate::ui::settings_kit::small(ui, "⚙", &t!("settings.open")).clicked() {
                    self.settings.open();
                }
                // Under the desktop's title bar, the update pill stands here.
                if !crate::ui::appearance::own_title_bar(self.config.title_bar) {
                    self.updater.toolbar_pill(ui, self.config.update_check);
                }
                // Only with AI on and something to review (or the review open), unless the
                // settings keep it there always.
                let pending = self.pending_proposals();
                let reviewing = matches!(self.view, View::Review { .. } | View::History { .. });
                if self.reviews() && (pending > 0 || reviewing || self.config.ai.review_button_always) {
                    let label = if pending > 0 { format!("✨ {pending}") } else { "✨".to_owned() };
                    let button = crate::ui::settings_kit::bar_button_if(ui, &label, true, reviewing);
                    if button.on_hover_text(t!("review.open_hint")).clicked() {
                        self.show_review();
                    }
                }
                self.view_menu(ui);
                #[cfg(feature = "plugins")]
                self.plugins_menu(ui);
                self.search_field(ui);
                self.sort_menu(ui);
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    egui::ScrollArea::horizontal().id_salt("breadcrumb").show(ui, |ui| self.breadcrumb(ui));
                });
            });
        });
    }

    /// The sort button next to the search scope: by what, which way, and the files Meshgrove
    /// shows first. Its label says how the gallery is sorted now.
    fn sort_menu(&mut self, ui: &mut Ui) {
        let names = [
            (SortKey::Name, "text", t!("sort.name")),
            (SortKey::Modified, "restore", t!("sort.modified")),
            (SortKey::Size, "scale", t!("sort.size")),
            (SortKey::Type, "component", t!("sort.type")),
        ];
        let current =
            names.iter().find(|(k, _, _)| *k == self.config.sort_by).map(|(_, _, n)| n.clone()).unwrap_or_default();
        let arrow = if self.config.sort_descending { "↓" } else { "↑" };
        let mut changed = false;
        use crate::ui::menus;
        menus::button(ui, &format!("{arrow} {current} ▾"), |ui| {
            menus::heading(ui, &t!("gallery.sort"));
            for (key, icon, name) in names {
                changed |= menus::choice(ui, &mut self.config.sort_by, key, icon, &name);
            }
            // The direction is not one more thing to sort by: a rule keeps it apart.
            menus::separator(ui);
            changed |=
                menus::check(ui, "reorder", &t!("gallery.descending"), &mut self.config.sort_descending).changed();
            menus::separator(ui);
            changed |= menus::check(ui, "mesh_body", &t!("sort.supported_first"), &mut self.config.supported_first)
                .on_hover_text(t!("sort.supported_first_hint"))
                .changed();
        })
        .response
        .on_hover_text(t!("sort.button_hint"));
        if changed {
            self.reapply_filter();
        }
    }

    /// "Ansicht" menu: grid or list, "models only", "include subfolders", the print filter, tile size.
    fn view_menu(&mut self, ui: &mut Ui) {
        let mut changed = false;
        let models_only = self.config.only_models;
        let mut flatten = self.flatten;
        // The review (true) or the history (false), picked in the menu.
        let mut go = None;
        use crate::ui::menus;
        // The menu stays open on clicks inside, so the tile size can be dragged; its rows close
        // it as in the other menus.
        menus::button_staying(ui, &format!("{} ▾", t!("view.menu")), |ui| {
            menus::choice(ui, &mut self.config.gallery_view, GalleryView::Grid, "pattern", &t!("view.grid"));
            menus::choice(ui, &mut self.config.gallery_view, GalleryView::List, "list", &t!("view.list"));
            menus::separator(ui);
            if menus::check(ui, "box", &t!("gallery.only_models"), &mut self.config.only_models).changed() {
                changed = true;
                ui.close();
            }
            let subfolders = menus::check(ui, "folder", &t!("gallery.flatten"), &mut flatten);
            if subfolders.on_hover_text(t!("gallery.flatten_hint")).changed() {
                ui.close();
            }
            menus::separator(ui);
            menus::heading(ui, &t!("print.filter"));
            for (filter, icon, name) in [
                (PrintFilter::All, "dots", t!("print.filter_all")),
                (PrintFilter::Unprinted, "revert", t!("print.filter_unprinted")),
                (PrintFilter::Printed, "activate", t!("print.filter_printed")),
                (PrintFilter::Failed, "status_error", t!("print.filter_failed")),
            ] {
                changed |= menus::choice(ui, &mut self.config.print_filter, filter, icon, &name);
            }
            menus::separator(ui);
            menus::heading(ui, &t!("gallery.tile_size"));
            menus::inset(ui, |ui| {
                let width = ui.available_width();
                crate::ui::settings_kit::slider(ui, &mut self.config.tile_size, TILE_SIZE, width, None);
            });
            menus::separator(ui);
            let mut details = !self.layout.details_folded();
            if menus::check(ui, "canvas", &t!("pane.details_menu"), &mut details).changed() {
                self.layout.show_details(details);
                self.layout.save();
                ui.close();
            }
            // Always reachable from here: the toolbar's button comes and goes with what waits.
            menus::separator(ui);
            if self.reviews() && menus::item(ui, "inspect", &t!("review.menu")) {
                go = Some(true);
            }
            if menus::item(ui, "restore", &t!("review.history")) {
                go = Some(false);
            }
        });
        match go {
            Some(true) => self.show_review(),
            Some(false) => self.show_history(),
            None => {}
        }
        if flatten != self.flatten {
            self.set_flatten(flatten);
        }
        if changed && models_only != self.config.only_models {
            self.refresh_gallery(false); // the folder tiles show models only, too
        } else if changed {
            self.reapply_filter();
        }
    }

    fn set_flatten(&mut self, on: bool) {
        self.flatten = on;
        self.leave_search();
        if on {
            self.start_flatten();
        } else {
            self.flatten_rx = None;
            self.view = View::Folder;
            self.refresh_gallery(true);
        }
    }

    fn search_field(&mut self, ui: &mut Ui) {
        let hint = match self.scope {
            Scope::Folder => t!("search.folder_hint"),
            Scope::Library => t!("search.library_hint"),
        };
        // The kit's search field, with its magnifier.
        let field = crate::ui::settings_kit::fixed_width(ui, 240.0, |ui| {
            solidcraft_ui_kit::search_field(ui, egui::Id::unique("gallery_search"), &mut self.search, &hint)
        });
        if std::mem::take(&mut self.focus_search) {
            field.request_focus();
        }
        let mut changed = field.changed();
        if field.has_focus() && ui.input(|i| i.key_pressed(Key::Escape)) {
            self.search.clear();
            field.surrender_focus();
            changed = true;
        }
        // One toggle: the search looks in this folder, or in the whole library.
        let mut scope = self.scope;
        let options = [
            (Scope::Folder, "scope_folder", t!("search.scope_folder").into_owned()),
            (Scope::Library, "scope_library", t!("search.scope_library").into_owned()),
        ];
        crate::ui::settings_kit::icon_toggle(ui, &mut scope, &options);
        if scope != self.scope {
            self.set_scope(scope);
        }
        if changed {
            match self.scope {
                Scope::Folder => self.reapply_filter(),
                Scope::Library => self.search_changed = Some(Instant::now()),
            }
        }
    }

    fn breadcrumb(&mut self, ui: &mut Ui) {
        match &self.view {
            View::Search(results) => {
                let text = t!("search.results", count = i18n::count(results.len()));
                ui.label(RichText::new(format!("🔍 {text}")).strong());
                if crate::ui::settings_kit::bar_button(ui, &t!("search.close")).clicked() {
                    self.leave_search();
                    self.on_listing_arrived();
                    return;
                }
                if self.index.is_some() {
                    use crate::ui::{menus, settings_kit};
                    menus::button_staying(ui, &t!("lists.save_search"), |ui| {
                        menus::note(ui, &t!("lists.save_search_hint"));
                        let field = menus::inset(ui, |ui| {
                            let width = ui.available_width();
                            settings_kit::text_field(ui, &mut self.new_list_name, &t!("lists.name_hint"), width)
                        });
                        let enter = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                        let named = !self.new_list_name.trim().is_empty();
                        if (menus::item_if(ui, "new", &t!("lists.create"), named, "", false) || enter) && named {
                            let name = std::mem::take(&mut self.new_list_name);
                            self.toast(t!("toast.list_created", list = name).into_owned());
                            self.library.list(ListOp::CreateSmart(name, self.search.clone()));
                            ui.close();
                        }
                    });
                }
                return;
            }
            View::List { id, entries } => {
                let (id, count) = (*id, entries.len());
                if let Some(list) = self.lists.iter().find(|l| l.id == id) {
                    ui.label(RichText::new(format!("{} {}", list_icon(list), list_title(list))).strong());
                }
                ui.weak(t!("lists.count", count = i18n::count(count)));
                if crate::ui::settings_kit::bar_button(ui, &t!("lists.close")).clicked() {
                    self.view = View::Folder;
                    self.on_listing_arrived();
                }
                return;
            }
            View::Flatten { entries, .. } => {
                let text = match entries {
                    Some(e) => t!("gallery.flatten_count", count = i18n::count(e.len())),
                    None => t!("gallery.loading"),
                };
                let label = format!("📂 {text}  ✖");
                if crate::ui::settings_kit::bar_button(ui, &label).on_hover_text(t!("gallery.flatten_off")).clicked() {
                    self.set_flatten(false);
                }
            }
            View::Duplicates { groups, .. } => {
                ui.label(RichText::new(format!("🗐 {}", t!("dupes.title", count = groups.len()))).strong());
                if crate::ui::settings_kit::bar_button(ui, &t!("view.close")).clicked() {
                    self.view = View::Folder;
                    self.on_listing_arrived();
                }
                return;
            }
            View::Inbox { entries, .. } => {
                ui.label(RichText::new(format!("📥 {}", t!("inbox.title", count = entries.len()))).strong());
                if crate::ui::settings_kit::bar_button(ui, &t!("view.close")).clicked() {
                    self.view = View::Folder;
                    self.on_listing_arrived();
                }
                return;
            }
            View::Import { .. } => {
                let count = self.import.importable();
                ui.label(RichText::new(format!("⬇ {}", t!("import.title", count = count))).strong());
                if crate::ui::settings_kit::bar_button(ui, &t!("view.close")).clicked() {
                    self.view = View::Folder;
                    self.on_listing_arrived();
                }
                return;
            }
            View::Review { .. } | View::History { .. } => {
                let title =
                    if matches!(self.view, View::Review { .. }) { t!("review.title") } else { t!("history.title") };
                ui.label(RichText::new(format!("✨ {title}")).strong());
                if crate::ui::settings_kit::bar_button(ui, &t!("view.close")).clicked() {
                    self.view = View::Folder;
                    self.on_listing_arrived();
                }
                return;
            }
            View::Folder => {}
        }
        let current = self.nav.current().to_path_buf();
        let parts: Vec<PathBuf> =
            current.ancestors().map(Path::to_path_buf).collect::<Vec<_>>().into_iter().rev().collect();
        for (i, part) in parts.iter().enumerate() {
            if i > 0 {
                ui.weak("›");
            }
            let name = listing::file_name(part); // roots ("/", "C:\") show as they are
            let last = i + 1 == parts.len();
            if ui
                .add(Button::new(if last { RichText::new(name).strong() } else { RichText::new(name) }).frame(false))
                .clicked()
                && !last
            {
                self.navigate(part.clone());
            }
        }
    }

    fn status_bar(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            let entries = self.entries();
            let models = entries.iter().filter(|e| e.kind.is_model()).count();
            ui.label(t!(
                "status.items",
                shown = i18n::count(self.gallery.shown_count()),
                total = i18n::count(entries.len())
            ));
            ui.separator();
            ui.label(t!("status.models", count = i18n::count(models)));
            #[cfg(feature = "plugins")]
            self.plugin_jobs_status(ui);
            let (done, total) = self.thumbs.progress();
            let rate = self.rate.sample(done);
            if total > 0 && done < total {
                ui.separator();
                crate::ui::settings_kit::bar(ui, 120.0, done as f32 / total as f32);
                ui.label(t!("status.thumbs", done = i18n::count(done), total = i18n::count(total)));
                if rate > 0.0 {
                    ui.weak(t!("status.rate", rate = format!("{rate:.0}")));
                }
            }
            if let Some((message, at)) = &self.toast
                && at.elapsed() < Duration::from_secs(6)
            {
                ui.separator();
                ui.label(RichText::new(message).color(ui.visuals().selection.stroke.color));
                ui.ctx().request_repaint_after(Duration::from_secs(1));
            }
            if let Some(err) = &self.config_error {
                ui.separator();
                ui.colored_label(ui.visuals().warn_fg_color, t!("error.config", error = err));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                // Preview size, as in a file manager's status bar (also Ctrl + mouse wheel over the files).
                crate::ui::settings_kit::slider(ui, &mut self.config.tile_size, TILE_SIZE, 120.0, None)
                    .on_hover_text(t!("gallery.tile_size"));
                ui.weak("🔍");
                ui.separator();
                // One toggle: the files as a grid of tiles, or as a list.
                let options = [
                    (GalleryView::Grid, "grid", t!("view.grid_hint").into_owned()),
                    (GalleryView::List, "view_list", t!("view.list_hint").into_owned()),
                ];
                crate::ui::settings_kit::icon_toggle(ui, &mut self.config.gallery_view, &options);
                ui.separator();
                ui.weak(t!("status.gpu", name = self.gpu_name));
                ui.separator();
                self.library_status(ui);
            });
        });
    }

    fn library_status(&self, ui: &mut Ui) {
        if self.config.library_roots.is_empty() {
            return;
        }
        let status = self.library.status();
        if let Some(error) = &status.error {
            ui.colored_label(ui.visuals().error_fg_color, t!("library.error", error = error));
            return;
        }
        let c = status.counts;
        if c.processed < c.processable {
            ui.weak(t!("library.processing", done = i18n::count(c.processed), total = i18n::count(c.processable)));
        }
        ui.weak(t!("library.files", files = i18n::count(c.files), models = i18n::count(c.models)));
        if status.scanning {
            crate::ui::loading::mark(ui).on_hover_text(t!("library.scanning"));
        }
    }

    fn central(&mut self, ui: &mut Ui, rs: &egui_wgpu::RenderState) {
        let message = match (&self.view, &self.nav.listing) {
            (View::Folder, Listing::Loading) | (View::Flatten { entries: None, .. }, _) => {
                // Large, as nothing else is in the files area yet; smaller only where that is.
                let side = ui.available_size().min_elem().min(132.0);
                ui.centered_and_justified(|ui| {
                    crate::ui::loading::mark_sized(ui, side).on_hover_text(t!("gallery.loading"))
                });
                return;
            }
            (View::Folder, Listing::Error(e)) => Some(t!("error.read_dir", error = e).into_owned()),
            // At the start the index is opened once the library's folders were looked through,
            // which takes a while on a large library: say that, not "not available".
            (View::Search(results), _)
                if results.is_empty()
                    && self.index.is_none()
                    && !self.index_missing
                    && !self.config.library_roots.is_empty() =>
            {
                ui.vertical_centered(|ui| {
                    ui.add_space((ui.available_height() * 0.4).max(0.0));
                    crate::ui::loading::mark_sized(ui, 3.0 * ui.spacing().interact_size.y);
                    ui.weak(t!("search.opening"));
                });
                return;
            }
            (View::Search(results), _) if results.is_empty() => {
                Some(if self.index.is_none() { t!("search.unavailable") } else { t!("search.none") }.into_owned())
            }
            (
                View::Duplicates { .. }
                | View::Inbox { .. }
                | View::Import { .. }
                | View::Review { .. }
                | View::History { .. },
                _,
            ) => None,
            (View::List { id, entries }, _) if entries.is_empty() => {
                let kind = self.lists.iter().find(|l| l.id == *id).map(|l| l.kind);
                Some(
                    match kind {
                        Some(ListKind::Favorites) => t!("lists.favorites_empty"),
                        Some(ListKind::Recent) => t!("lists.recent_empty"),
                        _ => t!("lists.empty"),
                    }
                    .into_owned(),
                )
            }
            _ if self.entries().is_empty() => Some(t!("gallery.empty").into_owned()),
            _ => None,
        };
        if let Some(message) = message {
            ui.centered_and_justified(|ui| ui.weak(message));
            return;
        }
        let zoom = ui.input(|i| i.zoom_delta());
        if zoom != 1.0 && ui.rect_contains_pointer(ui.max_rect()) {
            self.config.tile_size = (self.config.tile_size * zoom).clamp(*TILE_SIZE.start(), *TILE_SIZE.end());
        }
        if let View::Import { entries, groups } = &self.view {
            let libraries: Vec<(PathBuf, String)> =
                self.config.library_roots.iter().map(|r| (r.clone(), listing::file_name(r))).collect();
            let shown = import_view::Shown {
                libraries: &libraries,
                library: self.config.import_root(),
                landing: self.config.landing_name(),
                archives: self.config.import.archives,
                scanning: self.import.scanning(),
                ai: self.import_ai(),
            };
            let action = import_view::show(ui, entries, groups, &self.gallery, &shown);
            self.import_action(action);
            return;
        }
        if let View::Inbox { entries, groups } = &self.view {
            let ai = self.chat_available();
            let placement = self.config.placement.enabled;
            let action = inbox_view::show(ui, entries, groups, &self.gallery, &self.menu, ai, placement);
            self.inbox_action(ui.ctx(), action);
            return;
        }
        if let View::Review { entries, batches } = &mut self.view {
            let applying = self.library.status().applying;
            let tags = (&self.tag_style, self.all_tags.as_slice());
            let action = review_view::show(ui, entries, batches, &self.gallery, tags, applying);
            self.review_action(action);
            return;
        }
        if let View::History { changes } = &self.view {
            let action = review_view::show_history(ui, changes);
            self.history_action(action);
            return;
        }
        if let View::Duplicates { entries, groups, ignored, archives, twins } = &self.view {
            let prefer_packed = self.config.duplicates_keep == DuplicatesKeep::Packed;
            let cleanup = self.trash_run.as_ref().map(|run| duplicates::Cleanup {
                done: run.done.load(std::sync::atomic::Ordering::Relaxed),
                order: &run.order,
            });
            let shown = duplicates::Shown {
                ignored: *ignored,
                show_ignored: self.dupes_show_ignored,
                archives,
                twins,
                prefer_packed,
                show_archive_groups: self.dupes_show_archive_groups,
                cleanup,
            };
            let action = duplicates::show(ui, entries, groups, &shown, &self.gallery);
            self.dupes_action(action);
            return;
        }
        // Whether pasting is on follows the view, not only the selection.
        self.menu.can_paste = self.can_paste();
        let entries = view_entries(&self.view, &self.nav);
        let output = match self.config.gallery_view {
            GalleryView::Grid => self.gallery.show(ui, entries, self.config.tile_size, &self.thumbs, &self.menu),
            GalleryView::List => self.gallery.show_list(
                ui,
                entries,
                self.config.tile_size,
                &self.thumbs,
                &self.menu,
                ListSettings {
                    columns: &mut self.config.list_columns,
                    sort: self.config.sort_by,
                    descending: self.config.sort_descending,
                },
            ),
        };
        if let Some(action) = output.action {
            self.handle_action(ui.ctx(), action);
        }
        self.turntable.show(ui, output.hovered, output.viewport, &mut self.meshes, rs, &self.renderer);
    }
}

static PREVIEW_BACKDROP: std::sync::LazyLock<egui::Id> =
    std::sync::LazyLock::new(|| egui::Id::unique("preview_backdrop"));
static PREVIEW_PANEL: std::sync::LazyLock<egui::Id> = std::sync::LazyLock::new(|| egui::Id::unique("preview_panel"));

impl App {
    fn pane_places(&mut self, ui: &mut Ui) {
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
        let searched = if matches!(self.view, View::Search(_)) { query::parse(&self.search).tags } else { Vec::new() };
        // A search for one of several tags (`tag:a,b`) stays one when tags are added in the sidebar.
        let tags_any = matches!(searched.as_slice(), [one] if one.len() > 1);
        let active_tags: Vec<String> = searched.into_iter().flatten().collect();
        let info = LibraryInfo {
            tags: &self.all_tags,
            duplicate_groups: self.duplicate_groups,
            showing_duplicates: matches!(self.view, View::Duplicates { .. }),
            inbox: self.config.inbox.then_some(self.inbox_count),
            showing_inbox: matches!(self.view, View::Inbox { .. }),
            import: (!self.config.import.folders.is_empty()).then(|| self.import.importable()),
            showing_import: matches!(self.view, View::Import { .. }),
            lists: &self.lists,
            showing_list: match self.view {
                View::List { id, .. } => Some(id),
                _ => None,
            },
            active_tags: &active_tags,
            tags_any,
            has_index: self.index.is_some(),
            tag_style: &self.tag_style,
            flat_tags: self.config.flat_tag_list,
            ai_lists: self.chat_available() && self.index.is_some(),
            recent: self.config.recent_prints > 0,
        };
        match self.sidebar.show(ui, &self.config, self.nav.current(), info) {
            Some(SidebarAction::Navigate(path)) => self.navigate(path),
            Some(SidebarAction::AddRoot(path)) => self.add_library_folder(path),
            Some(SidebarAction::Rescan(path)) => self.library.rescan(path, true),
            Some(SidebarAction::Fold(key)) => {
                let folded = &mut self.config.sidebar_collapsed;
                match folded.iter().position(|f| *f == key) {
                    Some(i) => _ = folded.remove(i),
                    None => folded.push(key),
                }
                self.save_config();
            }
            Some(SidebarAction::RemoveRoot(path)) => {
                self.config.library_roots.retain(|r| r != &path);
                self.config.ai.libraries.retain(|l| l.root != path);
                self.save_config();
                self.library.set_roots(self.config.library_roots.clone());
            }
            Some(SidebarAction::SearchTags(tags, any)) => self.search_library(query::tag_search(&tags, any)),
            Some(SidebarAction::ShowDuplicates) => self.show_duplicates(),
            Some(SidebarAction::ShowInbox) => self.show_inbox(),
            Some(SidebarAction::ShowImport) => {
                self.show_import();
                self.start_import_scan();
            }
            Some(SidebarAction::OpenList(id)) => self.show_list(id, true),
            Some(SidebarAction::CreateList(kind, name)) => {
                self.toast(t!("toast.list_created", list = name).into_owned());
                self.library.list(ListOp::Create(kind, name, Vec::new()));
            }
            Some(SidebarAction::ListFromDescription(description, print)) => {
                self.list_from_description(description, print);
            }
            Some(SidebarAction::RenameList(id, name)) => self.library.list(ListOp::Rename(id, name)),
            Some(SidebarAction::DeleteList(id)) => self.library.list(ListOp::Delete(id)),
            Some(SidebarAction::TagColor(tag, color)) => self.library.list(ListOp::TagColor(tag, color)),
            Some(SidebarAction::ArchiveList(id, archived)) => {
                let message = if archived { t!("toast.list_finished") } else { t!("toast.list_reopened") };
                self.toast(message.into_owned());
                self.library.list(ListOp::Archive(id, archived));
            }
            Some(SidebarAction::ExportList(id, format)) => self.export_list(id, format),
            None => {}
        }
    }

    fn details_context<'a>(&'a mut self, rs: &'a egui_wgpu::RenderState, focus_tags: bool) -> DetailsContext<'a> {
        let entries = view_entries(&self.view, &self.nav);
        let entry = self.gallery.selected.and_then(|i| entries.get(i));
        let thumb = self.gallery.selected.and_then(|i| self.gallery.thumb(i));
        let picked = self.gallery.selection();
        let selection = (picked.len(), picked.iter().filter_map(|&i| entries.get(i)).map(|e| e.size).sum());
        // On a shown print list: its name and the selected file's copies.
        let on_list = match (&self.view, entry) {
            (View::List { id, .. }, Some(e)) => self
                .lists
                .iter()
                .find(|l| l.id == *id && l.kind == ListKind::Print)
                .zip(self.gallery.list_counts_of(&e.path))
                .map(|(list, (wanted, done))| (list.name.as_str(), wanted, done)),
            _ => None,
        };
        let checks_coming = self.index.is_some() && self.menu_for.first().is_some_and(|p| self.in_library(p));
        let ai_tags = self.endpoint_available() && self.chat_sees(&self.menu_for);
        DetailsContext {
            entry,
            selection,
            tags: TagEditor {
                ai: ai_tags.then(|| self.ai_tags.for_paths(&self.menu_for)),
                can_add_folder: matches!(self.view, View::Folder) && !self.in_library(self.nav.current()),
                enabled: self.menu.can_tag,
                on_selection: &self.selection_tags,
                all: &self.all_tags,
                input: &mut self.tag_input,
                focus: focus_tags,
                idle_chips: self.config.tag_chips_idle,
            },
            note: NoteEditor { enabled: self.menu.can_tag, text: &mut self.note_input, mixed: self.note_mixed },
            printers: &self.printers,
            slicers: SlicerList { names: &self.programs.slicer_names, default: self.programs.default_slicer },
            editors: EditorList { programs: &self.programs.editors, default: self.programs.default_editor },
            plugin_openers: &self.menu.plugin_openers,
            lists: ListsOfSelection { lists: &self.selection_lists, favorite: self.menu.favorite },
            print: PrintInfo { enabled: self.menu.can_tag, status: &self.selection_print, on_list },
            tag_style: &self.tag_style,
            thumb,
            model: &self.model,
            checks: (self.selection_checks.as_ref(), checks_coming),
            plates: self.plates.as_ref().map_or(&[][..], |(_, p)| p.as_slice()),
            viewer: &mut self.viewer,
            text: &mut self.text,
            render_state: rs,
            renderer: &self.renderer,
        }
    }

    /// The large model view over (almost) the whole window; click outside, Esc or Space closes it.
    /// At first only the model shows; ☰ adds the file name, the viewer's tools and the hints.
    fn preview_overlay(&mut self, ctx: &egui::Context, rs: &egui_wgpu::RenderState) {
        if !self.preview_open {
            return;
        }
        let Some(name) =
            self.selected_entry().filter(|e| meshes::viewable(e.kind)).map(|e| listing::file_name(&e.path))
        else {
            self.preview_open = false;
            return;
        };
        let controls = self.config.preview_controls;
        self.preview_viewer.set_tools(controls);
        let mut toggle_controls = false;
        let screen = ctx.content_rect();
        let mut close = false;
        egui::Area::new(*PREVIEW_BACKDROP).order(egui::Order::Foreground).fixed_pos(screen.min).show(ctx, |ui| {
            let response = ui.allocate_rect(screen, egui::Sense::click());
            ui.painter().rect_filled(screen, 0.0, egui::Color32::from_black_alpha(190));
            close |= response.clicked();
        });
        let panel = screen.shrink(20.0);
        let mut message = None;
        egui::Area::new(*PREVIEW_PANEL).order(egui::Order::Foreground).fixed_pos(panel.min).show(ctx, |ui| {
            egui::Frame::new()
                .fill(ui.visuals().panel_fill)
                .corner_radius(8.0)
                .stroke(ui.visuals().widgets.noninteractive.bg_stroke)
                .inner_margin(10.0)
                .show(ui, |ui| {
                    ui.set_min_size(panel.size() - egui::vec2(20.0, 20.0));
                    ui.set_max_size(panel.size() - egui::vec2(20.0, 20.0));
                    if controls {
                        ui.horizontal(|ui| {
                            ui.add(egui::Label::new(RichText::new(name).heading().strong()).truncate());
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if crate::ui::settings_kit::small(ui, "✖", &t!("preview.close")).clicked() {
                                    close = true;
                                }
                            });
                        });
                    }
                    let hint = if controls { ui.text_style_height(&egui::TextStyle::Small) + 6.0 } else { 0.0 };
                    let mut size = ui.available_size();
                    size.y = (size.y - hint).max(80.0);
                    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
                    match &self.model {
                        ModelStatus::Loading if !self.preview_viewer.has_mesh() => {
                            child.centered_and_justified(|ui| crate::ui::loading::mark_sized(ui, 44.0));
                        }
                        ModelStatus::Failed(e) => {
                            child.centered_and_justified(|ui| ui.colored_label(ui.visuals().error_fg_color, e));
                        }
                        _ => message = self.preview_viewer.ui(&mut child, rs, &self.renderer),
                    }
                    let corner =
                        egui::Rect::from_min_size(rect.right_top() + egui::vec2(-30.0, 2.0), egui::vec2(28.0, 24.0));
                    let tip = if controls { t!("preview.controls_hide") } else { t!("preview.controls_show") };
                    let look = solidcraft_ui_kit::Button::Normal;
                    toggle_controls = solidcraft_ui_kit::button_at(ui, "preview-controls", corner, "☰", look)
                        .on_hover_text(tip)
                        .clicked();
                    if controls {
                        ui.add(egui::Label::new(RichText::new(t!("preview.hint")).weak()).truncate());
                    }
                });
        });
        if let Some(message) = message {
            self.toast(message);
        }
        if toggle_controls {
            self.config.preview_controls = !controls;
            self.save_config();
        }
        if close {
            self.preview_open = false;
        }
    }

    fn apply_details_output(&mut self, out: DetailsOutput) {
        if out.add_folder {
            self.add_library_folder(self.nav.current().to_path_buf());
        }
        if out.toggle_favorite {
            self.toggle_favorite();
        }
        if let Some(id) = out.open_list {
            self.show_list(id, true);
        }
        if let Some(result) = out.print {
            self.record_print(self.selected_paths(), result);
        }
        if out.undo_print {
            self.toast(t!("toast.print_undone").into_owned());
            self.library.list(ListOp::UndoPrint(self.selected_paths()));
        }
        if let (Some(quantity), Some(list)) = (out.quantity, self.current_print_list()) {
            self.library.list(ListOp::Quantity(list.id, self.selected_paths(), quantity));
        }
        if out.clicked_plate.is_some() {
            self.viewer_plate = out.clicked_plate;
        }
        if let Some(tag) = out.add_tag {
            self.library.tag(self.menu_for.clone(), tag);
        }
        if out.ai_tags {
            self.ask_tag_candidates(false);
        }
        if let Some(tag) = out.remove_tag {
            self.library.untag(self.menu_for.clone(), tag);
        }
        if out.note_changed {
            self.note_edited = Some(Instant::now());
        }
        if let Some(message) = out.message {
            self.toast(message);
        }
        if let Some(index) = out.open_in_slicer {
            self.open_in_slicer_with(self.selected_paths(), index);
        }
        if let Some(index) = out.open_in_editor {
            self.open_in_editor_with(self.selected_paths(), index);
        }
        if let Some(id) = out.open_with_plugin {
            #[cfg(feature = "plugins")]
            {
                let paths = self.selected_paths();
                self.open_with_plugin(&id, &paths);
            }
            #[cfg(not(feature = "plugins"))]
            let _ = id;
        }
        if let Some(path) = out.open_file
            && let Err(e) = actions::open_with_default_app(&path)
        {
            log::warn!("cannot open {}: {e}", path.display());
        }
    }
}

/// Three dots centred in the pane's header bar; dragging them moves the pane like its tab does.
/// Returns whether a drag started on them.
fn grip_handle(ui: &Ui) -> bool {
    const BAR: f32 = PANE_BAR;
    let pane = ui.max_rect();
    if pane.width() < 200.0 {
        return false;
    }
    let bar = egui::Rect::from_center_size(egui::pos2(pane.center().x, pane.top() - BAR / 2.0), egui::vec2(36.0, BAR));
    // The pane's Ui is clipped to the pane, so paint and listen on the whole screen instead.
    let ctx = ui.ctx();
    let (hovered, pressed) =
        ctx.input(|i| (i.pointer.hover_pos().is_some_and(|p| bar.contains(p)), i.pointer.primary_pressed()));
    // The theme's inks: quiet at rest, the text's under the pointer; the line is its border.
    let t = crate::ui::appearance::tokens();
    let color = if hovered { t.text } else { t.text_dim };
    if hovered {
        ctx.set_cursor_icon(egui::CursorIcon::Grab);
    }
    let painter = egui::Painter::new(ctx.clone(), ui.layer_id(), ctx.content_rect());
    let line = egui::Stroke::new(1.0, t.border);
    painter.hline(pane.x_range(), pane.top() - 0.5, line);
    for i in -1..=1 {
        painter.circle_filled(bar.center() + egui::vec2(i as f32 * 6.0, 0.0), 1.5, color);
    }
    hovered && pressed
}

/// Where a tab finds the number of tabs in its header.
fn tab_count_id(tile: egui_tiles::TileId) -> egui::Id {
    egui::Id::unique(("pane-tab-count", tile))
}

/// Where the tag list is kept between runs (a small file in the cache folder).
fn saved_tags_path() -> Option<PathBuf> {
    Some(crate::ui::settings::cache_dir()?.join("tags.json"))
}

/// The tags and their counts as Meshgrove last saw them; none on a first run or when the file
/// cannot be read.
fn load_saved_tags() -> Vec<(String, usize)> {
    saved_tags_path()
        .and_then(|path| std::fs::read(path).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// Keeps the tag list for the next start. Written beside itself first and then renamed, so a
/// crash in between leaves the old list. A test run leaves the user's file alone.
fn save_tags(tags: &[(String, usize)]) {
    if crate::screenshot::leaves_settings_alone() {
        return;
    }
    let Some(path) = saved_tags_path() else { return };
    let Ok(bytes) = serde_json::to_vec(tags) else { return };
    let beside = path.with_extension("json.new");
    let written = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(&beside, bytes))
        .and_then(|()| std::fs::rename(&beside, &path));
    if let Err(e) = written {
        log::warn!("the tag list for the next start was not saved: {e}");
    }
}

/// The height of a pane's header: the kit's controls fit in it.
const PANE_BAR: f32 = 28.0;

/// Draws the panes of the dockable layout with the app's state.
struct PaneHost<'a> {
    app: &'a mut App,
    rs: &'a egui_wgpu::RenderState,
    /// Panes can only be resized: nothing to drag, and single panes have no header.
    locked: bool,
    reset: bool,
    /// Preview and Info are folded away; the button beside the files' tabs was clicked.
    details_folded: bool,
    toggle_details: bool,
}

impl PaneHost<'_> {
    /// What a pane shows.
    fn pane_body(&mut self, ui: &mut Ui, pane: &mut Pane, margin: egui::Margin, rs: &egui_wgpu::RenderState) {
        egui::Frame::new().inner_margin(margin).show(ui, |ui| match pane {
            Pane::Places => self.app.pane_places(ui),
            Pane::Files => self.app.central(ui, rs),
            Pane::Preview => {
                let cx = self.app.details_context(rs, false);
                let out = details::preview(ui, cx);
                self.app.apply_details_output(out);
            }
            Pane::Info => {
                let focus = std::mem::take(&mut self.app.focus_tags);
                let cx = self.app.details_context(rs, focus);
                let out = details::info(ui, cx);
                self.app.apply_details_output(out);
            }
            Pane::Chat => self.app.chat_pane(ui),
            #[cfg(feature = "plugins")]
            Pane::Plugin { plugin, panel } => self.app.plugin_pane(ui, rs, plugin, panel),
            #[cfg(not(feature = "plugins"))]
            Pane::Plugin { .. } => {
                ui.weak(t!("plugins.not_in_build"));
            }
        });
    }
}

impl egui_tiles::Behavior<Pane> for PaneHost<'_> {
    fn pane_ui(&mut self, ui: &mut Ui, _tile_id: egui_tiles::TileId, pane: &mut Pane) -> egui_tiles::UiResponse {
        let rs = self.rs;
        let grip = !self.locked && grip_handle(ui);
        // The pane is drawn where it is on its way to its place after a change of the layout.
        let place = ui.max_rect();
        let shown = self.app.layout.slide.rect(pane, place, ui.input(|i| i.time));
        let gliding = shown != place;
        if gliding {
            ui.ctx().request_repaint();
        }
        // The margins the side and central panels had before the panes.
        let margin = if *pane == Pane::Files { egui::Margin::same(8) } else { egui::Margin::symmetric(8, 2) };
        // Always in a Ui of its own, so what the pane remembers (scrolling) stays with it while it glides.
        let body = egui::UiBuilder::new().id_salt("pane").max_rect(shown);
        ui.scope_builder(body, |ui| {
            ui.shrink_clip_rect(shown);
            if gliding {
                // Over the panes it passes.
                ui.painter().rect_filled(shown, 0.0, ui.visuals().panel_fill);
            }
            if *pane == Pane::Files {
                let app = &mut *self.app;
                let picture = app.config.background_picture.as_deref();
                let dim = f32::from(app.config.background_dim.min(90)) / 100.0;
                if let Some(error) = app.background.paint(ui.painter(), shown, picture, dim) {
                    app.toast(t!("settings.background_unreadable", error = error).into_owned());
                }
            }
            self.pane_body(ui, pane, margin, rs);
        });
        if grip { egui_tiles::UiResponse::DragStarted } else { egui_tiles::UiResponse::None }
    }

    /// When a pane is dragged: where it lands glows, as in LightGrove.
    fn paint_drag_preview(
        &self,
        _visuals: &egui::Visuals,
        painter: &egui::Painter,
        parent_rect: Option<egui::Rect>,
        preview_rect: egui::Rect,
    ) {
        let accent = crate::ui::appearance::tokens().accent;
        if let Some(parent) = parent_rect {
            // The group it joins.
            let stroke = egui::Stroke::new(1.0, accent.gamma_multiply(0.35));
            painter.rect_stroke(parent, 2.0, stroke, egui::StrokeKind::Inside);
        }
        crate::ui::appearance::glow(painter, preview_rect.shrink(2.0), accent);
    }

    /// The dragged pane's name beside the pointer (a pane's tile is its group of tabs, which
    /// has no name of its own).
    fn drag_ui(&mut self, tiles: &egui_tiles::Tiles<Pane>, ui: &mut Ui, tile_id: egui_tiles::TileId) {
        let mut tile = tile_id;
        let title = loop {
            match tiles.get(tile) {
                Some(egui_tiles::Tile::Pane(pane)) => break self.tab_title_for_pane(pane),
                Some(egui_tiles::Tile::Container(container)) => {
                    let front = match container {
                        egui_tiles::Container::Tabs(tabs) => tabs.active,
                        _ => None,
                    };
                    match front.or_else(|| container.children().next().copied()) {
                        Some(child) => tile = child,
                        None => return,
                    }
                }
                None => return,
            }
        };
        let accent = crate::ui::appearance::tokens().accent;
        egui::Frame::popup(ui.style()).stroke(egui::Stroke::new(1.0, accent)).show(ui, |ui| ui.label(title));
    }

    /// A pane's tab in the theme's colours: its name, heavier on the tab in front; a quiet fill
    /// under the pointer; the accent's line under the one in front where several share a
    /// header; and the kit's ✕ on a tab that closes.
    fn tab_ui(
        &mut self,
        tiles: &mut egui_tiles::Tiles<Pane>,
        ui: &mut Ui,
        id: egui::Id,
        tile_id: egui_tiles::TileId,
        state: &egui_tiles::TabState,
    ) -> egui::Response {
        use solidcraft_ui_kit as sc;
        let t = crate::ui::appearance::tokens();
        let title = self.tab_title_for_tile(tiles, tile_id);
        let font =
            if state.active { sc::type_face::semibold(t.font_label) } else { egui::FontId::proportional(t.font_label) };
        let galley = title.into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, font);
        let (margin, cross) = (t.space_8, t.space_16);
        let width = galley.size().x + 2.0 * margin + if state.closable { t.space_4 + cross } else { 0.0 };
        let (_, rect) = ui.allocate_space(egui::vec2(width, ui.available_height()));
        let draggable = self.is_tile_draggable(tiles, tile_id);
        let sense = if draggable { egui::Sense::click_and_drag() } else { egui::Sense::click() };
        let mut response = ui.interact(rect, id, sense);
        if draggable {
            response = response.on_hover_cursor(egui::CursorIcon::Grab);
        }
        response.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), state.active, galley.text())
        });
        // A gap stands where a dragged tab was.
        if ui.is_rect_visible(rect) && !state.is_being_dragged {
            // How many tabs share this header, as the header's right end noted it last frame:
            // the header itself is out of `tiles` while its tabs are drawn.
            let several = ui.data(|d| d.get_temp::<usize>(tab_count_id(tile_id))).is_some_and(|n| n > 1);
            let hot = response.hovered();
            if hot && !state.active {
                ui.painter().rect_filled(rect.shrink2(egui::vec2(1.0, 3.0)), t.radius_sm, t.hover);
            }
            let ink = if state.active || hot { t.text } else { t.text_dim };
            let at = egui::Align2::LEFT_CENTER.align_size_within_rect(galley.size(), rect.shrink(margin)).min;
            ui.painter().galley(at, galley, ink);
            if state.active && several {
                let line = egui::Stroke::new(2.0, t.accent);
                ui.painter().hline((rect.left() + margin)..=(rect.right() - margin), rect.bottom() - 3.0, line);
            }
            if state.closable {
                let place = egui::Align2::RIGHT_CENTER
                    .align_size_within_rect(egui::vec2(cross, cross), rect.shrink2(egui::vec2(t.space_6, 0.0)));
                let button = ui
                    .interact(place, ui.auto_id_with("tab_close_btn"), egui::Sense::click_and_drag())
                    .on_hover_cursor(egui::CursorIcon::Default);
                button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), "Close"));
                if button.hovered() {
                    ui.painter().rect_filled(place, t.radius_sm, t.hover);
                }
                let ink = if button.hovered() { t.text } else { t.text_dim };
                sc::icons::paint_ink(ui.painter(), place.shrink(3.0), "close", ink);
                if (button.clicked() || response.clicked_by(egui::PointerButton::Middle))
                    && self.on_tab_close(tiles, tile_id)
                {
                    tiles.remove(tile_id);
                }
            }
        }
        self.on_tab_button(tiles, tile_id, response)
    }

    fn tab_bar_height(&self, _style: &egui::Style) -> f32 {
        PANE_BAR
    }

    /// The headers stand on the theme's header colour, with its border under them.
    fn tab_bar_hline_stroke(&self, _visuals: &egui::Visuals) -> egui::Stroke {
        egui::Stroke::new(1.0, crate::ui::appearance::tokens().border)
    }

    fn tab_bar_color(&self, _visuals: &egui::Visuals) -> egui::Color32 {
        crate::ui::appearance::tokens().panel_header
    }

    fn tab_title_for_pane(&mut self, pane: &Pane) -> egui::WidgetText {
        #[cfg(feature = "plugins")]
        if let Pane::Plugin { plugin, panel } = pane
            && let Some(open) = self.app.plugins.find(plugin, panel)
        {
            let busy = if open.busy || !open.jobs.is_empty() { " ⏳" } else { "" };
            return format!("{}{busy}", open.title).into();
        }
        pane.title().into()
    }

    /// Plugin panels close with their tab (their state is kept for the next time).
    fn is_tab_closable(&self, tiles: &egui_tiles::Tiles<Pane>, tile_id: egui_tiles::TileId) -> bool {
        matches!(tiles.get(tile_id), Some(egui_tiles::Tile::Pane(Pane::Plugin { .. })))
    }

    fn on_tab_close(&mut self, tiles: &mut egui_tiles::Tiles<Pane>, tile_id: egui_tiles::TileId) -> bool {
        #[cfg(feature = "plugins")]
        if let Some(egui_tiles::Tile::Pane(Pane::Plugin { plugin, panel })) = tiles.get(tile_id) {
            self.app.plugins.close(plugin, panel);
        }
        #[cfg(not(feature = "plugins"))]
        let _ = (tiles, tile_id);
        true
    }

    fn is_tile_draggable(&self, _tiles: &egui_tiles::Tiles<Pane>, _tile_id: egui_tiles::TileId) -> bool {
        !self.locked
    }

    /// Stacked panes keep their tabs when locked, or one of them could not be reached any more.
    fn is_tab_bar_visible(&self, _tile_id: egui_tiles::TileId, tabs: &egui_tiles::Tabs) -> bool {
        !self.locked || tabs.children.len() > 1
    }

    fn simplification_options(&self) -> egui_tiles::SimplificationOptions {
        egui_tiles::SimplificationOptions { all_panes_must_have_tabs: true, ..Default::default() }
    }

    fn top_bar_right_ui(
        &mut self,
        tiles: &egui_tiles::Tiles<Pane>,
        ui: &mut Ui,
        _tile_id: egui_tiles::TileId,
        tabs: &egui_tiles::Tabs,
        _scroll_offset: &mut f32,
    ) {
        // For the tabs, next frame: how many of them share this header.
        ui.data_mut(|d| {
            for &child in &tabs.children {
                d.insert_temp(tab_count_id(child), tabs.children.len());
            }
        });
        let holds_files =
            tabs.children.iter().any(|&c| matches!(tiles.get(c), Some(egui_tiles::Tile::Pane(Pane::Files))));
        if !holds_files {
            return;
        }
        // Right to left: folding comes first, next to the details it folds.
        let (fold, hint) =
            if self.details_folded { ("«", t!("pane.details_show")) } else { ("»", t!("pane.details_hide")) };
        // The kit's small buttons, as in the toolbar.
        if crate::ui::settings_kit::small(ui, fold, &hint).clicked() {
            self.toggle_details = true;
        }
        if crate::ui::settings_kit::small(ui, "↺", &t!("pane.reset")).clicked() {
            self.reset = true;
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let rs = frame.wgpu_render_state().expect("wgpu renderer").clone();
        crate::startup::frame_begins(&ctx, &rs.device);
        crate::ui::appearance::follow_system(&ctx);
        let _language = crate::ui::appearance::language();
        if self.nav.poll() {
            self.on_listing_arrived();
        }
        self.poll_flatten();
        self.poll_import_scan();
        self.poll_trash();
        while let Ok(message) = self.messages.1.try_recv() {
            self.toast(message);
        }
        self.library_events();
        self.detect_agents();
        self.poll_agents();
        let want = self.config.ai.enabled && self.config.ai.connect_apps;
        if let Some(names) = self.ai_connect.tick(want) {
            self.toast(t!("ai_connect.connected", names = names.join(", ")).into_owned());
        }
        if self.ai_connect.busy() {
            ctx.request_repaint_after(Duration::from_millis(200));
        }
        self.updater.tick(&ctx, self.config.update_check == Some(true));
        self.poll_spacemouse(&ctx);
        self.update_selection_facts();
        self.refresh_marks();
        if self.gallery.layout != self.config.tile_layout {
            self.gallery.layout = self.config.tile_layout.clone();
        }
        self.gallery.tile_tag_count = usize::from(self.config.tile_tag_count);
        // Dots only say something in colour.
        self.gallery.tag_dots = self.config.tile_tags == TileTags::Dots && self.config.colored_tags;
        self.update_duplicates();
        self.trash_dialog(&ctx);
        self.units_dialog(&ctx);
        self.receive_thumbnails(&ctx);
        self.poll_checks();
        self.recount_inbox();
        self.watch_proposals(&ctx);
        self.poll_chat();
        self.poll_tag_candidates();
        self.chat_confirm_modal(&ctx);
        self.ask_windows(&ctx);
        self.update_windows(&ctx);
        #[cfg(feature = "plugins")]
        {
            self.poll_plugins();
            self.plugin_prompt_modal(&ctx);
            self.folder_pick_modal(&ctx);
        }
        let chat = self.chat_available();
        self.layout.show_chat(chat);
        // Which programs there are, for the places that show their own icons beside their names.
        crate::ui::program_icons::publish(
            self.programs.slicers.iter().chain(&self.programs.editors),
            self.config.program_icons,
        );
        self.shortcuts(&ctx);
        if let Some(changed) = self.search_changed {
            if changed.elapsed() >= SEARCH_DEBOUNCE {
                self.search_changed = None;
                if self.scope == Scope::Library {
                    self.run_search();
                }
            } else {
                ctx.request_repaint_after(SEARCH_DEBOUNCE);
            }
        }
        if let Some(edited) = self.note_edited {
            if edited.elapsed() >= NOTE_DEBOUNCE {
                self.save_note();
            } else {
                ctx.request_repaint_after(NOTE_DEBOUNCE);
            }
        }
        if self.folder_scan.poll() {
            self.scan_pending = true;
        }
        if self.scan_pending {
            // Several folders finish close together: redraw them in one go.
            if self.scan_refreshed.elapsed() >= Duration::from_millis(300) {
                self.scan_pending = false;
                self.scan_refreshed = Instant::now();
                self.refresh_gallery(false);
            } else {
                ctx.request_repaint_after(Duration::from_millis(300));
            }
        }
        self.meshes.begin_frame();
        self.update_viewer(&ctx);
        let selected = self.selected_entry().cloned();
        self.text.follow(selected.as_ref(), &ctx);
        let pending_proposals = self.pending_proposals();
        if let Some(hook) = &mut self.screenshot {
            let view = hook.view.clone().unwrap_or_default();
            match view.split_once(':').unwrap_or((&view, "")) {
                ("settings", category) => {
                    hook.view = None;
                    self.settings.open_at(category);
                }
                ("duplicates", _) if self.index.is_some() && self.duplicate_groups > 0 => {
                    hook.view = None;
                    self.show_duplicates();
                }
                ("inbox", _) if self.index.is_some() && self.inbox_count > 0 => {
                    hook.view = None;
                    self.show_inbox();
                }
                ("import", _) if !self.import.scans.is_empty() => {
                    hook.view = None;
                    self.show_import();
                }
                ("review", _) if self.index.is_some() && pending_proposals > 0 => {
                    hook.view = None;
                    self.show_review();
                }
                ("history", _) if self.index.is_some() => {
                    hook.view = None;
                    self.show_history();
                }
                // The folder chooser a plugin's panel asks for, with no plugin behind it.
                #[cfg(feature = "plugins")]
                ("folder_pick", _) => {
                    hook.view = None;
                    self.ask_folder("demo", "demo", "demo".to_owned(), None);
                }
                _ => {}
            }
            let hook = self.screenshot.as_mut().expect("checked above");
            if hook.flatten && !matches!(self.nav.listing, Listing::Loading) {
                hook.flatten = false;
                self.set_flatten(true);
            }
            let hook = self.screenshot.as_mut().expect("checked above");
            if let Some(query) = hook.search.take() {
                self.scope = Scope::Library;
                self.search = query;
                self.search_changed = Some(Instant::now());
            }
            hook.tick(&ctx);
        }

        let own_title_bar = crate::ui::appearance::own_title_bar(self.config.title_bar);
        if own_title_bar {
            self.title_bar(ui);
        }
        egui::Panel::top("toolbar").show(ui, |ui| {
            ui.add_space(3.0);
            self.toolbar(ui);
            ui.add_space(2.0);
        });
        egui::Panel::bottom("status").show(ui, |ui| self.status_bar(ui));

        let fill = ui.visuals().panel_fill;
        self.layout.apply_focus();
        self.layout.follow_plugins(self.config.fold_for_plugins);
        egui::CentralPanel::default().frame(egui::Frame::NONE.fill(fill)).show(ui, |ui| {
            let details_folded = self.layout.details_folded();
            let mut tree = std::mem::replace(&mut self.layout.tree, Tree::empty(egui::Id::unique("layout")));
            self.layout.slide.begin(crate::ui::layout::shape(&tree), ui.input(|i| i.time));
            let locked = self.config.lock_panes;
            let mut host = PaneHost { app: self, rs: &rs, locked, reset: false, details_folded, toggle_details: false };
            tree.ui(&mut host, ui);
            let (reset, toggle) = (host.reset, host.toggle_details);
            self.layout.tree = tree;
            self.layout.drawn();
            if toggle {
                self.layout.show_details(details_folded);
                self.layout.save();
            }
            if reset {
                self.layout.reset();
            } else if ctx.input(|i| i.pointer.any_released()) {
                // Moving a pane or a divider ends with the button let go.
                self.layout.save();
            }
        });

        self.preview_overlay(&ctx, &rs);
        // What the user changed in a viewer's menus goes to the settings, for all of them.
        if let Some(options) = self.viewer.take_options().or_else(|| self.preview_viewer.take_options()) {
            self.set_viewer_options(options);
        }

        let info = AppInfo {
            gpu: &self.gpu_name,
            db_path: &self.db_path,
            mouse: &self.mouse_state,
            render: (&rs, &self.renderer),
            tag_style: &self.tag_style,
            ai_connect: (self.ai_connect.armed(), self.ai_connect.busy()),
            agents: self.agents.as_ref(),
            tags: &self.all_tags,
            #[cfg(feature = "plugins")]
            plugins: self.plugins.rows(),
            #[cfg(not(feature = "plugins"))]
            plugins: &[],
            update: self.updater.info(),
        };
        let changes = self.settings.show(
            &ctx,
            &self.config,
            (&self.programs.slicers, self.programs.default_slicer),
            (&self.programs.editors, self.programs.default_editor),
            (&self.printers, 0),
            info,
        );
        self.apply_settings(changes);
        // The families the open font list shows in themselves, loaded as it scrolls.
        if self.settings.font_previews() != &self.font_previews {
            self.font_previews = self.settings.font_previews().clone();
            apply_fonts(&ctx, self.config.ui_font.as_deref(), &self.font_previews);
        }
        self.show_model_windows(&ctx, &rs);
        if own_title_bar {
            // Without the desktop's frame the window is resized at its edges by Meshgrove.
            solidcraft_ui_kit::window_chrome::resize_zones(ui);
        }
        startup::first_frame();
    }

    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        // The desktop took the press that started a move or resize of the window from Meshgrove's
        // own title bar (X11 never sends its release).
        solidcraft_ui_kit::window_chrome::release_press_taken_by_os(ctx, raw);
        if let Some(hook) = &mut self.screenshot {
            hook.inject(raw);
        }
    }

    fn on_exit(&mut self) {
        self.shutdown_chat();
        #[cfg(feature = "plugins")]
        self.plugins.save_all();
        self.layout.save();
        self.save_note();
        self.library.flush(Duration::from_secs(3));
        self.save_config();
        // Last: the new version after an update, once everything is saved.
        self.updater.relaunch_now();
    }
}

/// Borrows only the view and the navigator, so other fields stay free for mutation.
fn view_entries<'a>(view: &'a View, nav: &'a Navigator) -> &'a [Entry] {
    match view {
        View::Folder => nav.entries(),
        View::Search(entries) => entries,
        View::Flatten { entries, .. } => entries.as_deref().unwrap_or(&[]),
        View::Duplicates { entries, .. } => entries,
        View::List { entries, .. } => entries,
        View::Inbox { entries, .. } => entries,
        View::Import { entries, .. } => entries,
        View::Review { entries, .. } => entries,
        View::History { .. } => &[],
    }
}

/// Lists files can be put on from the menus: hand-made, not archived, not the favourites or
/// the last prints.
/// The files of a duplicate group that are not kept.
fn dupe_others(group: &GroupInfo, entries: &[Entry]) -> Vec<PathBuf> {
    group.range.clone().filter(|&i| i != group.keep).map(|i| entries[i].path.clone()).collect()
}

/// Why a group's extra copies cannot be trashed: inside an archive (named, with a pointer to the
/// archive's own row above), or on a read-only drive.
fn blocked_by(group: &GroupInfo, entries: &[Entry]) -> Option<String> {
    let others = dupe_others(group, entries);
    let reason = actions::trash_blocked(&others)?;
    let packed = others.iter().find_map(|p| meshgrove_core::archive::split(p).map(|(a, _)| a));
    Some(match packed {
        Some(archive) => t!("dupes.blocked_archive", archive = listing::file_name(&archive)).into_owned(),
        None => reason,
    })
}

/// Ticks a duplicate group as fine (or not), remembered by all of its files.
fn pick_dupes(picked: &mut HashSet<PathBuf>, group: &mut GroupInfo, entries: &[Entry], on: bool) {
    group.picked = on;
    for i in group.range.clone() {
        if on {
            picked.insert(entries[i].path.clone());
        } else {
            picked.remove(&entries[i].path);
        }
    }
}

fn menu_lists(lists: &[ListInfo]) -> Vec<(i64, ListKind, String)> {
    lists
        .iter()
        .filter(|l| !matches!(l.kind, ListKind::Favorites | ListKind::Recent) && l.query.is_none() && !l.archived)
        .map(|l| (l.id, l.kind, l.name.clone()))
        .collect()
}

/// The symbol in front of a list's name.
fn list_icon(list: &ListInfo) -> &'static str {
    match list.kind {
        ListKind::Favorites => "★",
        ListKind::Recent => "🕘",
        ListKind::Print => "🖶",
        ListKind::Collection if list.query.is_some() => "🔍",
        ListKind::Collection => "📁",
    }
}

/// A list's name as shown (the favourites and the last prints have a translated one).
fn list_title(list: &ListInfo) -> String {
    match list.kind {
        ListKind::Favorites => t!("lists.favorites").into_owned(),
        ListKind::Recent => t!("lists.recent").into_owned(),
        _ => list.name.clone(),
    }
}

/// Set the interface fonts: the font chosen in the settings (`ui_font`) in front of the desktop's
/// UI font (Noto Sans on KDE) and egui's bundled ones, which stay as fallbacks for the signs it
/// lacks. `previews`: the families the settings' font list shows in themselves.
pub(crate) fn apply_fonts(ctx: &egui::Context, ui_font: Option<&str>, previews: &BTreeSet<String>) {
    use crate::ui::fonts;
    let themed = crate::ui::appearance::themed();
    ctx.set_fonts(fonts::definitions(ui_fonts(), system_font(), fonts::Choice::of(ui_font), themed, previews));
}

/// The desktop's UI font, looked up and read once.
fn system_font() -> Option<std::sync::Arc<egui::FontData>> {
    static SYSTEM: std::sync::OnceLock<Option<std::sync::Arc<egui::FontData>>> = std::sync::OnceLock::new();
    let font = SYSTEM.get_or_init(|| {
        let path = system_ui_font()?;
        let bytes = std::fs::read(&path).ok()?;
        log::info!("UI font: {}", path.display());
        Some(std::sync::Arc::new(egui::FontData::from_owned(bytes)))
    });
    font.clone()
}

/// Looks the desktop's UI font up beside the start of the window and the graphics, so that
/// [`apply_fonts`] finds it there (on Linux the lookup runs a program).
pub(crate) fn warm_fonts() {
    let spawned = std::thread::Builder::new().name("ui-font".into()).spawn(|| drop(system_font()));
    if let Err(e) = spawned {
        log::debug!("the UI font is looked up later: {e}");
    }
}

/// egui's bundled fonts, with Hack last in line for the interface's text too: of them only it
/// has the arrows and triangles the interface uses, which a system font may lack (Windows'
/// Segoe UI). Every sign the interface draws is in one of these, so it shows on every system
/// (the test `every_sign_of_the_interface_is_in_a_bundled_font` keeps it so).
fn ui_fonts() -> egui::FontDefinitions {
    let mut fonts = egui::FontDefinitions::default();
    if let Some(family) = fonts.families.get_mut(&egui::FontFamily::Proportional)
        && !family.iter().any(|f| f == "Hack")
    {
        family.push("Hack".into());
    }
    fonts
}

#[cfg(target_os = "linux")]
fn system_ui_font() -> Option<PathBuf> {
    let out = std::process::Command::new("fc-match").args(["-f", "%{file}", "sans-serif:style=Regular"]).output();
    Some(PathBuf::from(String::from_utf8_lossy(&out.ok()?.stdout).into_owned()))
}

#[cfg(windows)]
fn system_ui_font() -> Option<PathBuf> {
    let font = PathBuf::from(std::env::var_os("WINDIR")?).join("Fonts").join("segoeui.ttf");
    font.is_file().then_some(font)
}

/// macOS ships its UI font (SF Pro) only as a variable font; egui's bundled font stays.
#[cfg(not(any(target_os = "linux", windows)))]
fn system_ui_font() -> Option<PathBuf> {
    None
}

/// Thumbnails per second over the last few seconds, for the status bar.
#[derive(Default)]
struct RateMeter {
    samples: VecDeque<(Instant, usize)>,
}

impl RateMeter {
    fn sample(&mut self, done: usize) -> f32 {
        let now = Instant::now();
        if self.samples.back().is_some_and(|&(_, d)| done < d) {
            self.samples.clear(); // new folder, counter restarted
        }
        if self.samples.back().is_none_or(|&(t, _)| now - t > Duration::from_millis(250)) {
            self.samples.push_back((now, done));
        }
        while self.samples.len() > 2 && now - self.samples[0].0 > Duration::from_secs(3) {
            self.samples.pop_front();
        }
        match (self.samples.front(), self.samples.back()) {
            (Some(&(t0, d0)), Some(&(t1, d1))) if t1 > t0 => (d1 - d0) as f32 / (t1 - t0).as_secs_f32(),
            _ => 0.0,
        }
    }
}

/// The ZIPs in the folder of the first of `paths` that are not among them: (path, name), by name.
fn zips_beside(paths: &[PathBuf]) -> Vec<(PathBuf, String)> {
    let Some(dir) = paths.first().and_then(|p| p.parent()) else { return Vec::new() };
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut zips: Vec<(PathBuf, String)> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| archives::is_zip(p) && p.is_file() && !paths.contains(p))
        .map(|p| {
            let name = listing::file_name(&p);
            (p, name)
        })
        .collect();
    zips.sort_by_key(|z| z.1.to_lowercase());
    zips.truncate(20);
    zips
}

#[cfg(test)]
mod font_tests {
    /// The signs the interface draws (locale texts and string literals of the sources) are all
    /// in egui's bundled fonts, which every system has: a sign only some system font carries
    /// shows as an empty box elsewhere (✧ on Windows did).
    #[test]
    fn every_sign_of_the_interface_is_in_a_bundled_font() {
        use ab_glyph::Font;
        let fonts = super::ui_fonts();
        let chain = &fonts.families[&egui::FontFamily::Proportional];
        let faces: Vec<ab_glyph::FontRef> = chain
            .iter()
            .map(|name| ab_glyph::FontRef::try_from_slice(fonts.font_data[name].bytes()).expect("a font"))
            .collect();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut texts = Vec::new();
        for dir in ["locales", "src"] {
            let mut stack = vec![root.join(dir)];
            while let Some(d) = stack.pop() {
                for entry in std::fs::read_dir(&d).unwrap().flatten() {
                    let p = entry.path();
                    if p.is_dir() {
                        stack.push(p);
                    } else if p.extension().is_some_and(|e| e == "yml" || e == "rs") {
                        texts.push((p.clone(), std::fs::read_to_string(&p).unwrap()));
                    }
                }
            }
        }
        let mut missing = std::collections::BTreeMap::<char, String>::new();
        for (path, text) in &texts {
            for line in text.lines().filter(|l| !l.trim_start().starts_with("//")) {
                // Signs in the interface's texts: what is inside quotes.
                for (i, part) in line.split('"').enumerate() {
                    if i % 2 == 0 {
                        continue;
                    }
                    for ch in part.chars().filter(|c| !c.is_ascii() && !c.is_whitespace()) {
                        if faces.iter().all(|f| f.glyph_id(ch).0 == 0) {
                            missing.entry(ch).or_insert_with(|| path.display().to_string());
                        }
                    }
                }
            }
        }
        let found: Vec<String> = missing.iter().map(|(c, p)| format!("{c} (U+{:04X}) in {p}", *c as u32)).collect();
        assert!(found.is_empty(), "signs no bundled font has:\n{}", found.join("\n"));
    }
}
