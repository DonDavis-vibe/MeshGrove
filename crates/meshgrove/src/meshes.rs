//! Models on the GPU for the 3D viewer and the hover turntable. Loads happen on a background
//! thread (newest request first, one file at a time — easy on the HDD and on RAM), results are
//! shared by path and the least recently used ones are dropped once over the VRAM budget.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, unbounded};
use meshgrove_core::Kind;
use meshgrove_core::loaders::gcode::{Gcode, GcodeFacts};
use meshgrove_core::loaders::{self, gcode_3mf, stl::BinaryStl, threemf};
use meshgrove_render::{BlockSender, GpuMesh, PathSegment, PreparedMesh, Toolpaths};

use crate::stl_load::StlLoad;

/// Kinds the 3D views show (the preview pane, the large preview, model windows): models, and
/// G-code as its toolpaths.
pub fn viewable(kind: Kind) -> bool {
    kind.is_model() || kind == Kind::Gcode
}

/// Kinds whose tiles turn while the pointer is on them: models. G-code tiles keep the slicer's
/// picture.
pub fn turntable(kind: Kind) -> bool {
    kind.is_model()
}

const VRAM_BUDGET: usize = 1536 << 20;
/// Older requests beyond this are dropped: the user has moved on.
const MAX_PENDING: usize = 4;
/// A model that takes longer than this to load is shown while it does (one that is there
/// sooner would only flicker), and then this often as far as it got.
const SHOW_EARLY: Duration = Duration::from_millis(150);
const SHOW_MORE: Duration = Duration::from_millis(60);
/// The first frame waits this long for a model that had a head start and may be there any
/// moment. Without it that frame shows an empty window, and drawing another takes longer than
/// this where there is no graphics card.
const FIRST_FRAME_WAITS: Duration = Duration::from_millis(40);

pub struct ModelInfo {
    pub triangles: usize,
    pub size_mm: glam::Vec3,
    pub title: Option<String>,
    pub designer: Option<String>,
    pub application: Option<String>,
    /// 3MF plate previews (plate number, picture).
    pub plates: Vec<(usize, egui::ColorImage)>,
    /// The build plate this mesh shows, for multi-plate slicer projects.
    pub plate: Option<usize>,
    pub plate_count: usize,
    /// Filaments the shown plate prints with (slicer projects, G-code).
    pub filaments: Vec<threemf::Filament>,
    /// What the G-code (of the shown plate) says about the print.
    pub gcode: Option<Box<GcodeFacts>>,
}

impl ModelInfo {
    /// Facts of a plain mesh file (no 3MF metadata or plates).
    fn plain() -> ModelInfo {
        ModelInfo {
            triangles: 0,
            size_mm: glam::Vec3::ZERO,
            title: None,
            designer: None,
            application: None,
            plates: Vec::new(),
            plate: None,
            plate_count: 0,
            filaments: Vec::new(),
            gcode: None,
        }
    }
}

#[derive(Clone)]
pub struct Loaded {
    pub mesh: Arc<GpuMesh>,
    pub info: Arc<ModelInfo>,
}

pub enum MeshState {
    Loading,
    /// As far as it is read: a big model on a slow disk. More of it shows in the same mesh as
    /// it arrives, and a new one comes when its box grows; its facts are not known yet.
    Growing(Arc<GpuMesh>),
    Ready(Loaded),
    Failed(String),
}

struct Slot {
    state: MeshState,
    last_used: u64,
}

/// A model file, optionally narrowed to one build plate.
pub type MeshKey = (PathBuf, Option<usize>);
type Pending = Arc<(Mutex<Vec<(MeshKey, Kind)>>, Condvar)>;

pub struct MeshStore {
    slots: HashMap<MeshKey, Slot>,
    pending: Pending,
    news: Receiver<(MeshKey, MeshState)>,
    /// Until the first frame, if a model had a head start: what its parts are sent with.
    head: Option<Arc<BlockSender>>,
    frame: u64,
}

/// A model read and made ready for the GPU.
type Read = Result<(PreparedMesh, ModelInfo), String>;

/// A model that is being read before there is a GPU to show it on: the file a start with model
/// files alone shows first, read while the window and the graphics start.
pub struct HeadStart {
    key: MeshKey,
    kind: Kind,
    reading: Reading,
    began: Instant,
}

enum Reading {
    /// Goes to the graphics card part by part.
    Stl(StlLoad),
    /// Comes as a whole, with the ms its reading took.
    Whole(Receiver<(Read, u128)>),
}

impl HeadStart {
    /// Starts reading the model at `path` (its first plate, as a window shows it first).
    pub fn of(path: &Path) -> HeadStart {
        let (kind, began) = (Kind::from_file_name(&meshgrove_core::listing::file_name(path)), Instant::now());
        let reading = match stl_in_parts(path, kind) {
            Some(stl) => Reading::Stl(stl),
            None => Reading::Whole(read_aside(path.to_path_buf(), kind)),
        };
        HeadStart { key: (path.to_path_buf(), None), kind, reading, began }
    }

    /// Waits for the model and uploads it; `show` gets it before all of it is there.
    fn finish(self, gpu: &Gpu, sender: &Arc<BlockSender>, show: &dyn Fn(GpuMesh)) -> Result<Loaded, String> {
        let path = &self.key.0;
        match self.reading {
            Reading::Stl(stl) => finish_stl(stl, path, sender, self.began, show),
            Reading::Whole(read) => match read.recv() {
                Ok((read, read_ms)) => read.map(|(prepared, info)| upload(&prepared, info, gpu)).inspect(|loaded| {
                    log_loaded(path, loaded, read_ms, self.began);
                }),
                // Its thread never ran: read now, as any other model.
                Err(_) => load(path, self.kind, None, gpu, sender, show),
            },
        }
    }
}

/// Reads a model on a thread of its own and makes it ready for the GPU.
fn read_aside(path: PathBuf, kind: Kind) -> Receiver<(Read, u128)> {
    let (tx, rx) = crossbeam_channel::bounded(1);
    let spawned = std::thread::Builder::new().name("mesh-head-start".into()).spawn(move || {
        let began = Instant::now();
        if kind == Kind::Gcode {
            let read = read_toolpaths(&path, None);
            let _ = tx.send((read, began.elapsed().as_millis()));
            return;
        }
        let read = read(&path, kind, None);
        let read_ms = began.elapsed().as_millis();
        let _ = tx.send((read.and_then(|(mesh, info)| prepare(mesh, info)), read_ms));
    });
    if let Err(e) = spawned {
        log::warn!("no head start for the first model: {e}");
    }
    rx
}

/// The graphics device models are uploaded to, and its queue.
#[derive(Clone)]
pub struct Gpu {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
}

impl From<&egui_wgpu::RenderState> for Gpu {
    fn from(rs: &egui_wgpu::RenderState) -> Gpu {
        Gpu { device: rs.device.clone(), queue: rs.queue.clone() }
    }
}

impl MeshStore {
    pub fn new(gpu: Gpu, ctx: egui::Context) -> MeshStore {
        MeshStore::with_head_start(gpu, ctx, None)
    }

    /// As [`MeshStore::new`], with a model whose reading began before (see [`HeadStart`]).
    pub fn with_head_start(gpu: Gpu, ctx: egui::Context, head: Option<HeadStart>) -> MeshStore {
        let pending: Pending = Arc::default();
        let (tx, news) = unbounded();
        let queue = pending.clone();
        let sender = crate::startup::block_sender(&gpu);
        // Asked for from the first frame on: it is on its way already.
        let slots = head.iter().map(|h| (h.key.clone(), Slot { state: MeshState::Loading, last_used: 0 })).collect();
        let parts = head.is_some().then(|| sender.clone());
        std::thread::Builder::new()
            .name("mesh-loader".into())
            .spawn(move || {
                let send = |key: &MeshKey, state: MeshState| {
                    let sent = tx.send((key.clone(), state)).is_ok();
                    ctx.request_repaint();
                    sent
                };
                let state = |result| match result {
                    Ok(loaded) => MeshState::Ready(loaded),
                    Err(e) => MeshState::Failed(e),
                };
                if let Some(head) = head {
                    let key = head.key.clone();
                    let show = |part| _ = send(&key, MeshState::Growing(Arc::new(part)));
                    if !send(&key, state(head.finish(&gpu, &sender, &show))) {
                        return;
                    }
                }
                loop {
                    let (key, kind) = {
                        let (lock, wake) = &*queue;
                        let mut q = lock.lock().unwrap();
                        loop {
                            if let Some(job) = q.pop() {
                                break job;
                            }
                            q = wake.wait(q).unwrap();
                        }
                    };
                    let show = |part| _ = send(&key, MeshState::Growing(Arc::new(part)));
                    if !send(&key, state(load(&key.0, kind, key.1, &gpu, &sender, &show))) {
                        return;
                    }
                }
            })
            .expect("spawning mesh loader");
        MeshStore { slots, pending, news, head: parts, frame: 0 }
    }

    /// Call once per frame before any `request`: collects what was loaded and evicts.
    pub fn begin_frame(&mut self) {
        self.frame += 1;
        let mut first = self.head.take().and_then(|sender| self.head_started(&sender));
        while let Some((key, state)) = first.take().or_else(|| self.news.try_recv().ok()) {
            self.slots.insert(key, Slot { state, last_used: self.frame });
        }
        self.evict();
    }

    /// Waits a moment for the model that had a head start ([`FIRST_FRAME_WAITS`]).
    fn head_started(&self, sender: &BlockSender) -> Option<(MeshKey, MeshState)> {
        let until = Instant::now() + FIRST_FRAME_WAITS;
        while Instant::now() < until {
            // Its parts are sent by this thread alone.
            sender.send();
            match self.news.recv_timeout(Duration::from_millis(1)) {
                Err(RecvTimeoutError::Timeout) => {}
                news => return news.ok(),
            }
        }
        None
    }

    /// The model's state; starts loading it if it is unknown. Marks it as in use this frame.
    pub fn request(&mut self, path: &Path, kind: Kind, plate: Option<usize>) -> &MeshState {
        let key: MeshKey = (path.to_path_buf(), plate);
        if !self.slots.contains_key(&key) {
            let dropped = {
                let (lock, wake) = &*self.pending;
                let mut q = lock.lock().unwrap();
                q.push((key.clone(), kind));
                let dropped = (q.len() > MAX_PENDING).then(|| q.remove(0).0);
                wake.notify_one();
                dropped
            };
            // Forget the dropped request so asking for it again re-queues it.
            if let Some(old) = dropped {
                self.slots.remove(&old);
            }
            self.slots.insert(key.clone(), Slot { state: MeshState::Loading, last_used: self.frame });
        }
        let slot = self.slots.get_mut(&key).expect("inserted above");
        slot.last_used = self.frame;
        &slot.state
    }

    /// Drops the loaded models whose path matches, so they load again (after a setting that
    /// changes how they are read).
    pub fn forget_where(&mut self, matches: impl Fn(&Path) -> bool) {
        let loading = |slot: &Slot| matches!(slot.state, MeshState::Loading | MeshState::Growing(_));
        self.slots.retain(|(path, _), slot| loading(slot) || !matches(path));
    }

    fn evict(&mut self) {
        let bytes = |slot: &Slot| match &slot.state {
            MeshState::Ready(loaded) => loaded.mesh.byte_size(),
            MeshState::Growing(mesh) => mesh.byte_size(),
            _ => 0,
        };
        let mut used: usize = self.slots.values().map(bytes).sum();
        while used > VRAM_BUDGET {
            let victim = self
                .slots
                .iter()
                .filter(|(_, s)| s.last_used < self.frame && matches!(s.state, MeshState::Ready(_)))
                .min_by_key(|(_, s)| s.last_used)
                .map(|(p, _)| p.clone());
            let Some(victim) = victim else { break };
            if let Some(slot) = self.slots.remove(&victim) {
                used -= bytes(&slot);
            }
        }
    }
}

/// Loads a model; `show` gets it before all of it is there, where that takes a while.
fn load(
    path: &Path,
    kind: Kind,
    plate: Option<usize>,
    gpu: &Gpu,
    sender: &Arc<BlockSender>,
    show: &dyn Fn(GpuMesh),
) -> Result<Loaded, String> {
    let began = Instant::now();
    if let Some(stl) = stl_in_parts(path, kind) {
        return finish_stl(stl, path, sender, began, show);
    }
    let (prepared, info, read_ms) = if kind == Kind::Gcode {
        let (prepared, info) = read_toolpaths(path, plate)?;
        (prepared, info, began.elapsed().as_millis())
    } else {
        let (mesh, info) = read(path, kind, plate)?;
        let read_ms = began.elapsed().as_millis();
        let (prepared, info) = prepare(mesh, info)?;
        (prepared, info, read_ms)
    };
    let loaded = upload(&prepared, info, gpu);
    log_loaded(path, &loaded, read_ms, began);
    Ok(loaded)
}

/// Starts loading a model that can go to the graphics card part by part: a binary STL in a
/// file of its own.
fn stl_in_parts(path: &Path, kind: Kind) -> Option<StlLoad> {
    let file = if kind == Kind::Stl { BinaryStl::open(path)? } else { return None };
    Some(StlLoad::start(file, meshgrove_core::config::model_units().scale()))
}

fn finish_stl(
    stl: StlLoad,
    path: &Path,
    sender: &Arc<BlockSender>,
    began: Instant,
    show: &dyn Fn(GpuMesh),
) -> Result<Loaded, String> {
    stl.give(sender);
    let mut patience = SHOW_EARLY;
    let done = loop {
        if let Some(done) = stl.wait(patience) {
            break done?;
        }
        if let Some(mesh) = stl.so_far(SHOW_EARLY) {
            show(mesh);
        }
        patience = SHOW_MORE;
    };
    let info = ModelInfo { triangles: stl.triangles(), size_mm: done.size_mm, ..ModelInfo::plain() };
    let loaded = Loaded { mesh: Arc::new(done.mesh), info: Arc::new(info) };
    log_loaded(path, &loaded, done.read_ms, began);
    Ok(loaded)
}

/// How long a model took: reading its file, and all of it from the request until it is on the
/// GPU (a head start waits for the GPU in between).
fn log_loaded(path: &Path, loaded: &Loaded, read_ms: u128, began: Instant) {
    let name = meshgrove_core::listing::file_name(path);
    let what = match loaded.mesh.layers() {
        [] => format!("{} triangles", loaded.info.triangles),
        layers => format!("{} toolpath segments in {} layers", layers[layers.len() - 1].end, layers.len()),
    };
    let all = began.elapsed().as_millis();
    log::info!("loaded {name}: {what}, read in {read_ms} ms, ready after {all} ms");
}

/// The model's triangles on the CPU (for measuring), as a soup in the same recentred
/// coordinates as its `GpuMesh`.
pub fn load_triangles(path: &Path, kind: Kind, plate: Option<usize>) -> Result<Vec<[f32; 3]>, String> {
    let (mesh, _) = read(path, kind, plate)?;
    let center = mesh.bounds().ok_or_else(|| t!("error.empty_model").into_owned())?.center();
    Ok(mesh.to_soup().into_iter().map(|p| (glam::Vec3::from(p) - center).to_array()).collect())
}

fn read(path: &Path, kind: Kind, plate: Option<usize>) -> Result<(meshgrove_core::Mesh, ModelInfo), String> {
    if kind == Kind::Step {
        let mesh = loaders::step::load(path).map_err(|e| e.to_string())?;
        return Ok((mesh, ModelInfo::plain()));
    }
    let bytes = meshgrove_core::archive::read(path).map_err(|e| e.to_string())?;
    let (mesh, info) = match kind {
        Kind::ThreeMf => {
            let model = threemf::parse_plate(&bytes, plate).map_err(|e| e.to_string())?;
            let plates = plate_pictures(&bytes, |_| true);
            let info = ModelInfo {
                triangles: model.triangles,
                size_mm: glam::Vec3::ZERO,
                title: model.title,
                designer: model.designer,
                application: model.application,
                plates,
                plate: model.plate,
                plate_count: model.plates.len(),
                filaments: model.filaments,
                gcode: None,
            };
            (model.mesh, info)
        }
        _ => {
            // OBJ materials and textures, glTF buffers: read from next to the model.
            let sibling = |name: &str| meshgrove_core::archive::read_sibling(path, name);
            (loaders::load_mesh_with(kind, &bytes, &sibling).map_err(|e| e.to_string())?, ModelInfo::plain())
        }
    };
    Ok((mesh, info))
}

/// The plate pictures of a 3MF package (`Metadata/plate_N.png`) of the plates `keep` wants.
fn plate_pictures(bytes: &[u8], keep: impl Fn(usize) -> bool) -> Vec<(usize, egui::ColorImage)> {
    threemf::plate_images(bytes)
        .into_iter()
        .filter(|(n, _)| keep(*n))
        .map(|(n, img)| {
            let size = [img.width() as usize, img.height() as usize];
            (n, egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw()))
        })
        .collect()
}

/// A G-code file's toolpaths, made ready to upload, and its facts. Of a sliced project
/// (`.gcode.3mf`) those of plate `plate` (the first when it is `None`), with the pictures of the
/// plates that hold G-code.
fn read_toolpaths(path: &Path, plate: Option<usize>) -> Read {
    let bytes = meshgrove_core::archive::read(path).map_err(|e| e.to_string())?;
    let (gcode, mut info) = if gcode_3mf::is_package(&bytes) {
        let plate = gcode_3mf::read_plate(&bytes, plate).map_err(|e| e.to_string())?;
        let meta = threemf::metadata(&bytes).unwrap_or_default();
        // The program that wrote the project is the slicer, which the G-code names.
        let info = ModelInfo {
            title: meta.title,
            designer: meta.designer,
            plates: plate_pictures(&bytes, |n| plate.plates.contains(&n)),
            plate: Some(plate.number),
            plate_count: plate.plates.len(),
            ..ModelInfo::plain()
        };
        (plate.gcode, info)
    } else {
        (loaders::gcode::parse(&bytes), ModelInfo::plain())
    };
    drop(bytes);
    info.size_mm = gcode.size_mm().map(glam::Vec3::from).unwrap_or_default();
    info.filaments = filaments(&gcode);
    let paths = toolpaths(&gcode);
    info.gcode = Some(Box::new(gcode.facts));
    let prepared = PreparedMesh::of_paths(paths).ok_or_else(|| t!("error.no_toolpaths").into_owned())?;
    Ok((prepared, info))
}

/// Grey for toolpaths whose filament has no colour in the G-code (as their thumbnails).
const TOOLPATH_GREY: [u8; 3] = [204, 209, 217];

/// The G-code's extruded lines as the GPU draws them: each in the colour of its filament,
/// as wide as the nozzle's lines and a layer high.
fn toolpaths(gcode: &Gcode) -> Toolpaths {
    // Black filament stays a dark grey, so that its lines show their shape.
    let color = |tool: u8| {
        let [r, g, b] = gcode.colors.get(usize::from(tool)).copied().unwrap_or(TOOLPATH_GREY).map(|c| c.max(40));
        [r, g, b, 255]
    };
    let mut segments = Vec::with_capacity(gcode.paths.len());
    let mut layer = 0;
    for (i, (&[from, to], &tool)) in gcode.paths.iter().zip(&gcode.tools).enumerate() {
        while gcode.layers.get(layer).is_some_and(|l| i >= l.end as usize) {
            layer += 1;
        }
        segments.push(PathSegment {
            from: from.to_array(),
            to: to.to_array(),
            color: color(tool),
            layer: layer as u32,
        });
    }
    let facts = &gcode.facts;
    let height = facts.layer_height.filter(|h| (0.01..=2.0).contains(h)).unwrap_or(0.2);
    let width = facts.nozzle.filter(|n| (0.05..=3.0).contains(n)).unwrap_or(0.4) * 1.1;
    Toolpaths { segments, layers: gcode.layers.clone(), width, height }
}

/// The filaments a G-code file prints with, by slot, when it names their colours.
fn filaments(gcode: &Gcode) -> Vec<threemf::Filament> {
    if gcode.colors.is_empty() {
        return Vec::new();
    }
    let mut tools = gcode.tools.clone();
    tools.sort_unstable();
    tools.dedup();
    // The facts name the materials of the filaments that print, in slot order.
    let materials = &gcode.facts.materials;
    tools
        .iter()
        .enumerate()
        .map(|(i, &tool)| threemf::Filament {
            slot: u32::from(tool) + 1,
            color: gcode.colors.get(usize::from(tool)).copied().unwrap_or(TOOLPATH_GREY),
            material: materials.get(i).cloned(),
        })
        .collect()
}

/// The work on a read model that needs no GPU: its facts, and its mesh made ready to upload.
fn prepare(mesh: meshgrove_core::Mesh, mut info: ModelInfo) -> Read {
    // 3MF files report their own count: split paint must not inflate it.
    if info.triangles == 0 {
        info.triangles = mesh.triangle_count();
    }
    info.size_mm = mesh.bounds().map(|b| b.size()).unwrap_or_default();
    let prepared = PreparedMesh::of(mesh).ok_or_else(|| t!("error.empty_model").into_owned())?;
    Ok((prepared, info))
}

fn upload(prepared: &PreparedMesh, info: ModelInfo, gpu: &Gpu) -> Loaded {
    Loaded { mesh: Arc::new(prepared.upload(&gpu.device, &gpu.queue)), info: Arc::new(info) }
}
