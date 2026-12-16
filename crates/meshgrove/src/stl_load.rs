//! A binary STL on its way from the disk to the graphics card, on several threads: each takes
//! the next few megabytes of the file and writes their triangles where the card fetches them,
//! so the model is never in memory as a whole. Before there is a graphics device (the file a
//! start shows first is read while the graphics start) what is read waits in memory, up to a
//! limit.
//!
//! What is there of a model can be shown before the rest is: a hard disk takes seconds for a
//! big one.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use meshgrove_core::loaders::stl::{BinaryStl, Corners, Record, corners, points};
use meshgrove_core::mesh::Extent;
use meshgrove_render::{BlockSender, GpuMesh, MeshUpload, upload_threads};

/// Blocks (of 4 MiB) that may wait in memory for the graphics: 512 MiB.
const AHEAD: usize = 128;
/// A block that took longer than this while nothing else was read comes from a hard disk or a
/// network (under some 300 MB a second). Those are quickest when read from one end to the
/// other: several threads at once only make the disk jump.
const SLOW_ALONE: Duration = Duration::from_millis(14);
/// The same for a block read beside others (under some 60 MB a second).
const SLOW_BESIDE_OTHERS: Duration = Duration::from_millis(70);

/// Where a file is looked into to learn the size of its model before all of it is read, and
/// the triangles read at each place (4 KB). In 45 models of over 20 MB the box around these
/// was smaller than the model's by 4 % (the middle one) to 22 % (the worst).
const SAMPLES: usize = 32;
const SAMPLE: usize = 80;

const NO_DEVICE: &str = "the graphics device is gone";

/// A file being loaded. Dropping it ends the work.
pub struct StlLoad(Arc<Load>);

struct Load {
    file: BinaryStl,
    blocks: usize,
    /// Millimetres per unit of the file.
    scale: f32,
    upload: OnceLock<MeshUpload>,
    state: Mutex<State>,
    changed: Condvar,
    /// The disk is a slow one: whoever reads holds `turn`.
    in_turn: AtomicBool,
    turn: Mutex<()>,
    began: Instant,
}

#[derive(Default)]
struct State {
    /// The next block to read.
    next: usize,
    /// Read before there was a graphics device.
    ahead: Vec<(usize, Vec<Corners>)>,
    /// Blocks that were, or are being, read ahead.
    read_ahead: usize,
    /// Blocks handed to the graphics card.
    written: usize,
    /// The box around what was read.
    extent: Extent,
    outline: Outline,
    read_ms: u128,
    error: Option<String>,
    /// Threads still at work.
    threads: usize,
    abandoned: bool,
}

/// The box around a few triangles from all over the file ([`SAMPLES`]).
#[derive(Default)]
enum Outline {
    #[default]
    Unknown,
    /// The next thread to read looks for it first.
    Wanted,
    Looking,
    Known(Extent),
}

enum Job {
    /// Find the [`Outline`].
    Sample,
    Read(usize),
    Write(usize, Vec<Corners>),
}

/// A model that is on the graphics card.
pub struct Loaded {
    pub mesh: GpuMesh,
    pub size_mm: glam::Vec3,
    /// From the start until everything was read.
    pub read_ms: u128,
}

impl StlLoad {
    /// Starts reading `file`, whose numbers are `scale` millimetres each.
    pub fn start(file: BinaryStl, scale: f32) -> StlLoad {
        let blocks = MeshUpload::blocks(file.triangles());
        let threads = upload_threads().min(blocks);
        let load = Arc::new(Load {
            file,
            blocks,
            scale,
            upload: OnceLock::new(),
            state: Mutex::new(State { threads, ..State::default() }),
            changed: Condvar::new(),
            in_turn: AtomicBool::new(true), // until the first block says otherwise
            turn: Mutex::new(()),
            began: Instant::now(),
        });
        for _ in 0..threads {
            let at_work = AtWork(load.clone());
            let spawned = std::thread::Builder::new().name("stl-load".into()).spawn(move || at_work.0.work());
            if let Err(e) = spawned {
                log::warn!("one thread less to read a model: {e}"); // `at_work` went with it
            }
        }
        StlLoad(load)
    }

    pub fn triangles(&self) -> usize {
        self.0.file.triangles()
    }

    /// The graphics are there: what was read goes to them, and from now on everything does,
    /// sent by `sender`.
    pub fn give(&self, sender: &Arc<BlockSender>) {
        self.0.upload.get_or_init(|| MeshUpload::sent_by(sender, self.triangles()));
        let _state = self.0.state();
        self.0.changed.notify_all();
    }

    /// Waits until the model is on the graphics card, at most for `patience`: `None` if it is
    /// not there by then. Needs the graphics ([`StlLoad::give`]).
    pub fn wait(&self, patience: Duration) -> Option<Result<Loaded, String>> {
        let load = &*self.0;
        let going_on = |s: &mut State| s.error.is_none() && s.written < load.blocks && s.threads > 0;
        let waited = load.changed.wait_timeout_while(load.state(), patience, going_on);
        let (state, timeout) = waited.unwrap_or_else(|p| p.into_inner());
        if timeout.timed_out() {
            return None;
        }
        if let Some(error) = &state.error {
            return Some(Err(error.clone()));
        }
        let (Some(upload), true) = (load.upload.get(), state.written == load.blocks) else {
            return Some(Err("reading the file stopped".into()));
        };
        let Some(bounds) = state.extent.bounds() else {
            return Some(Err(t!("error.empty_model").into_owned()));
        };
        Some(Ok(Loaded { mesh: upload.mesh(bounds), size_mm: bounds.size(), read_ms: state.read_ms }))
    }

    /// The model as far as it is on the graphics card: what arrives later shows in it too.
    /// `None` if nothing is yet or the renderer cannot draw an unfinished mesh. The first call
    /// only asks for the model's outline, unless the rest will hardly take longer than `soon`:
    /// ask again in a moment.
    pub fn so_far(&self, soon: Duration) -> Option<GpuMesh> {
        let load = &*self.0;
        let upload = load.upload.get().filter(|u| u.shows_early())?;
        let mut state = load.state();
        if let Outline::Known(outline) = state.outline {
            let mut extent = outline;
            extent.join(state.extent);
            return extent.bounds().filter(|_| state.written > 0).map(|bounds| upload.mesh_so_far(bounds));
        }
        let left = load.began.elapsed() * (load.blocks - state.written) as u32 / state.written.max(1) as u32;
        if matches!(state.outline, Outline::Unknown) && left >= soon {
            state.outline = Outline::Wanted;
        }
        None
    }
}

impl Drop for StlLoad {
    fn drop(&mut self) {
        self.0.state().abandoned = true;
        self.0.changed.notify_all();
        if let Some(upload) = self.0.upload.get() {
            upload.abandon();
        }
    }
}

/// A thread's share in the work: says so when it ends, however it does.
struct AtWork(Arc<Load>);

impl Drop for AtWork {
    fn drop(&mut self) {
        self.0.state().threads -= 1;
        self.0.changed.notify_all();
    }
}

impl Load {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn work(&self) {
        let mut buffer = Vec::new();
        loop {
            let turn =
                self.in_turn.load(Ordering::Relaxed).then(|| self.turn.lock().unwrap_or_else(|p| p.into_inner()));
            match self.job() {
                None => return,
                Some(Job::Sample) => {
                    let outline = self.sample();
                    self.state().outline = Outline::Known(outline);
                }
                Some(Job::Read(block)) => {
                    let took = self.read(block, &mut buffer);
                    let limit = if turn.is_some() { SLOW_ALONE } else { SLOW_BESIDE_OTHERS };
                    self.in_turn.store(took > limit, Ordering::Relaxed);
                }
                Some(Job::Write(block, triangles)) => {
                    drop(turn);
                    self.write(block, &triangles);
                }
            }
        }
    }

    /// What to do next; waits while only the graphics can bring more to do. `None`: the rest
    /// is in other threads' hands, or nobody wants it any more.
    fn job(&self) -> Option<Job> {
        let mut state = self.state();
        loop {
            if state.error.is_some() || state.abandoned {
                return None;
            }
            if matches!(state.outline, Outline::Wanted) {
                state.outline = Outline::Looking;
                return Some(Job::Sample);
            }
            let graphics = self.upload.get().is_some();
            if graphics && let Some((block, triangles)) = state.ahead.pop() {
                return Some(Job::Write(block, triangles));
            }
            if state.next < self.blocks && (graphics || state.read_ahead < AHEAD) {
                state.read_ahead += usize::from(!graphics);
                state.next += 1;
                return Some(Job::Read(state.next - 1));
            }
            if graphics {
                return None;
            }
            state = self.changed.wait(state).unwrap_or_else(|p| p.into_inner());
        }
    }

    /// The triangle of a record in millimetres, its points added to `extent`.
    fn triangle(&self, record: &Record, extent: &mut Extent) -> Corners {
        let mut corners = *corners(record);
        if self.scale != 1.0 {
            for number in corners.as_chunks_mut::<4>().0 {
                *number = (f32::from_le_bytes(*number) * self.scale).to_le_bytes();
            }
        }
        points(&corners).into_iter().for_each(|p| extent.add(p));
        corners
    }

    /// The box around a few triangles from all over the file.
    fn sample(&self) -> Extent {
        let (mut extent, mut buffer) = (Extent::default(), Vec::new());
        let triangles = self.file.triangles();
        for i in 0..SAMPLES {
            let at = (2 * i + 1) * triangles / (2 * SAMPLES);
            let read = self.file.read(at..(at + SAMPLE).min(triangles), &mut buffer, |records| {
                records.iter().for_each(|record| _ = self.triangle(record, &mut extent));
            });
            if read.is_err() {
                break; // Whoever reads the whole file says so.
            }
        }
        extent
    }

    /// Reads a block: to the graphics card, or into memory as long as there is none. How long
    /// the disk took for it, without any wait for the card.
    fn read(&self, block: usize, buffer: &mut Vec<u8>) -> Duration {
        let range = MeshUpload::block(block, self.file.triangles());
        let (mut extent, mut took) = (Extent::default(), Duration::ZERO);
        let mut triangle = |record: &Record| self.triangle(record, &mut extent);
        let mut read = |keep: &mut dyn FnMut(&[Record])| {
            let began = Instant::now();
            let read = self.file.read(range.clone(), buffer, keep).map_err(|e| e.to_string());
            took = began.elapsed();
            read
        };
        let Some(upload) = self.upload.get() else {
            let mut triangles = Vec::with_capacity(range.len());
            let read = read(&mut |records| triangles.extend(records.iter().map(&mut triangle)));
            self.done(extent, read, |state| state.ahead.push((block, triangles)));
            return took;
        };
        let written = upload.write(block, |mut room| {
            let mut at = 0;
            read(&mut |records| {
                room.slice(at..at + records.len()).write_iter(records.iter().map(&mut triangle));
                at += records.len();
            })
        });
        self.done(extent, written.unwrap_or_else(|| Err(NO_DEVICE.into())), |state| state.written += 1);
        took
    }

    /// Writes a block that was read ahead to the graphics card.
    fn write(&self, block: usize, triangles: &[Corners]) {
        let Some(upload) = self.upload.get() else { return };
        let written = upload.write(block, |mut room| room.copy_from_slice(triangles));
        self.done(Extent::default(), written.ok_or(NO_DEVICE.to_string()), |state| state.written += 1);
    }

    /// Notes what became of a block, all at once: whoever waits for the last one finds the
    /// whole box and every error.
    fn done(&self, extent: Extent, result: Result<(), String>, note: impl FnOnce(&mut State)) {
        let mut state = self.state();
        state.extent.join(extent);
        state.read_ms = self.began.elapsed().as_millis();
        match result {
            Ok(()) => note(&mut state),
            Err(e) => drop(state.error.get_or_insert(e)),
        }
        self.changed.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meshgrove_core::Mesh;
    use meshgrove_core::loaders::stl;
    use meshgrove_render::{HeadlessRenderer, ViewParams, upload_mesh};

    const LONG: Duration = Duration::from_secs(60);

    /// One for all tests: the Vulkan loader does not like many coming and going at once.
    fn gpu() -> Option<&'static HeadlessRenderer> {
        static GPU: OnceLock<Option<HeadlessRenderer>> = OnceLock::new();
        let start = || match HeadlessRenderer::new() {
            Ok(gpu) => Some(gpu),
            Err(e) if std::env::var_os("MESHGROVE_REQUIRE_GPU").is_none() => {
                eprintln!("skipping GPU test: {e}");
                None
            }
            Err(e) => panic!("{e}"),
        };
        GPU.get_or_init(start).as_ref()
    }

    fn sender(gpu: &HeadlessRenderer) -> Arc<BlockSender> {
        let (device, queue, _) = gpu.parts();
        Arc::new(BlockSender::new(device, queue, || {}))
    }

    /// Draws frames, so to speak, until the model is there.
    fn whole(load: &StlLoad, sender: &BlockSender) -> Result<Loaded, String> {
        let began = Instant::now();
        loop {
            sender.send();
            if let Some(done) = load.wait(Duration::from_millis(2)) {
                return done;
            }
            assert!(began.elapsed() < LONG, "the model does not come");
        }
    }

    /// A bumpy sheet away from the origin, as a triangle soup, with a corner that is no number.
    fn sheet(triangles: usize) -> Mesh {
        let side = (triangles / 2).isqrt() + 1;
        let at = |x: usize, y: usize| [x as f32 + 300.0, y as f32 * 0.7 - 50.0, ((x * 31 + y * 17) % 23) as f32];
        let mut positions: Vec<[f32; 3]> = (0..side * side)
            .map(|i| (i % side, i / side))
            .flat_map(|(x, y)| [(x, y), (x + 1, y), (x + 1, y + 1), (x, y), (x + 1, y + 1), (x, y + 1)])
            .map(|(x, y)| at(x, y))
            .take(triangles * 3)
            .collect();
        positions[4][1] = f32::NAN;
        Mesh { positions, indices: None, colors: None, vertex_colors: None }
    }

    fn open(dir: &tempfile::TempDir, mesh: &Mesh) -> BinaryStl {
        let path = dir.path().join("sheet.stl");
        std::fs::write(&path, stl::write_binary(mesh, "sheet")).unwrap();
        BinaryStl::open(&path).unwrap()
    }

    /// A file read on several threads shows the picture the same triangles give when they are
    /// uploaded from memory, also when they are not in millimetres and when the graphics come
    /// before, while or after it is read.
    #[test]
    fn a_file_loaded_in_parts_is_the_same_model() {
        let Some(gpu) = gpu() else { return };
        let (device, queue, renderer) = gpu.parts();
        let dir = tempfile::tempdir().unwrap();
        let view = ViewParams::default();
        for (triangles, scale, late) in [(2, 1.0, 0), (400_000, 1.0, 0), (400_000, 25.4, 3), (400_000, 1.0, 400)] {
            let mut mesh = sheet(triangles);
            let load = StlLoad::start(open(&dir, &mesh), scale);
            assert_eq!(load.triangles(), triangles);
            std::thread::sleep(Duration::from_millis(late));
            let sender = sender(gpu);
            load.give(&sender);
            let loaded = whole(&load, &sender).unwrap();
            if scale != 1.0 {
                mesh.scale(scale);
            }
            let usual = upload_mesh(device, queue, &mesh).unwrap();
            assert_eq!(loaded.size_mm, mesh.bounds().unwrap().size());
            assert_eq!(loaded.mesh.bounds, usual.bounds);
            assert_eq!(loaded.mesh.triangle_count, triangles);
            let picture = |mesh| renderer.render_image(device, queue, mesh, &view, 256, 256).unwrap();
            assert!(picture(&loaded.mesh) == picture(&usual), "{triangles} triangles, {scale}, {late} ms late");
        }
    }

    /// What is there of a model shows before the rest is, in a box that hardly changes until
    /// the model is whole.
    #[test]
    fn a_model_shows_before_it_is_whole() {
        let Some(gpu) = gpu() else { return };
        let ((device, queue, renderer), sender) = (gpu.parts(), sender(gpu));
        if !MeshUpload::new(device, queue, 1).shows_early() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let mesh = sheet(1_500_000);
        let load = StlLoad::start(open(&dir, &mesh), 1.0);
        assert!(load.so_far(Duration::ZERO).is_none(), "no graphics yet");
        load.give(&sender);
        let mut parts = Vec::new();
        let loaded = loop {
            sender.send();
            if let Some(done) = load.wait(Duration::from_micros(300)) {
                break done.unwrap();
            }
            parts.extend(load.so_far(Duration::ZERO));
        };
        let view = ViewParams::default();
        let picture = |mesh: &GpuMesh| renderer.render_image(device, queue, mesh, &view, 128, 128).unwrap();
        for part in &parts {
            assert_eq!(part.triangle_count, 1_500_000);
            let (size, whole) = (part.bounds.size(), loaded.mesh.bounds.size());
            assert!(size.cmple(whole).all() && size.x * 1.2 > whole.x, "{size} of {whole}");
        }
        // They are the same triangles: once all are there, the last part is the model.
        let usual = picture(&upload_mesh(device, queue, &mesh).unwrap());
        assert!(picture(&loaded.mesh) == usual);
        assert!(!parts.is_empty(), "the model was there too soon for this test");
    }

    /// A file that gets shorter while it is read, and one without a single point that is a
    /// number, are errors; neither keeps anyone waiting.
    #[test]
    fn a_broken_file_is_an_error() {
        let Some(gpu) = gpu() else { return };
        let sender = sender(gpu);
        let dir = tempfile::tempdir().unwrap();
        let file = open(&dir, &sheet(400_000));
        std::fs::OpenOptions::new().write(true).open(dir.path().join("sheet.stl")).unwrap().set_len(9_000_000).unwrap();
        let load = StlLoad::start(file, 1.0);
        load.give(&sender);
        assert!(whole(&load, &sender).is_err());

        let nowhere = Mesh { positions: vec![[f32::NAN; 3]; 3], ..Mesh::default() };
        let load = StlLoad::start(open(&dir, &nowhere), 1.0);
        load.give(&sender);
        assert!(whole(&load, &sender).is_err());
    }

    /// Nobody wants the file any more: the threads end, also those that wait for the graphics.
    #[test]
    fn a_dropped_load_ends_its_threads() {
        let dir = tempfile::tempdir().unwrap();
        let load = StlLoad::start(open(&dir, &sheet(400_000)), 1.0);
        assert!(load.wait(Duration::from_millis(200)).is_none(), "nothing to hand the triangles to");
        let left = Arc::downgrade(&load.0);
        drop(load);
        let began = Instant::now();
        while left.strong_count() > 0 {
            assert!(began.elapsed() < LONG, "a thread is still there");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}
