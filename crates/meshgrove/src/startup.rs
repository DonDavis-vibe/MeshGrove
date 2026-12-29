//! What the main window and a start with model files alone (`viewer_app`) set up alike: the
//! look, and the programs and printers of the settings.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};

use meshgrove_core::config::{Config, Program, Slicer};
use meshgrove_core::listing;
use meshgrove_core::printer::{self, Printer};
use meshgrove_core::{Kind, programs};

use meshgrove_render::{BlockSender, HeadlessRenderer, Renderer};
use winit::dpi::PhysicalSize;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy};
use winit::window::{Window, WindowId};

use crate::actions;
use crate::meshes::Gpu;

static BEGAN: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

/// Starts the clock of [`mark`]: first thing in `main`.
pub fn begin() {
    BEGAN.get_or_init(std::time::Instant::now);
}

/// Notes in the log how long after its start the program got to `what` ("start: first frame
/// after 212 ms"): where a slow start spends its time.
pub fn mark(what: &str) {
    if let Some(began) = BEGAN.get() {
        log::info!("start: {what} after {} ms", began.elapsed().as_millis());
    }
}

/// Windows brings a program into memory as it runs, some 20 KB at a time from all over the file.
/// From an SSD that is nothing. From a hard disk those are hundreds of waits of 10 ms each, and
/// of 50 ms while everything else starts too after booting: many seconds without a window. There
/// the file is read as a whole instead, beside the start.
#[cfg(windows)]
pub mod read_ahead {
    use std::ffi::c_void;
    use std::time::{Duration, Instant};

    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::System::Memory::{PrefetchVirtualMemory, WIN32_MEMORY_RANGE_ENTRY};
    use windows_sys::Win32::System::ProcessStatus::{K32GetModuleInformation, MODULEINFO};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    /// Read at once: long enough that finding the place on the disk hardly counts, short enough
    /// that the rest of the start, which waits for the same disk, gets its turns.
    const PART: usize = 1 << 20;
    /// What one look at the drive reads.
    const PAGE: usize = 4096;
    /// A page from memory takes microseconds and one from an SSD well below a millisecond. A
    /// hard disk needs some 8 ms only to find it.
    const SLOW: Duration = Duration::from_millis(4);

    pub fn start() {
        let read = || {
            let Some((at, len)) = program() else { return };
            let parts = || (0..len).step_by(PART).map(|from| (at.wrapping_byte_add(from), PART.min(len - from)));
            // One page of each part tells whether the drive is slow: some of them are in memory
            // already (what started the program and the virus scanner have read there), and all
            // of them when it ran a moment ago.
            let slow = parts().any(|(part, _)| {
                let began = Instant::now();
                prefetch(part, PAGE);
                began.elapsed() >= SLOW
            });
            if slow {
                parts().for_each(|(part, len)| _ = prefetch(part, len));
                super::mark("program read ahead");
            }
        };
        if let Err(e) = std::thread::Builder::new().name("read-ahead".into()).spawn(read) {
            log::debug!("the program is read as it runs: {e}");
        }
    }

    /// Where this program lies in memory, and its length.
    pub(super) fn program() -> Option<(*mut c_void, usize)> {
        let mut info = MODULEINFO::default();
        // SAFETY: both handles are this process' own and need no closing; `info` is written up
        // to the size given.
        let known = unsafe {
            let program = GetModuleHandleW(std::ptr::null());
            K32GetModuleInformation(GetCurrentProcess(), program, &mut info, size_of::<MODULEINFO>() as u32)
        };
        (known != 0).then_some((info.lpBaseOfDll, info.SizeOfImage as usize))
    }

    /// Has Windows read a piece of this program, if it is not in memory yet, and waits for it.
    /// Says whether Windows did.
    pub(super) fn prefetch(at: *mut c_void, len: usize) -> bool {
        let range = WIN32_MEMORY_RANGE_ENTRY { VirtualAddress: at, NumberOfBytes: len };
        // SAFETY: only a hint on addresses of this process, which changes nothing in them; one
        // that Windows does not want to follow is an error and nothing else.
        unsafe { PrefetchVirtualMemory(GetCurrentProcess(), 1, &range, 0) != 0 }
    }
}

static FRAME_DRAWN: AtomicBool = AtomicBool::new(false);
static MODEL_DRAWN: AtomicBool = AtomicBool::new(false);

/// A frame begins, so what the frame before drew has been handed to the screen: notes once
/// each when that was the first frame and the first frame with the model. Call it first thing
/// in every frame.
pub fn frame_begins(ctx: &egui::Context, device: &wgpu::Device) {
    // egui may go over a frame twice before it is drawn, the first one above all.
    if ctx.current_pass_index() > 0 {
        return;
    }
    #[cfg(windows)]
    curtain::frame(ctx, device);
    #[cfg(not(windows))]
    let _ = device;
    static FRAME: std::sync::Once = std::sync::Once::new();
    static MODEL: std::sync::Once = std::sync::Once::new();
    if FRAME_DRAWN.load(Ordering::Relaxed) {
        FRAME.call_once(|| mark("first frame handed to the screen"));
    }
    if MODEL_DRAWN.load(Ordering::Relaxed) {
        MODEL.call_once(|| mark("first model handed to the screen"));
    }
}

/// The first frame is drawn (the window shows once it is handed to the screen): noted once,
/// call it at the end of every frame.
pub fn first_frame() {
    static NOTED: std::sync::Once = std::sync::Once::new();
    NOTED.call_once(|| {
        mark("first frame drawn");
        FRAME_DRAWN.store(true, Ordering::Relaxed);
    });
}

/// Whether the first frame is drawn. A frame that begins finds it on the screen.
pub fn first_frame_drawn() -> bool {
    FRAME_DRAWN.load(Ordering::Relaxed)
}

/// A part of the first model is drawn, the rest is being read: noted once.
pub fn first_part() {
    static NOTED: std::sync::Once = std::sync::Once::new();
    NOTED.call_once(|| mark("first part of the model drawn"));
}

/// The first model is drawn into a frame: noted once. Asks for one more frame, whose
/// beginning says when this one reached the screen ([`frame_begins`]).
pub fn first_model(ctx: &egui::Context) {
    static NOTED: std::sync::Once = std::sync::Once::new();
    NOTED.call_once(|| {
        mark("first model drawn");
        MODEL_DRAWN.store(true, Ordering::Relaxed);
        ctx.request_repaint();
    });
}

/// The graphics device of the program's windows, made on a thread of its own from the start's
/// first moment: that takes the longest of everything, and the window itself needs it only
/// once the window system has answered and the window is there.
pub struct Graphics(std::thread::JoinHandle<Option<egui_wgpu::WgpuSetupExisting>>);

impl Graphics {
    /// Where one graphics interface is the right one beforehand. Otherwise `None`, and the
    /// device is made after the window, by wgpu's choice (WGPU_BACKEND decides when it is set).
    ///
    /// Windows: DirectX. Left to itself wgpu takes Vulkan there where the driver has it
    /// (NVIDIA's does), which starts some 50 to 150 ms slower on the same card. Linux: Vulkan,
    /// as wgpu would choose.
    pub fn start() -> Option<Graphics> {
        let backends = match () {
            () if std::env::var_os("WGPU_BACKEND").is_some() => return None,
            () if cfg!(windows) => wgpu::Backends::DX12,
            () if cfg!(target_os = "linux") => wgpu::Backends::VULKAN,
            () => return None,
        };
        let make = move || {
            let device = first_choice(&wgpu_setup(), backends);
            mark("graphics device");
            if let Some(made) = &device {
                let renderer = Renderer::for_window(&made.device, &made.adapter);
                *AHEAD.lock().unwrap_or_else(|p| p.into_inner()) = Some((made.device.clone(), renderer));
            }
            device
        };
        std::thread::Builder::new().name("graphics-start".into()).spawn(make).ok().map(Graphics)
    }

    fn join(self) -> Option<egui_wgpu::WgpuSetupExisting> {
        self.0.join().ok()?
    }
}

/// Windows shows a new window empty at first, and for some 200 ms lets it grow and fade in, so
/// that the model is there and cannot be seen well. The program's first window stays behind a
/// curtain instead until its first frame is drawn, and is then there at once. From then on it
/// moves as any other.
#[cfg(windows)]
mod curtain {
    use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
    use std::time::Duration;

    use wgpu::rwh::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Graphics::Dwm::{
        DWMWA_CLOAK, DWMWA_TRANSITIONS_FORCEDISABLED, DWMWINDOWATTRIBUTE, DwmSetWindowAttribute,
    };

    /// The window is there after this time whatever happens (no frame may come for long).
    const AT_THE_LATEST: Duration = Duration::from_millis(1000);

    /// The window behind the curtain, 0 without one.
    static WINDOW: AtomicIsize = AtomicIsize::new(0);

    /// Before the first frame, while `window` is hidden: eframe lets it show once that frame is
    /// sent to the graphics card.
    pub fn close(window: &winit::window::Window) {
        let Ok(RawWindowHandle::Win32(handle)) = window.window_handle().map(|h| h.as_raw()) else { return };
        let handle = handle.hwnd.get();
        let later = move || {
            std::thread::sleep(AT_THE_LATEST);
            open();
            set(handle, DWMWA_TRANSITIONS_FORCEDISABLED, false);
        };
        if std::thread::Builder::new().name("curtain".into()).spawn(later).is_ok() {
            set(handle, DWMWA_TRANSITIONS_FORCEDISABLED, true);
            set(handle, DWMWA_CLOAK, true);
            WINDOW.store(handle, Ordering::Release);
        }
    }

    /// A frame begins. With the second the window shows behind the curtain, and the first is in
    /// it as soon as it is drawn.
    pub fn frame(ctx: &egui::Context, device: &wgpu::Device) {
        static FIRST: AtomicBool = AtomicBool::new(true);
        if FIRST.swap(false, Ordering::Relaxed) {
            ctx.request_repaint();
        } else if WINDOW.load(Ordering::Relaxed) != 0 {
            let _ = device.poll(wgpu::PollType::wait_indefinitely());
            open();
        }
    }

    fn open() {
        let window = WINDOW.swap(0, Ordering::AcqRel);
        if window != 0 {
            set(window, DWMWA_CLOAK, false);
            super::mark("window shown");
        }
    }

    fn set(window: isize, attribute: DWMWINDOWATTRIBUTE, on: bool) {
        let on = windows_sys::core::BOOL::from(on);
        // SAFETY: the attribute is read from a BOOL that lives until the call returns. A window
        // that is gone by then is an error Windows reports and nothing else.
        let result = unsafe {
            DwmSetWindowAttribute(window as _, attribute as u32, (&raw const on).cast(), size_of_val(&on) as u32)
        };
        if result < 0 {
            log::debug!("the window's attribute {attribute} stays as it is: {result:#x}");
        }
    }
}

/// Runs the program's window (named `viewport` in its settings), drawn with wgpu on the device
/// `graphics` made or is making, until it is closed.
pub fn run(
    viewport: egui::ViewportBuilder,
    graphics: Option<Graphics>,
    creator: eframe::AppCreator<'_>,
) -> eframe::Result {
    use winit::platform::run_on_demand::EventLoopExtRunOnDemand;
    // Reaches the window system while the graphics start.
    let mut events = EventLoop::with_user_event().build()?;
    *NUDGE.lock().unwrap_or_else(|p| p.into_inner()) = Some(events.create_proxy());
    mark("window system");
    let options = |setup: egui_wgpu::WgpuSetup| {
        let mut options = eframe::NativeOptions {
            viewport: viewport.clone(),
            renderer: eframe::Renderer::Wgpu,
            ..Default::default()
        };
        options.wgpu_options.wgpu_setup = setup;
        options
    };
    // The program starts once it has a window to draw in. It is still there afterwards where
    // the card cannot draw in the window system's windows (an X server on another computer,
    // say): then a second window lets wgpu choose what can.
    let creator = Cell::new(Some(creator));
    let failed = Cell::new(None);
    let known = Known::default();
    let device = graphics.and_then(Graphics::join).map(egui_wgpu::WgpuSetup::from);
    for setup in device.into_iter().chain([wgpu_setup().into()]) {
        let start: eframe::AppCreator<'_> = Box::new(|cc| {
            let create = creator.take().ok_or("the program has started already")?;
            #[cfg(windows)]
            if let Some(window) = cc.winit_window() {
                // Its surface was made with this size a moment ago.
                known.replace(Some((Arc::downgrade(window), window.inner_size())));
                curtain::close(window);
            }
            create(cc).map_err(|e| {
                let message = e.to_string();
                failed.set(Some(e));
                message.into()
            })
        });
        let app = eframe::create_native("meshgrove", options(setup), start, &events);
        let mut windows = Windows { app, known: &known };
        events.run_app_on_demand(&mut windows)?;
        drop(windows);
        if let Some(error) = failed.take() {
            return Err(eframe::Error::AppCreation(error));
        }
        let waiting = creator.take();
        if waiting.is_none() {
            return Ok(());
        }
        creator.set(waiting);
    }
    Err(eframe::Error::AppCreation("no graphics for the window".into()))
}

/// Wakes the thread of the windows ([`Windows`]).
static NUDGE: Mutex<Option<EventLoopProxy<eframe::UserEvent>>> = Mutex::new(None);
static SENDER: OnceLock<Arc<BlockSender>> = OnceLock::new();

/// Sends the models other threads load to the windows' graphics card.
pub fn block_sender(gpu: &Gpu) -> Arc<BlockSender> {
    let nudge = || {
        if let Some(proxy) = &*NUDGE.lock().unwrap_or_else(|p| p.into_inner()) {
            let (viewport_id, when) = (egui::ViewportId::ROOT, std::time::Instant::now());
            let _ =
                proxy.send_event(eframe::UserEvent::RequestRepaint { viewport_id, when, cumulative_pass_nr: NO_PASS });
        }
    };
    SENDER.get_or_init(|| Arc::new(BlockSender::new(&gpu.device, &gpu.queue, nudge))).clone()
}

/// No frame has this number: marks the event that asks for [`BlockSender::send`].
const NO_PASS: u64 = u64::MAX;

/// The program's windows. Their thread sends the parts of a model as soon as it is asked to,
/// also between two frames: waiting for the next one would make big models slower.
struct Windows<'a> {
    app: eframe::EframeWinitApplication<'a>,
    known: &'a Known,
}

/// The program's first window and the size eframe knows it has.
type Known = RefCell<Option<(Weak<Window>, PhysicalSize<u32>)>>;

/// Whether `event` tells eframe a size it knows. While its first window opens Windows sends a
/// few that are outdated already, and for each eframe would make the surface it draws on anew
/// (in the size the window has, whatever the event says) and wait for the graphics card.
fn known_size(known: &Known, window: WindowId, event: &WindowEvent) -> bool {
    let (WindowEvent::Resized(_), Some((first, size))) = (event, &mut *known.borrow_mut()) else { return false };
    let Some(first) = first.upgrade().filter(|first| first.id() == window) else { return false };
    let now = first.inner_size();
    std::mem::replace(size, now) == now
}

impl winit::application::ApplicationHandler<eframe::UserEvent> for Windows<'_> {
    fn user_event(&mut self, events: &ActiveEventLoop, event: eframe::UserEvent) {
        match event {
            eframe::UserEvent::RequestRepaint { cumulative_pass_nr: NO_PASS, .. } => {
                if let Some(sender) = SENDER.get() {
                    sender.send();
                }
            }
            event => self.app.user_event(events, event),
        }
    }

    fn resumed(&mut self, events: &ActiveEventLoop) {
        self.app.resumed(events);
    }

    fn window_event(&mut self, events: &ActiveEventLoop, window: WindowId, event: WindowEvent) {
        if !known_size(self.known, window, &event) {
            self.app.window_event(events, window, event);
        }
    }

    fn new_events(&mut self, events: &ActiveEventLoop, cause: winit::event::StartCause) {
        self.app.new_events(events, cause);
    }

    fn device_event(
        &mut self,
        events: &ActiveEventLoop,
        device: winit::event::DeviceId,
        event: winit::event::DeviceEvent,
    ) {
        self.app.device_event(events, device, event);
    }

    fn about_to_wait(&mut self, events: &ActiveEventLoop) {
        self.app.about_to_wait(events);
    }

    fn suspended(&mut self, events: &ActiveEventLoop) {
        self.app.suspended(events);
    }

    fn exiting(&mut self, events: &ActiveEventLoop) {
        self.app.exiting(events);
    }

    fn memory_warning(&mut self, events: &ActiveEventLoop) {
        self.app.memory_warning(events);
    }
}

/// Ends the program once its windows are closed and everything is saved.
///
/// A model may still be on its way to the graphics card then. Left to itself the end of the
/// program has the graphics driver clean up beside the threads that bring it there, and
/// NVIDIA's crashes over that under Linux: so that work is left out. (Windows ends the threads
/// first.)
pub fn leave() {
    #[cfg(unix)]
    {
        use std::io::Write;
        let _ = std::io::stdout().flush();
        // SAFETY: ends the process at once; nothing of it is needed any more.
        unsafe { libc::_exit(0) }
    }
}

/// How a device for the windows is made: with what the 3D views need of a software renderer
/// ([`meshgrove_render::device_features`]: nothing where a graphics card draws).
fn wgpu_setup() -> egui_wgpu::WgpuSetupCreateNew {
    let mut new = egui_wgpu::WgpuSetupCreateNew::without_display_handle();
    new.instance_descriptor.flags.remove(meshgrove_render::UNUSED_INSTANCE_FLAGS);
    let usual = new.device_descriptor.clone();
    new.device_descriptor = std::sync::Arc::new(move |adapter| {
        let mut descriptor = usual(adapter);
        descriptor.required_features |= meshgrove_render::device_features(adapter);
        descriptor
    });
    new
}

/// The device a window gets from `backends` alone, as `new` would make it: where those find
/// a graphics card, or where there is none at all ([`meshgrove_render::without_card`]).
/// Otherwise `None`, and wgpu chooses among all its backends as usual (an older card may speak
/// only OpenGL).
///
/// Under Linux also `None` where there are several cards: which of them can show a window is
/// known only once there is one.
fn first_choice(new: &egui_wgpu::WgpuSetupCreateNew, backends: wgpu::Backends) -> Option<egui_wgpu::WgpuSetupExisting> {
    let usual = &new.instance_descriptor;
    let instance = wgpu::InstanceDescriptor {
        backends,
        flags: usual.flags,
        backend_options: usual.backend_options.clone(),
        memory_budget_thresholds: usual.memory_budget_thresholds,
        display: None,
    };
    let several_matter = cfg!(target_os = "linux");
    let Some((instance, adapter, device, queue)) = meshgrove_render::graphics_card_device(
        instance,
        new.power_preference,
        several_matter,
        &meshgrove_render::without_card,
        &*new.device_descriptor,
    ) else {
        log::info!("graphics: no graphics card for sure on {backends:?}, wgpu chooses among all its interfaces");
        return None;
    };
    let info = adapter.get_info();
    log::info!("graphics: {:?} on {}", info.backend, info.name);
    Some(egui_wgpu::WgpuSetupExisting { instance, adapter, device, queue })
}

static SOFTWARE: AtomicBool = AtomicBool::new(false);

/// The renderer [`Graphics`] made for its device: the shader of the 3D views is translated while
/// the window opens.
static AHEAD: Mutex<Option<(wgpu::Device, Renderer)>> = Mutex::new(None);

/// The renderer of the 3D views of this program's windows.
pub fn renderer(rs: &egui_wgpu::RenderState) -> Renderer {
    let ahead = AHEAD.lock().unwrap_or_else(|p| p.into_inner()).take();
    let renderer = match ahead {
        Some((device, renderer)) if device == rs.device => renderer,
        _ => Renderer::for_window(&rs.device, &rs.adapter),
    };
    SOFTWARE.store(renderer.software(), Ordering::Relaxed);
    #[cfg(windows)]
    if renderer.software() {
        rs.renderer.write().buffer_from = Some(meshgrove_render::buffer_from);
    }
    mark("renderer");
    renderer
}

/// What draws the thumbnails beside the window. A graphics card does on a device of their own
/// (`None`), where they hold up nothing of the window. Windows' software renderer does on the
/// window's: it crashes now and then where two devices draw at once.
pub fn thumbnail_gpu(rs: &egui_wgpu::RenderState, renderer: &Renderer) -> Option<HeadlessRenderer> {
    (cfg!(windows) && renderer.software()).then(|| {
        let submitting = rs.submitting.clone();
        HeadlessRenderer::beside_window(&rs.device, &rs.queue, rs.adapter.get_info(), renderer, submitting)
    })
}

/// Whether the processor draws the 3D views instead of a graphics card (the settings say so).
pub fn software_renderer() -> bool {
    SOFTWARE.load(Ordering::Relaxed)
}

/// The theme and the fonts of the settings; `MESHGROVE_THEME` overrides the theme for one
/// start (screenshots).
pub fn look(ctx: &egui::Context, config: &Config) {
    // Ctrl +/- and Ctrl+wheel resize tiles instead of zooming the whole UI.
    ctx.options_mut(|o| o.zoom_with_keyboard = false);
    crate::ui::appearance::install();
    let theme = std::env::var("MESHGROVE_THEME").ok().or_else(|| config.ui_theme.clone());
    crate::ui::appearance::apply(ctx, theme.as_deref().filter(|t| !t.is_empty()));
    crate::app::apply_fonts(ctx, config.ui_font.as_deref(), &BTreeSet::new());
    mark("look and fonts");
}

/// Meshgrove's sign for the title bars it draws itself.
pub fn brand(ctx: &egui::Context) -> egui::TextureHandle {
    let png = include_bytes!("../../../packaging/icons/meshgrove-64.png");
    let icon = image::load_from_memory(png).expect("bundled icon is a valid PNG").into_rgba8();
    let size = [icon.width() as usize, icon.height() as usize];
    let icon = egui::ColorImage::from_rgba_unmultiplied(size, icon.as_raw());
    ctx.load_texture("brand", icon, egui::TextureOptions::LINEAR)
}

/// Whether the settings name slicers, mesh editors and printers, if only none of them.
pub fn all_named(config: &Config) -> bool {
    config.slicers.is_some() && config.editors.is_some() && config.printers.is_some()
}

/// Names in `config` what the settings never did: all the slicers and mesh editors that are
/// installed, and all the printers the slicers know. That walks through every program's folder
/// and the slicers' profiles: some 30 ms, and much longer the first time after booting.
pub fn find_unnamed(config: &mut Config) {
    if config.slicers.is_none() {
        let found: Vec<Slicer> = programs::detect_slicers().into_iter().map(|d| d.program).collect();
        if found.is_empty() {
            log::info!("no slicer found; models open with the default application");
        } else {
            config.default_slicer = found.first().map(|s| s.name.clone());
            config.slicers = Some(found);
        }
    }
    if config.editors.is_none() {
        let found: Vec<Program> = programs::detect_editors().into_iter().map(|d| d.program).collect();
        if !found.is_empty() {
            config.default_editor = found.first().map(|e| e.name.clone());
            config.editors = Some(found);
        }
    }
    if config.printers.is_none() {
        let found = printer::detect_all();
        if !found.is_empty() {
            config.default_printer = found.first().map(|d| d.printer.name.clone());
            config.printers = Some(found.into_iter().map(|d| d.printer).collect());
        }
    }
}

/// The slicers and mesh editors the "open in" entries offer.
pub struct Programs {
    pub slicers: Vec<Slicer>,
    pub slicer_names: Vec<String>,
    pub default_slicer: usize,
    pub editors: Vec<Program>,
    pub default_editor: usize,
}

impl Programs {
    /// Those of the settings.
    pub fn of(config: &Config) -> Programs {
        let slicers = config.slicers.clone().unwrap_or_default();
        for s in &slicers {
            log::info!("slicer: {} ({})", s.name, s.program.display());
        }
        let default_slicer = Config::default_slicer_index(&slicers, config.default_slicer.as_deref());
        let slicer_names = slicers.iter().map(|s| s.name.clone()).collect();
        let editors = config.editors.clone().unwrap_or_default();
        for e in &editors {
            log::info!("mesh editor: {} ({})", e.name, e.program.display());
        }
        let default_editor = Config::default_slicer_index(&editors, config.default_editor.as_deref());
        Programs { slicers, slicer_names, default_slicer, editors, default_editor }
    }

    /// Hands the models among `files` that slicers open to the slicer number `index`: what to
    /// tell the user, and the models it took (none if it could not be started).
    pub fn open_in_slicer(&self, files: Vec<PathBuf>, index: usize) -> Option<(String, Vec<PathBuf>)> {
        let slicer = self.slicers.get(index)?;
        let models: Vec<PathBuf> =
            files.into_iter().filter(|p| meshgrove_core::formats::opens_in_slicer(&listing::file_name(p))).collect();
        if models.is_empty() {
            return None;
        }
        Some(match actions::open_in_slicer(slicer, &models) {
            Ok(actions::SlicerOpened::Started) => {
                (t!("toast.slicer_started", name = slicer.name, count = models.len()).into_owned(), models)
            }
            Ok(actions::SlicerOpened::HandedOver) => {
                (t!("toast.slicer_handed_over", name = slicer.name, count = models.len()).into_owned(), models)
            }
            Err(e) => (t!("toast.slicer_failed", name = slicer.name, error = e.to_string()).into_owned(), Vec::new()),
        })
    }

    /// Opens the models among `files` that the editor number `index` reads: what to tell the
    /// user.
    pub fn open_in_editor(&self, files: Vec<PathBuf>, index: usize) -> Option<String> {
        let editor = self.editors.get(index)?;
        let models: Vec<PathBuf> = files.into_iter().filter(|p| editor.opens(kind_of(p))).collect();
        if models.is_empty() {
            return None;
        }
        let message = match actions::open_in_editor(editor, &models) {
            Ok(()) => t!("toast.slicer_started", name = editor.name, count = models.len()),
            Err(e) => t!("toast.slicer_failed", name = editor.name, error = e.to_string()),
        };
        Some(message.into_owned())
    }
}

fn kind_of(path: &Path) -> Kind {
    Kind::from_file_name(&listing::file_name(path))
}

/// The printers of the settings, in their order.
pub fn printers(config: &Config) -> Vec<Printer> {
    let printers = config.printers_in_order();
    for p in &printers {
        log::info!("printer: {} ({} × {} × {} mm)", p.name, p.x, p.y, p.z);
    }
    printers
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Windows takes the hint for the whole program, from its first page to its last.
    #[cfg(windows)]
    #[test]
    fn the_whole_program_can_be_read_ahead() {
        let (at, len) = read_ahead::program().unwrap();
        let file = std::fs::metadata(std::env::current_exe().unwrap()).unwrap().len();
        assert!(len as u64 > file / 2, "{len} bytes in memory, {file} in the file");
        assert!(read_ahead::prefetch(at, len));
    }

    /// A backend that finds a graphics card gives a window its device. One that finds only a
    /// software renderer does where there is no card at all, else it leaves the choice to wgpu.
    #[test]
    fn a_graphics_card_is_taken_first_and_a_software_renderer_only_without_one() {
        let new = wgpu_setup();
        assert!(!new.instance_descriptor.flags.intersects(meshgrove_render::UNUSED_INSTANCE_FLAGS));
        // The thumbnails' renderer asks the same backends for the adapter they prefer.
        let backend = wgpu::Backends::PRIMARY;
        let found = meshgrove_render::HeadlessRenderer::new().ok().map(|gpu| gpu.adapter_info.device_type);
        match (found, first_choice(&new, backend)) {
            (Some(wgpu::DeviceType::Cpu) | None, chosen) => {
                assert!(chosen.is_none() || meshgrove_render::without_card())
            }
            (Some(_), Some(device)) => {
                assert_ne!(device.adapter.get_info().device_type, wgpu::DeviceType::Cpu);
                assert_eq!(device.device.limits().max_texture_dimension_2d, 8192, "the limits egui asks for");
            }
            (Some(_), None) if cfg!(target_os = "linux") => eprintln!("several graphics cards"),
            (Some(kind), None) => panic!("a {kind:?} adapter was not taken"),
        }
    }
}
