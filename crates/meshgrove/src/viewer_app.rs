//! A start with model files alone (the launcher "Meshgrove Viewer", or the settings' choice for
//! models opened from a file manager): each model in a window of its own, the first of them in
//! the program's, and no main window. Nothing of the library runs here (no index, no scan, no
//! thumbnails, no plugins, no AI, no update check) and no settings are written but what the
//! viewers show besides the model (the bed, the compass), read anew and written alone: a main
//! window that is open beside it is left alone.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::Context as _;
use crossbeam_channel::{Receiver, TryRecvError};
use egui::{Ui, ViewportCommand};
use meshgrove_core::config::{Config, ViewerOptions};
use meshgrove_core::listing::{self, Entry};
use meshgrove_core::printer::Printer;
use meshgrove_render::Renderer;

use crate::checker::ShownChecks;
use crate::meshes::{HeadStart, MeshStore};
use crate::screenshot::ScreenshotHook;
use crate::spacemouse::SpaceMouse;
use crate::startup::{self, Programs};
use crate::ui::model_window::{self, ModelWindow, WindowAction, WindowContext};
use crate::ui::viewer::SpaceInput;
use crate::ui::{EditorList, SlicerList, appearance};

/// Shows `files` (models, at least one) and returns once the last of their windows is closed.
/// `graphics` is the device its windows are drawn with, being made.
pub fn run(config: Config, files: Vec<PathBuf>, graphics: Option<startup::Graphics>) -> eframe::Result {
    // The window and the graphics take a moment to start: the first model is read meanwhile.
    let head = files.first().map(|f| HeadStart::of(f));
    let name = files.first().map(|f| listing::file_name(f)).unwrap_or_default();
    let own_title_bar = appearance::own_title_bar(config.title_bar);
    startup::run(
        model_window::viewport(&name, model_window::icon(crate::app_icon), own_title_bar),
        graphics,
        Box::new(move |cc| {
            Ok(Box::new(ViewerApp::new(cc, config, &files, head).map_err(|e| e.into_boxed_dyn_error())?))
        }),
    )
}

/// The search for the slicers, mesh editors and printers the settings do not name. That is so at
/// every start where the main window never wrote any settings, or where no mesh editor is
/// installed. The window does not wait for it, nor for the drive it keeps busy. Only the main
/// window writes down what is found.
enum Search {
    /// Begins once the first frame is on the screen.
    Due,
    Running(Receiver<Config>),
    Over,
}

struct ViewerApp {
    config: Config,
    /// The first is shown in the program's own window, the others beside it.
    windows: Vec<ModelWindow>,
    /// The program's window is titled for this model.
    title: String,
    meshes: MeshStore,
    checks: ShownChecks,
    renderer: Renderer,
    printers: Vec<Printer>,
    programs: Programs,
    search: Search,
    spacemouse: SpaceMouse,
    brand: egui::TextureHandle,
    screenshot: Option<ScreenshotHook>,
}

impl ViewerApp {
    fn new(
        cc: &eframe::CreationContext<'_>,
        config: Config,
        files: &[PathBuf],
        head: Option<HeadStart>,
    ) -> anyhow::Result<ViewerApp> {
        let rs = cc.wgpu_render_state.as_ref().context("eframe was not started with the wgpu renderer")?;
        startup::mark("window and graphics");
        startup::look(&cc.egui_ctx, &config);
        let mut windows: Vec<ModelWindow> =
            files.iter().filter_map(|f| Entry::from_path(f).ok()).map(ModelWindow::new).collect();
        let first = windows.first_mut().context("none of the files can be read")?;
        let mut screenshot = ScreenshotHook::from_env();
        if let Some(hook) = &mut screenshot {
            if !hook.measure.is_empty() {
                first.script_measure(std::mem::take(&mut hook.measure));
            }
            if let Some(view) = hook.window_view.take() {
                first.script_view(&view);
            }
        }
        let title = first.title();
        let renderer = startup::renderer(rs);
        let app = ViewerApp {
            title,
            windows,
            meshes: MeshStore::with_head_start(rs.into(), cc.egui_ctx.clone(), head),
            checks: ShownChecks::start(cc.egui_ctx.clone()),
            renderer,
            printers: startup::printers(&config),
            programs: Programs::of(&config),
            search: if startup::all_named(&config) { Search::Over } else { Search::Due },
            spacemouse: SpaceMouse::start(cc.egui_ctx.clone()),
            brand: startup::brand(&cc.egui_ctx),
            screenshot,
            config,
        };
        startup::mark("viewer set up");
        Ok(app)
    }

    /// Finds the programs and printers the settings do not name, beside the windows; their
    /// buttons are there a moment after the model.
    fn find_unnamed(&mut self, ctx: &egui::Context) {
        // egui may go over a frame twice before it is drawn, the first one above all.
        if ctx.current_pass_index() > 0 {
            return;
        }
        match &self.search {
            Search::Due if startup::first_frame_drawn() => {
                let (found, search) = crossbeam_channel::bounded(1);
                let (mut config, ctx) = (self.config.clone(), ctx.clone());
                let spawned = std::thread::Builder::new().name("printers-programs".into()).spawn(move || {
                    startup::find_unnamed(&mut config);
                    let _ = found.send(config);
                    ctx.request_repaint();
                });
                self.search = match spawned {
                    Ok(_) => Search::Running(search),
                    Err(e) => {
                        log::warn!("no search for programs and printers: {e}");
                        Search::Over
                    }
                };
            }
            Search::Due => ctx.request_repaint(),
            Search::Running(found) => match found.try_recv() {
                Ok(mut config) => {
                    (self.programs, self.printers) = (Programs::of(&config), startup::printers(&config));
                    // What the user switched in a viewer meanwhile stays.
                    config.viewer = std::mem::take(&mut self.config.viewer);
                    (self.config, self.search) = (config, Search::Over);
                    startup::mark("printers and programs found");
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => self.search = Search::Over,
            },
            Search::Over => {}
        }
    }

    /// Does what a window asked for; what to tell the user in that window, if anything.
    fn act(&mut self, action: WindowAction) -> Option<String> {
        match action {
            WindowAction::Open(files) => {
                self.windows.extend(files.iter().filter_map(|f| Entry::from_path(f).ok()).map(ModelWindow::new));
                None
            }
            WindowAction::OpenInSlicer(path, index) => {
                self.programs.open_in_slicer(vec![path], index).map(|(message, _)| message)
            }
            WindowAction::OpenInEditor(path, index) => self.programs.open_in_editor(vec![path], index),
            WindowAction::Message(message) => Some(message),
            WindowAction::ShowInGallery(path) => show_in_gallery(&path)
                .err()
                .map(|e| t!("toast.slicer_failed", name = "Meshgrove", error = e.to_string()).into_owned()),
            // Prints are logged in the library's index, which is not open here (`can_log_prints`).
            WindowAction::Print(..) => None,
            WindowAction::ViewerOptions(options) => {
                remember_viewer_options(&options);
                self.config.viewer = options;
                None
            }
        }
    }
}

/// Writes what the viewers show besides the model into the settings, leaving the rest of the
/// file as it is now (a main window may have changed it meanwhile). Not from a test run.
fn remember_viewer_options(options: &ViewerOptions) {
    if crate::screenshot::leaves_settings_alone() {
        return;
    }
    match Config::load() {
        Ok(mut config) if config.viewer != *options => {
            config.viewer = options.clone();
            if let Err(e) = config.save() {
                log::warn!("could not save settings: {e}");
            }
        }
        Ok(_) => {}
        // A broken file is the main window's to report; it is not written over.
        Err(e) => log::warn!("settings not read, the viewer's options are not kept: {e}"),
    }
}

impl eframe::App for ViewerApp {
    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let rs = frame.wgpu_render_state().expect("wgpu renderer").clone();
        startup::frame_begins(&ctx, &rs.device);
        self.find_unnamed(&ctx);
        appearance::follow_system(&ctx);
        let _language = appearance::language();
        let programs = &self.programs;
        crate::ui::program_icons::publish(programs.slicers.iter().chain(&programs.editors), self.config.program_icons);
        self.meshes.begin_frame();
        let (raw, presses) = (self.spacemouse.snapshot().raw, self.spacemouse.take_presses());
        let knob = &self.config.spacemouse;
        let space = if knob.enabled { SpaceInput::read(&ctx, knob, raw, presses) } else { None };
        if let Some(hook) = &mut self.screenshot {
            hook.tick(&ctx);
        }

        let mut cx = WindowContext {
            meshes: &mut self.meshes,
            checks: &mut self.checks,
            render_state: &rs,
            renderer: &self.renderer,
            printers: &self.printers,
            viewer: &self.config.viewer,
            space: space.as_ref(),
            free_orbit: self.config.free_orbit,
            slicers: SlicerList { names: &programs.slicer_names, default: programs.default_slicer },
            editors: EditorList { programs: &programs.editors, default: programs.default_editor },
            quality: self.config.preview_quality,
            can_log_prints: false,
            icon: model_window::icon(crate::app_icon),
            own_title_bar: appearance::own_title_bar(self.config.title_bar),
            brand: self.brand.id(),
            standalone: true,
        };
        let (mut asked, mut closed) = (Vec::new(), Vec::new());
        for (i, window) in self.windows.iter_mut().enumerate() {
            let mut actions = Vec::new();
            let open = match i {
                0 => window.show_root(ui, &mut cx, &mut actions),
                _ => window.show(&ctx, &mut cx, &mut actions),
            };
            asked.extend(actions.into_iter().map(|action| (i, action)));
            if !open {
                closed.push(i);
            }
        }
        for (i, action) in asked {
            if let Some(message) = self.act(action) {
                self.windows[i].notify(message);
            }
        }
        startup::first_frame();
        if self.windows.first().is_some_and(ModelWindow::growing) {
            startup::first_part();
        }
        if self.windows.first().is_some_and(ModelWindow::loaded) {
            startup::first_model(&ctx);
        }

        // A test run's picture is taken: its close ends the program, whatever is open.
        let finished = self.screenshot.as_ref().is_some_and(ScreenshotHook::finished);
        let own_closed = closed.first() == Some(&0);
        for i in closed.into_iter().rev() {
            self.windows.remove(i);
        }
        match self.windows.first() {
            Some(first) if !finished => {
                if own_closed {
                    // The program's window stays for the next model, whose own window goes
                    // instead: the program ends with the last model.
                    ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                    ctx.request_repaint();
                }
                let title = first.title();
                if title != self.title {
                    ctx.send_viewport_cmd(ViewportCommand::Title(title.clone()));
                    self.title = title;
                }
            }
            _ => ctx.send_viewport_cmd(ViewportCommand::Close),
        }
    }

    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        // As in the main window: the press the desktop took from Meshgrove's own title bar.
        solidcraft_ui_kit::window_chrome::release_press_taken_by_os(ctx, raw);
        if let Some(hook) = &mut self.screenshot {
            hook.inject(raw);
        }
    }
}

/// Starts the main window as a program of its own, at the folder of `path` with it selected:
/// the AppImage this runs from, else this program.
fn show_in_gallery(path: &Path) -> std::io::Result<()> {
    let program = match std::env::var_os("APPIMAGE").filter(|p| !p.is_empty()) {
        Some(appimage) => PathBuf::from(appimage),
        None => std::env::current_exe()?,
    };
    let mut command = Command::new(program);
    // An AppImage's runtime variables of this process are not handed on.
    for var in ["APPDIR", "APPIMAGE", "ARGV0", "OWD"] {
        command.env_remove(var);
    }
    command.arg("--gallery").arg(path).spawn().map(drop)
}
