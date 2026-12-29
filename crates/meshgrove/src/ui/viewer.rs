//! Interactive 3D view of the selected model (orbit, pan, zoom), drawn by the shared renderer,
//! with standard views, picture export and point-to-point measuring; for a plugin's mesh view
//! also painting on the model ([`PaintMode`], gestures in [`super::paint`]). G-code shows as its
//! toolpaths, with a slider for the layer ([`super::layer_slider`]).

use std::path::PathBuf;
use std::sync::Arc;

use crossbeam_channel::{Receiver, bounded};
use egui::{Color32, Key, Modifiers, PointerButton, Pos2, Rect, Sense, Stroke, Ui, pos2, vec2};
use glam::{Vec2, Vec3};
use meshgrove_core::bvh::Bvh;
use meshgrove_core::config::{PreviewQuality, ViewerOptions};
use meshgrove_core::printer::{Fit, Printer};
use meshgrove_core::spacemouse::CameraMotion;
use meshgrove_core::{Aabb, Kind};
use meshgrove_render::{Framing, GpuMesh, Renderer, ViewParams, project_point, view_projection, view_ray};

use super::bed::{self, PlacedBed, Screen};
use super::layer_slider::LayerSlider;
use super::offscreen::{OffscreenView, pixel_size};
use super::paint::{self, Action, Gestures, Outbox, Tool};
use crate::i18n;

/// Longer side of an exported picture, in pixels.
const PICTURE_SIZE: f32 = 2048.0;

/// How wide the wireframe's lines are, in points of the interface.
const EDGE_POINTS: f32 = 1.2;

/// Where the shown mesh comes from (to load its triangles for measuring).
#[derive(Clone, PartialEq)]
pub enum MeshSource {
    File {
        path: PathBuf,
        kind: Kind,
        plate: Option<usize>,
    },
    /// Triangles a plugin made, centred like the uploaded mesh; `name` names exported pictures.
    #[cfg_attr(not(feature = "plugins"), allow(dead_code))]
    Memory {
        name: String,
        soup: Arc<Vec<[f32; 3]>>,
    },
}

impl MeshSource {
    /// Both are the same model file (and plate).
    fn same_file(&self, other: &MeshSource) -> bool {
        let file = |source: &MeshSource| match source {
            MeshSource::File { path, plate, .. } => Some((path.clone(), *plate)),
            MeshSource::Memory { .. } => None,
        };
        file(self).is_some_and(|f| file(other) == Some(f))
    }
}

/// Point-to-point measuring on the model's surface.
#[derive(Default)]
struct Measure {
    triangles: Option<Arc<Vec<[f32; 3]>>>,
    loading: Option<Receiver<Result<Vec<[f32; 3]>, String>>>,
    error: Option<String>,
    /// Picked points in mesh coordinates (millimetres): none, the first, or both.
    points: Vec<Vec3>,
}

/// Painting on the model: the left button belongs to the tool.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PaintMode {
    pub tool: Tool,
    /// Radius of the brush in mm.
    pub radius_mm: f32,
    /// What painted triangles are tinted with until the plugin's overlay arrives (sRGB; none:
    /// no tint).
    pub tint: Option<[u8; 4]>,
    pub erase_tint: Option<[u8; 4]>,
    /// The click tool lights up the smooth surface under the pointer, with this edge angle
    /// ([`super::surface_light`]).
    pub surface_degrees: Option<f32>,
}

/// A point on the model, in the mesh's recentred coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SurfaceHit {
    /// The triangle's index in the soup (its order in the plugin's mesh).
    pub triangle: u32,
    pub point: Vec3,
    /// The triangle's normal, turned towards the camera.
    pub normal: Vec3,
}

/// Meshes with up to this many triangles are picked on without a tree while it is being built.
const PICK_WITHOUT_TREE: usize = 100_000;

/// The stroke under way.
struct OpenStroke {
    erase: bool,
    /// Where the last dab of the brush went.
    last_dab: Option<Vec3>,
    /// Where the pointer last gave a hit (drag tool).
    last_screen: Option<Pos2>,
    /// Triangles this stroke has passed (triangles tool).
    seen: std::collections::HashSet<u32>,
}

/// Painting: the mode, the gesture under way and what waits to go to the plugin.
struct Painting {
    mode: PaintMode,
    gestures: Gestures,
    stroke: Option<OpenStroke>,
    outbox: Outbox<SurfaceHit>,
    /// Under the pointer, for the brush circle.
    hover: Option<SurfaceHit>,
    /// Switched off with something still on its way: gone once that went out.
    leaving: bool,
}

/// The surface lit up under the pointer, and what it lies over.
#[derive(Default)]
struct Light {
    /// The triangles lit now (ascending), and the same as a set.
    lit: Vec<u32>,
    member: Vec<bool>,
    /// Shift was held when they were lit (they show the colour of taking a mark back).
    shift: bool,
    /// The mesh's colours under the light: the plugin's overlay, or the model's grey.
    base: Option<Arc<Vec<[u8; 4]>>>,
    /// The colours were written anew on the GPU (an overlay came): the light is to be laid
    /// again.
    stale: bool,
    /// The triangles across each edge, for the mesh it was worked out for (its soup).
    neighbours: Option<(Soup, Arc<Vec<[u32; 3]>>)>,
}

/// A mesh's corners, three per triangle.
type Soup = Arc<Vec<[f32; 3]>>;

/// What a view of model files follows from the settings (a plugin's view has none of it).
struct FileView {
    /// The user's printers, the main one first.
    printers: Vec<Printer>,
    options: ViewerOptions,
    /// The user changed the options here: they wait for [`ModelViewer::take_options`].
    changed: bool,
}

pub struct ModelViewer {
    mesh: Option<Arc<GpuMesh>>,
    source: Option<MeshSource>,
    /// The mesh is a part of the model: the rest is being read.
    growing: bool,
    offscreen: OffscreenView,
    view: ViewParams,
    dirty: bool,
    measure: Option<Measure>,
    saving: Option<Receiver<Result<PathBuf, String>>>,
    /// Test hook: measuring points to place once the triangles are loaded, as fractions of the
    /// view (0..1 from the top left).
    scripted_picks: Vec<egui::Vec2>,
    /// Test hook: a standard view (`top`, `front`, …) to show once the model is there.
    scripted_view: Option<String>,
    /// Render this many times the pixels the view shows (smooths edges).
    supersample: f32,
    studio: bool,
    /// Wireframe: the triangles' edges are drawn on the surface.
    wireframe: bool,
    /// The buttons over the view (standard views, measuring, wireframe, picture).
    tools: bool,
    /// They stand in the top right corner: a plugin's tools take the top left.
    tools_right: bool,
    /// How wide those buttons were when last drawn, so they end at the view's right edge
    /// (a menu button is wider than its words alone).
    bar_drawn: f32,
    /// The standard view the 3D mouse's second button showed last.
    preset: usize,
    /// Free orbit: also turn about the view axis and over the poles.
    free_orbit: bool,
    /// A plugin's printer bed (x, y in mm) drawn under the model, centred.
    bed: Option<[f32; 2]>,
    /// The printers and the bed and compass settings of a view of model files.
    file_view: Option<FileView>,
    /// The bed under the model (a plugin's, or a printer's in a view of model files), worked out
    /// for the model with these bounds.
    placed: Option<(Aabb, Option<PlacedBed>)>,
    /// The space the model is meant to fit, in the mesh's recentred coordinates: drawn as a
    /// coloured frame and kept in the picture.
    frame: Option<Aabb>,
    /// Whether the frame is shown; the toolbar's switch, kept while the plugin sends new meshes.
    frame_shown: bool,
    /// The camera fits the model alone; the frame runs out of the picture where it is larger.
    fit_model: bool,
    painting: Option<Painting>,
    /// Sizes drawn on the model (a plugin's), in the mesh's recentred coordinates.
    dimensions: Vec<super::dimensions::Dimension>,
    dimensions_ui: super::dimensions::DimensionsUi,
    /// Sizes the user typed since they were last taken: (id, millimetres).
    typed: Vec<(String, f64)>,
    /// The tree to pick on in the soup of a `MeshSource::Memory`.
    picking: Option<Arc<Bvh>>,
    light: Light,
    /// The layer G-code toolpaths are shown up to.
    layers: LayerSlider,
}

/// What the 3D mouse did since the last frame, for the viewer that has the focus.
pub struct SpaceInput {
    pub motion: CameraMotion,
    /// Seconds since the last frame.
    pub dt: f32,
    /// The buttons pressed since the last frame.
    pub presses: Vec<u8>,
}

impl SpaceInput {
    /// What the knob (its `raw` axes) and the buttons pressed since the last frame mean for a
    /// viewer's camera; `None` while the 3D mouse rests. Asks for the next frame while the knob
    /// is held, so the view keeps moving.
    pub fn read(
        ctx: &egui::Context,
        config: &meshgrove_core::spacemouse::SpaceMouseConfig,
        raw: [f32; 6],
        presses: Vec<u8>,
    ) -> Option<SpaceInput> {
        let motion = config.camera(config.process(raw));
        if motion.is_still() && presses.is_empty() {
            return None;
        }
        if !motion.is_still() {
            ctx.request_repaint();
        }
        Some(SpaceInput { motion, dt: ctx.input(|i| i.unstable_dt).min(0.1), presses })
    }
}

impl ModelViewer {
    pub fn new() -> ModelViewer {
        ModelViewer {
            mesh: None,
            source: None,
            growing: false,
            offscreen: OffscreenView::default(),
            view: orbit_view(),
            dirty: true,
            measure: None,
            saving: None,
            scripted_picks: Vec::new(),
            scripted_view: None,
            supersample: 1.0,
            studio: false,
            wireframe: false,
            preset: 0,
            free_orbit: false,
            tools: true,
            tools_right: false,
            bar_drawn: 0.0,
            bed: None,
            file_view: None,
            placed: None,
            frame: None,
            frame_shown: true,
            fit_model: false,
            painting: None,
            picking: None,
            dimensions: Vec::new(),
            dimensions_ui: Default::default(),
            typed: Vec::new(),
            light: Light::default(),
            layers: LayerSlider::default(),
        }
    }

    /// The colours the mesh shows now, one per triangle (a plugin's overlay, or its grey): what
    /// the lit surface goes back to.
    #[cfg_attr(not(feature = "plugins"), allow(dead_code))]
    pub fn set_base_colors(&mut self, colors: Arc<Vec<[u8; 4]>>) {
        self.light.base = Some(colors);
        // Written over the light: it is laid again.
        self.light.stale = true;
    }

    /// Draws again (the mesh's colours changed on the GPU).
    #[cfg_attr(not(feature = "plugins"), allow(dead_code))]
    pub fn redraw(&mut self) {
        self.dirty = true;
    }

    /// Paints with `mode`, or (`None`) turns the model with the left button again. A stroke
    /// under way ends.
    #[cfg_attr(not(feature = "plugins"), allow(dead_code))]
    pub fn set_paint(&mut self, mode: Option<PaintMode>) {
        match (&mut self.painting, mode) {
            (Some(p), Some(mode)) => {
                p.mode = mode;
                p.leaving = false;
            }
            (painting @ None, Some(mode)) => {
                self.measure = None;
                *painting = Some(Painting {
                    mode,
                    gestures: Gestures::default(),
                    stroke: None,
                    outbox: Outbox::default(),
                    hover: None,
                    leaving: false,
                });
            }
            (painting, None) => {
                // What is still on its way goes out first.
                if let Some(p) = painting.as_mut() {
                    p.outbox.end();
                    if !p.outbox.is_empty() {
                        (p.gestures, p.stroke, p.hover, p.leaving) = (Gestures::default(), None, None, true);
                        return;
                    }
                }
                *painting = None;
            }
        }
    }

    /// The tree to pick on in the triangles of the shown `MeshSource::Memory` (built off the UI
    /// thread); without one small meshes are picked on triangle by triangle.
    #[cfg_attr(not(feature = "plugins"), allow(dead_code))]
    pub fn set_picking(&mut self, tree: Option<Arc<Bvh>>) {
        self.picking = tree;
    }

    /// Picks and strokes for the plugin, in recentred coordinates; nothing while it is `busy`.
    #[cfg_attr(not(feature = "plugins"), allow(dead_code))]
    pub fn take_paint(&mut self, busy: bool) -> Vec<paint::Out<SurfaceHit>> {
        let Some(p) = &mut self.painting else { return Vec::new() };
        let out = p.outbox.take(busy, std::time::Instant::now());
        if p.leaving && p.outbox.is_empty() {
            self.painting = None;
        }
        out
    }

    /// A printer bed (x, y in mm) under the model, centred on it; `None`: none.
    #[cfg_attr(not(feature = "plugins"), allow(dead_code))]
    pub fn set_bed(&mut self, bed: Option<[f32; 2]>) {
        let bed = bed.filter(|b| b[0] > 0.0 && b[1] > 0.0);
        if self.bed != bed {
            self.bed = bed;
            self.placed = None;
        }
    }

    /// Makes this a view of model files, following the settings: the user's printers (the main
    /// one first) and what shows besides the model (the bed, the compass). Call it every frame
    /// before [`ModelViewer::ui`]; what the user changes here comes back by
    /// [`ModelViewer::take_options`].
    pub fn follow_options(&mut self, printers: &[Printer], options: &ViewerOptions) {
        match &mut self.file_view {
            Some(view) if view.printers == printers && view.options == *options => return,
            Some(view) => {
                view.printers = printers.to_vec();
                view.options = options.clone();
            }
            None => {
                self.file_view =
                    Some(FileView { printers: printers.to_vec(), options: options.clone(), changed: false });
            }
        }
        // The bed may come, go or change, and the camera with it.
        self.placed = None;
        self.dirty = true;
    }

    /// The options as the user changed them in this view (its menus, its keys) since the last
    /// call: for the settings.
    pub fn take_options(&mut self) -> Option<ViewerOptions> {
        let view = self.file_view.as_mut().filter(|v| v.changed)?;
        view.changed = false;
        Some(view.options.clone())
    }

    /// Changes the options of a view of model files as the user asked.
    fn change_options(&mut self, change: impl FnOnce(&mut ViewerOptions)) {
        let Some(view) = &mut self.file_view else { return };
        change(&mut view.options);
        view.changed = true;
        self.placed = None;
        self.dirty = true;
    }

    /// Shows or hides the print bed (the B key) in a view of model files.
    pub fn toggle_bed(&mut self) {
        self.change_options(|o| o.bed = !o.bed);
    }

    /// Shows standard view `index` of [`PRESETS`] (see [`pressed_view`]).
    pub fn show_preset(&mut self, index: usize) {
        if let Some(preset) = PRESETS.get(index) {
            self.view = self.looking_from(preset.azimuth, preset.elevation);
            self.dirty = true;
        }
    }

    /// The bed under a model with the bounds `model`: the plugin's, or in a view of model files
    /// the bed of the printer the settings choose, while it is shown.
    fn bed_for(&self, model: &Aabb) -> Option<PlacedBed> {
        if let Some(size) = self.bed {
            return Some(PlacedBed::plate(size, model));
        }
        let view = self.file_view.as_ref().filter(|v| v.options.bed)?;
        let size = model.size().to_array();
        let (printer, fit) = bed::choose(size, &view.printers, view.options.bed_printer.as_deref())?;
        Some(PlacedBed::of(printer, fit, model))
    }

    /// Works out the bed under the model, once for its bounds.
    fn place_bed(&mut self, model: Aabb) {
        if self.placed.as_ref().is_none_or(|(bounds, _)| *bounds != model) {
            self.placed = Some((model, self.bed_for(&model)));
        }
    }

    /// The bed under the model with the bounds `model`, as worked out for them.
    fn placed_bed(&self, model: &Aabb) -> Option<&PlacedBed> {
        self.placed.as_ref().filter(|(bounds, _)| bounds == model).and_then(|(_, bed)| bed.as_ref())
    }

    /// The printer's bed the camera keeps in the picture with the model (a plugin's bed it
    /// leaves to run out of it).
    fn fitted_bed(&self, model: &Aabb) -> Option<&PlacedBed> {
        self.placed_bed(model).filter(|_| self.bed.is_none())
    }

    /// The space the model is meant to fit (in the mesh's recentred coordinates), drawn as a
    /// coloured frame round it; `None`: none. The camera keeps model and frame in the picture.
    #[cfg_attr(not(feature = "plugins"), allow(dead_code))]
    pub fn set_frame(&mut self, frame: Option<Aabb>) {
        if self.frame != frame {
            self.frame = frame;
            self.dirty = true;
        }
    }

    /// The sizes to draw on the model (recentred coordinates); an open field whose size is gone
    /// closes.
    #[cfg_attr(not(feature = "plugins"), allow(dead_code))]
    pub fn set_dimensions(&mut self, dimensions: Vec<super::dimensions::Dimension>) {
        if let Some(e) = &self.dimensions_ui.editing
            && !dimensions.iter().any(|d| d.id == e.id && d.edit.is_some())
        {
            self.dimensions_ui.editing = None;
        }
        // Sizes coming or going change the room the camera leaves round the model.
        if self.dimensions.is_empty() != dimensions.is_empty()
            || self.dimensions.iter().zip(&dimensions).any(|(a, b)| a.min != b.min || a.max != b.max)
        {
            self.dirty = true;
        }
        self.dimensions = dimensions;
    }

    /// The sizes the user typed since the last call: (id, millimetres).
    #[cfg_attr(not(feature = "plugins"), allow(dead_code))]
    pub fn take_typed(&mut self) -> Vec<(String, f64)> {
        std::mem::take(&mut self.typed)
    }

    /// Whether the camera fits the model alone, leaving the frame to run out of the picture.
    #[cfg_attr(not(feature = "plugins"), allow(dead_code))]
    pub fn set_fit_model(&mut self, fit: bool) {
        if self.fit_model != fit {
            self.fit_model = fit;
            self.dirty = true;
        }
    }

    /// The frame, unless the toolbar's switch hides it.
    fn shown_frame(&self) -> Option<Aabb> {
        self.frame.filter(|_| self.frame_shown)
    }

    /// What the camera keeps in the picture: the model, and the frame round it while it shows
    /// (unless it fits the model alone).
    fn fitted(&self, mesh: &GpuMesh) -> Aabb {
        self.fitted_bounds(mesh.bounds)
    }

    /// [`Self::fitted`] for a model with these bounds.
    fn fitted_bounds(&self, model: Aabb) -> Aabb {
        let fitted = match self.shown_frame().filter(|_| !self.fit_model) {
            Some(f) => Aabb { min: model.min.min(f.min), max: model.max.max(f.max) },
            None => model,
        };
        // The whole bed, as a slicer shows it.
        let fitted = match self.fitted_bed(&model) {
            Some(bed) => {
                let plate = bed.plate_bounds();
                Aabb { min: fitted.min.min(plate.min), max: fitted.max.max(plate.max) }
            }
            None => fitted,
        };
        if self.dimensions.is_empty() {
            return fitted;
        }
        // Sizes on the model: their boxes in the picture, and room round them for the lines and
        // the numbers.
        let all = self.dimensions.iter().fold(fitted, |b, d| Aabb { min: b.min.min(d.min), max: b.max.max(d.max) });
        let room = Vec3::splat(all.size().max_element() * 0.18);
        Aabb { min: all.min - room, max: all.max + room }
    }

    /// Shows or hides the buttons over the view.
    pub fn set_tools(&mut self, shown: bool) {
        self.tools = shown;
    }

    /// Picture quality of this view; changing it redraws.
    pub fn set_quality(&mut self, quality: PreviewQuality) {
        let (supersample, studio) = match quality {
            PreviewQuality::Standard => (1.0, false),
            PreviewQuality::High => (2.0, false),
            PreviewQuality::Studio => (2.0, true),
        };
        if supersample != self.supersample || studio != self.studio {
            self.supersample = supersample;
            self.studio = studio;
            self.dirty = true;
        }
    }

    /// Shows or hides the wireframe: the edges of the triangles, drawn on the surface.
    /// Puts the view's buttons in its top right corner (a plugin's tools take the top left).
    #[cfg_attr(not(feature = "plugins"), allow(dead_code))]
    pub fn set_tools_right(&mut self, right: bool) {
        self.tools_right = right;
    }

    /// How the model is looked at (camera and wireframe), to hand to the viewer of a newer
    /// mesh of the same model.
    #[cfg_attr(not(feature = "plugins"), allow(dead_code))]
    pub fn look(&self) -> (ViewParams, bool) {
        (self.view, self.wireframe)
    }

    /// Looks at the model as `look` says (see [`ModelViewer::look`]).
    #[cfg_attr(not(feature = "plugins"), allow(dead_code))]
    pub fn set_look(&mut self, (view, wireframe): (ViewParams, bool)) {
        (self.view, self.wireframe) = (view, wireframe);
        self.dirty = true;
    }

    /// Whether a mesh is shown (its camera was set for it).
    pub fn has_mesh(&self) -> bool {
        self.mesh.is_some()
    }

    pub fn toggle_wireframe(&mut self) {
        self.wireframe = !self.wireframe;
        self.dirty = true;
    }

    /// The width of the wireframe's lines in a picture that has `pixels` for each point of the
    /// interface; 0 without wireframe.
    fn edges(&self, pixels: f32) -> f32 {
        let toolpaths = self.mesh.as_ref().is_some_and(|m| m.is_toolpaths());
        if self.wireframe && !toolpaths { EDGE_POINTS * pixels } else { 0.0 }
    }

    /// Where the layer slider of G-code toolpaths stands in the view `rect`, if it is shown.
    fn layer_slider_area(&self, rect: Rect) -> Option<Rect> {
        LayerSlider::area(rect).filter(|_| self.mesh.as_ref().is_some_and(|m| m.layers().len() > 1))
    }

    /// Test hook: shows a standard view (`top`, `front`, …) as soon as the model is there.
    pub fn script_view(&mut self, name: &str) {
        self.scripted_view = Some(format!("viewer.view_{name}"));
    }

    /// Test hook: starts measuring and places these points (fractions of the view) as soon as
    /// the model's triangles are there.
    pub fn script_measure(&mut self, picks: Vec<egui::Vec2>) {
        self.measure = Some(Measure::default());
        self.scripted_picks = picks;
    }

    /// Shows `mesh` in place of the one shown, keeping the camera (a model that changes while it
    /// is being edited, as in a plugin's panel, or comes from the disk part by part).
    pub fn update_mesh(&mut self, mesh: Arc<GpuMesh>, source: MeshSource) {
        if self.mesh.is_none() {
            return self.set_mesh(Some((mesh, source)));
        }
        self.mesh = Some(mesh);
        self.source = Some(source);
        self.picking = None;
        self.light = Light { base: None, ..Light::default() };
        self.dirty = true;
        if self.measure.is_some() {
            self.measure = Some(Measure::default());
        }
    }

    /// Shows as much of a model as is read. The camera follows as the model turns out larger;
    /// what the user turned and zoomed stays, also once [`ModelViewer::set_mesh`] brings the
    /// whole of it.
    pub fn grow_mesh(&mut self, mesh: Arc<GpuMesh>, source: MeshSource) {
        if self.mesh.as_ref().is_some_and(|shown| Arc::ptr_eq(shown, &mesh)) {
            return; // As the frame before.
        }
        if self.growing && self.source.as_ref().is_some_and(|s| s.same_file(&source)) {
            self.update_mesh(mesh, source);
        } else {
            self.set_mesh(Some((mesh, source)));
            self.growing = true;
        }
    }

    /// Shows `mesh`; the camera is reset only when it is a different model.
    pub fn set_mesh(&mut self, mesh: Option<(Arc<GpuMesh>, MeshSource)>) {
        if std::mem::take(&mut self.growing)
            && let Some((whole, source)) = &mesh
            && self.source.as_ref().is_some_and(|s| s.same_file(source))
        {
            return self.update_mesh(whole.clone(), source.clone());
        }
        let (mesh, source) = match mesh {
            Some((m, s)) => (Some(m), Some(s)),
            None => (None, None),
        };
        let same = match (&self.mesh, &mesh) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if !same {
            self.mesh = mesh;
            self.source = source;
            self.picking = None;
            self.light = Light::default();
            self.layers = LayerSlider::default();
            self.reset_view();
            if self.measure.is_some() {
                self.measure = Some(Measure::default()); // other model: pick again
            }
        }
    }

    /// Moves the camera with the 3D mouse: the first button resets the view, the second shows the
    /// next standard view.
    pub fn apply_space(&mut self, input: &SpaceInput) {
        if self.mesh.is_none() {
            return;
        }
        for button in &input.presses {
            match button {
                0 => self.reset_view(),
                1 => {
                    self.show_preset(self.preset % PRESETS.len());
                    self.preset += 1;
                }
                _ => {}
            }
        }
        if !input.motion.is_still() {
            self.view = driven(&self.view, &input.motion, input.dt);
            self.dirty = true;
        }
    }

    /// Free orbit (also turning about the view axis and over the poles) or the upright orbit.
    /// Changing it keeps the direction the camera looks from.
    pub fn set_free_orbit(&mut self, free: bool) {
        if self.free_orbit != free {
            self.free_orbit = free;
            self.view.set_free(free);
            self.dirty = true;
        }
    }

    /// The orbit view from a direction, free or upright as set.
    fn looking_from(&self, azimuth_deg: f32, elevation_deg: f32) -> ViewParams {
        let mut view = ViewParams { azimuth_deg, elevation_deg, ..orbit_view() };
        view.set_free(self.free_orbit);
        view
    }

    pub fn reset_view(&mut self) {
        let start = orbit_view();
        self.view = self.looking_from(start.azimuth_deg, start.elevation_deg);
        self.dirty = true;
    }

    /// Draws the view and its tool buttons; returns a message for the status bar, if any.
    pub fn ui(&mut self, ui: &mut Ui, rs: &egui_wgpu::RenderState, renderer: &Renderer) -> Option<String> {
        let (rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        if self.painting.as_ref().is_some_and(|p| !p.leaving) {
            self.paint_input(ui, rect, &response, Some(&rs.queue));
        } else {
            self.handle_input(ui, rect, &response);
        }
        let shift = ui.input(|i| i.modifiers.shift);
        self.light_surface(&rs.queue, shift);
        let mut message = self.poll_saving();
        self.poll_triangles();
        let Some(mesh) = self.mesh.clone() else {
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                t!("viewer.no_model"),
                egui::FontId::proportional(16.0),
                ui.visuals().weak_text_color(),
            );
            return message;
        };
        if let Some(key) = self.scripted_view.take()
            && let Some(index) = PRESETS.iter().position(|p| p.label == key)
        {
            self.show_preset(index);
        }
        self.place_bed(mesh.bounds);
        let (w, h) = pixel_size(ui.ctx(), rect);
        if w < 8 || h < 8 {
            return message;
        }
        let max = rs.device.limits().max_texture_dimension_2d;
        // A software renderer keeps to the simple quality, whatever is set: twice the
        // resolution takes it four times as long.
        let (supersample, studio) = if renderer.software() { (1.0, false) } else { (self.supersample, self.studio) };
        let (w, h) = (((w as f32 * supersample) as u32).min(max), ((h as f32 * supersample) as u32).min(max));
        self.view.studio = studio;
        self.view.edges = self.edges(w as f32 / rect.width());
        self.view.layer = self.layers.layer();
        // Not where egui goes over the frame again (something else in it is laid out for the first
        // time, as in a window's first frame): nobody would see this picture.
        if !ui.ctx().will_discard() {
            if self.offscreen.ensure_size(rs, renderer, w, h) {
                self.dirty = true;
            }
            // Only re-render when something changed; the texture keeps the last frame.
            if std::mem::take(&mut self.dirty) {
                self.offscreen.render_fitted(rs, renderer, &mesh, &self.fitted(&mesh), &self.view);
            }
        }
        self.paint_bed(ui, &mesh, rect, false);
        self.paint_frame(ui, &mesh, rect, false);
        self.offscreen.paint(ui.painter(), rect);
        self.paint_bed(ui, &mesh, rect, true);
        self.paint_frame(ui, &mesh, rect, true);

        let on_compass = response.interact_pointer_pos().is_some_and(|at| self.over_compass(rect, at));
        if response.clicked() && self.measure.is_some() && !on_compass {
            self.pick(&mesh, rect, response.interact_pointer_pos());
        }
        if !self.scripted_picks.is_empty() && self.measure.as_ref().is_some_and(|m| m.triangles.is_some()) {
            for at in std::mem::take(&mut self.scripted_picks) {
                self.pick(&mesh, rect, Some(rect.min + at * rect.size()));
            }
        }
        self.paint_measure(ui, &mesh, rect);
        self.paint_dimensions(ui, &mesh, rect);
        self.paint_brush(ui, &mesh, rect);
        if self.growing {
            let mark = Rect::from_min_size(rect.right_bottom() - vec2(38.0, 38.0), vec2(32.0, 32.0));
            super::loading::paint_at(ui, mark, response.id.with("growing"));
        }
        if self.layer_slider_area(rect).is_some() && self.layers.ui(ui, rect, mesh.layers()) {
            self.dirty = true;
            ui.ctx().request_repaint();
        }
        if self.tools
            && let Some(m) = self.toolbar(ui, rect, rs, renderer, &mesh)
        {
            message = Some(m);
        }
        self.bed_switch(ui, rect, &mesh);
        self.compass(ui, rect, &response);
        message
    }

    fn handle_input(&mut self, ui: &Ui, rect: Rect, response: &egui::Response) {
        if response.dragged_by(PointerButton::Primary) {
            let roll = self.free_orbit && ui.input(|i| i.modifiers.ctrl);
            self.orbit(rect, response.drag_delta(), response.interact_pointer_pos().filter(|_| roll));
        }
        if response.dragged_by(PointerButton::Secondary) || response.dragged_by(PointerButton::Middle) {
            self.pan(rect, response.drag_delta());
        }
        // The wheel on the layer slider moves the layer.
        let on_slider =
            self.layer_slider_area(rect).zip(ui.input(|i| i.pointer.hover_pos())).is_some_and(|(a, p)| a.contains(p));
        if response.hovered() && !on_slider {
            self.zoom(ui.input(|i| i.smooth_scroll_delta.y));
        }
        let on_compass = response.interact_pointer_pos().is_some_and(|at| self.over_compass(rect, at));
        if response.double_clicked() && !on_compass {
            self.reset_view();
        }
    }

    /// Turns the model by a drag of `d` points; with `roll_at` (Ctrl in free orbit) the model
    /// follows the pointer there round the centre of the view.
    fn orbit(&mut self, rect: Rect, d: egui::Vec2, roll_at: Option<Pos2>) {
        if d == egui::Vec2::ZERO {
            return;
        }
        if let Some(pos) = roll_at {
            let (now, before) = (pos - rect.center(), pos - d - rect.center());
            let turned = (now.y.atan2(now.x) - before.y.atan2(before.x)).rem_euclid(std::f32::consts::TAU);
            let turned = if turned > std::f32::consts::PI { turned - std::f32::consts::TAU } else { turned };
            self.view.free_turn(0.0, 0.0, turned);
        } else if self.free_orbit {
            self.view.free_turn(-d.x * 0.4f32.to_radians(), -d.y * 0.4f32.to_radians(), 0.0);
        } else {
            self.view.azimuth_deg -= d.x * 0.4;
            self.view.elevation_deg = (self.view.elevation_deg + d.y * 0.4).clamp(-89.5, 89.5);
        }
        self.dirty = true;
    }

    fn pan(&mut self, rect: Rect, d: egui::Vec2) {
        if d == egui::Vec2::ZERO {
            return;
        }
        // Roughly one bounding radius per half view height at zoom 1.
        let scale = 2.2 / rect.height().max(1.0) / self.view.zoom;
        self.view.pan += glam::Vec2::new(-d.x, d.y) * scale;
        self.dirty = true;
    }

    fn zoom(&mut self, scroll: f32) {
        if scroll != 0.0 {
            self.view.zoom = (self.view.zoom * (scroll * 0.003).exp()).clamp(0.2, 50.0);
            self.dirty = true;
        }
    }

    /// The input while painting: the gesture each press starts ([`Gestures`]), and what it does.
    /// `queue` tints what is painted on the GPU (none: nothing is tinted).
    fn paint_input(&mut self, ui: &Ui, rect: Rect, response: &egui::Response, queue: Option<&wgpu::Queue>) {
        let frame = paint_frame(ui, response);
        let inside = frame.inside;
        let Some(p) = &mut self.painting else { return };
        let tool = p.mode.tool;
        let actions = p.gestures.frame(&frame, tool);
        if inside {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
        }
        for action in actions {
            match action {
                Action::Orbit(d) => self.orbit(rect, d, None),
                Action::Pan(d) => self.pan(rect, d),
                Action::Zoom(scroll) => self.zoom(scroll),
                Action::StrokeStart { erase } => {
                    if let Some(p) = &mut self.painting {
                        p.outbox.start(erase);
                        let seen = Default::default();
                        p.stroke = Some(OpenStroke { erase, last_dab: None, last_screen: None, seen });
                    }
                }
                Action::Sample(at) => self.sample(rect, at, queue),
                Action::StrokeEnd => {
                    if let Some(p) = &mut self.painting {
                        p.outbox.end();
                        p.stroke = None;
                    }
                }
                Action::Pick { at, shift } => {
                    let hit = self.hit_at(rect, at);
                    if let Some(p) = &mut self.painting {
                        p.outbox.pick(hit, shift);
                    }
                }
            }
        }
        // Under the pointer, for the brush circle (also while turning the model).
        let hover = frame.pos.filter(|_| inside).and_then(|at| self.hit_at(rect, at));
        if let Some(p) = &mut self.painting {
            if p.hover != hover {
                ui.ctx().request_repaint();
            }
            p.hover = hover;
        }
    }

    /// Paints where the pointer is, by the tool: a dab of the brush where it has moved far
    /// enough, a triangle not passed yet, a point of the drag. Tints what it paints.
    fn sample(&mut self, rect: Rect, at: Pos2, queue: Option<&wgpu::Queue>) {
        let hit = self.hit_at(rect, at);
        let (Some(p), Some(hit)) = (&mut self.painting, hit) else { return };
        let Some(stroke) = &mut p.stroke else { return };
        let mode = p.mode;
        let take = match mode.tool {
            Tool::Brush => {
                let step = (mode.radius_mm * 0.25).max(0.05);
                let far = stroke.last_dab.is_none_or(|last| last.distance(hit.point) >= step);
                if far {
                    stroke.last_dab = Some(hit.point);
                }
                far
            }
            Tool::Triangles => stroke.seen.insert(hit.triangle),
            Tool::Drag => {
                let far = stroke.last_screen.is_none_or(|last| last.distance(at) >= 3.0);
                if far {
                    stroke.last_screen = Some(at);
                }
                far
            }
            Tool::Click => false,
        };
        if !take {
            return;
        }
        let erase = stroke.erase;
        p.outbox.add(hit);
        let tint = if erase { mode.erase_tint } else { mode.tint };
        let (Some(color), Some(mesh), Some(queue)) = (tint, &self.mesh, queue) else { return };
        let triangles = match (mode.tool, &self.picking, &self.source) {
            (Tool::Brush, Some(tree), Some(MeshSource::Memory { soup, .. })) => {
                tree.sphere(soup, hit.point, mode.radius_mm.max(0.0))
            }
            (Tool::Brush | Tool::Triangles, ..) => vec![hit.triangle],
            _ => Vec::new(),
        };
        if !triangles.is_empty() && mesh.tint_triangles(queue, &triangles, color) {
            self.dirty = true;
        }
    }

    /// Where the view's point `at` meets the model: the tree if there is one, else (small
    /// meshes) every triangle.
    fn hit_at(&self, rect: Rect, at: Pos2) -> Option<SurfaceHit> {
        let (Some(mesh), Some(MeshSource::Memory { soup, .. })) = (&self.mesh, &self.source) else { return None };
        let ndc = Vec2::new(
            (at.x - rect.center().x) / (rect.width() * 0.5),
            (rect.center().y - at.y) / (rect.height() * 0.5),
        );
        let (origin, dir) = view_ray(&self.fitted(mesh), &self.view, rect.aspect_ratio(), ndc);
        let (t, triangle) = match &self.picking {
            Some(tree) => tree.ray(soup, origin, dir)?,
            None if soup.len() / 3 <= PICK_WITHOUT_TREE => meshgrove_core::mesh::ray_hit_triangle(soup, origin, dir)?,
            None => return None,
        };
        let tri = soup.as_chunks::<3>().0.get(triangle as usize)?;
        let normal = meshgrove_core::mesh::triangle_normal(tri);
        let normal = if normal.dot(dir) > 0.0 { -normal } else { normal };
        Some(SurfaceHit { triangle, point: origin + dir * t, normal })
    }

    /// Lights up the smooth surface under the pointer while the click tool asks for it, and
    /// gives what was lit its own colour back (when the pointer moves to another surface,
    /// leaves the model, or the tool changes).
    fn light_surface(&mut self, queue: &wgpu::Queue, shift: bool) {
        let wanted = self.painting.as_ref().and_then(|p| {
            let degrees = p.mode.surface_degrees.filter(|_| p.mode.tool == Tool::Click && !p.leaving)?;
            Some((p.hover?.triangle, degrees))
        });
        let (Some(mesh), Some(MeshSource::Memory { soup, .. })) = (self.mesh.clone(), &self.source) else { return };
        let soup = soup.clone();
        let light = &mut self.light;
        let same = match wanted {
            Some((t, _)) => light.member.get(t as usize).copied().unwrap_or(false) && light.shift == shift,
            None => light.lit.is_empty(),
        };
        if same && !light.stale {
            return;
        }
        let triangles = soup.len() / 3;
        let base_of = |base: &Option<Arc<Vec<[u8; 4]>>>, t: u32| {
            base.as_ref().and_then(|b| b.get(t as usize).copied()).unwrap_or_else(meshgrove_render::default_model_color)
        };
        let new: Vec<u32> = match wanted {
            Some(_) if same => light.lit.clone(),
            Some((t, degrees)) => {
                let fresh = light.neighbours.as_ref().is_none_or(|(of, _)| !Arc::ptr_eq(of, &soup));
                if fresh {
                    light.neighbours = Some((soup.clone(), Arc::new(super::surface_light::neighbours(&soup))));
                }
                let (_, neighbours) = light.neighbours.as_ref().expect("worked out above");
                super::surface_light::surface(&soup, neighbours, t, degrees)
            }
            None => Vec::new(),
        };
        // Back to their own colour: what was lit and is not any more (all of it, when the
        // colours were written anew, as the light is laid again below).
        let mut member = vec![false; triangles];
        for &t in &new {
            if let Some(m) = member.get_mut(t as usize) {
                *m = true;
            }
        }
        let back: Vec<u32> =
            light.lit.iter().copied().filter(|&t| !member.get(t as usize).copied().unwrap_or(false)).collect();
        for (colour, list) in super::surface_light::by_colour(&back, |t| base_of(&light.base, t)) {
            mesh.tint_triangles(queue, &list, colour);
        }
        // Light blue for a mark; the brush's erasing blue with Shift, which takes one back.
        let glow = if shift { [0x3B, 0xA3, 0xFF] } else { [0x25, 0xD9, 0xF0] };
        for (colour, list) in
            super::surface_light::by_colour(&new, |t| super::surface_light::lit(base_of(&light.base, t), glow, 0.6))
        {
            mesh.tint_triangles(queue, &list, colour);
        }
        light.lit = new;
        light.member = member;
        light.shift = shift;
        light.stale = false;
        self.dirty = true;
    }

    /// The brush's circle on the surface under the pointer (its radius in mm, so it shrinks
    /// with distance and leans with the surface); a dot for the other tools.
    fn paint_brush(&self, ui: &Ui, mesh: &GpuMesh, rect: Rect) {
        let Some(p) = &self.painting else { return };
        let Some(hit) = p.hover else { return };
        let bounds = self.fitted(mesh);
        let to_screen = |v: Vec3| {
            project_point(&bounds, &self.view, rect.aspect_ratio(), v)
                .map(|n| pos2(rect.center().x + n.x * rect.width() * 0.5, rect.center().y - n.y * rect.height() * 0.5))
        };
        let painter = ui.painter_at(rect);
        let shift = ui.input(|i| i.modifiers.shift);
        let color = if p.stroke.as_ref().is_some_and(|s| s.erase) || (p.stroke.is_none() && shift) {
            Color32::from_rgb(0x3B, 0xA3, 0xFF)
        } else {
            Color32::from_rgb(255, 196, 0)
        };
        if p.mode.tool != Tool::Brush {
            if let Some(at) = to_screen(hit.point) {
                painter.circle(at, 3.0, color, Stroke::new(1.0, Color32::BLACK));
            }
            return;
        }
        let points: Option<Vec<Pos2>> = brush_circle(hit.point, hit.normal, p.mode.radius_mm, 48)
            .into_iter()
            .map(|v| to_screen(hit.point + (v - hit.point) + hit.normal * 0.01))
            .collect();
        if let Some(points) = points {
            painter.add(egui::Shape::closed_line(points.clone(), Stroke::new(2.5, Color32::from_black_alpha(140))));
            painter.add(egui::Shape::closed_line(points, Stroke::new(1.5, color)));
        }
    }

    /// Small buttons over the top-left corner: standard views, measuring, wireframe, picture
    /// export.
    fn toolbar(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        rs: &egui_wgpu::RenderState,
        renderer: &Renderer,
        mesh: &GpuMesh,
    ) -> Option<String> {
        let mut message = None;
        let height = solidcraft_theme::Tokens::get().control_height;
        let bar = Rect::from_min_size(rect.min + vec2(6.0, 6.0), vec2(rect.width() - 12.0, height));
        let mut child =
            ui.new_child(egui::UiBuilder::new().max_rect(bar).layout(egui::Layout::left_to_right(egui::Align::Center)));
        let ui = &mut child;
        ui.spacing_mut().item_spacing.x = 4.0;
        // One kind of button along the bar, all as high as the menu's. Where the view is too
        // narrow for their words, the signs alone stand (the words are in the tooltips).
        use super::settings_kit::{bar_button_if, bar_button_width};
        // Toolpaths have no surface to measure on and no triangles for a wireframe.
        let triangles = !mesh.is_toolpaths();
        let can_measure = self.painting.as_ref().is_none_or(|p| p.leaving) && triangles;
        let words = [
            (true, format!("🎥 {} ▾", t!("viewer.views"))),
            (can_measure, format!("📏 {}", t!("viewer.measure"))),
            (self.frame.is_some(), format!("⬜ {}", t!("viewer.frame"))),
            (triangles, format!("🕸 {}", t!("viewer.wireframe"))),
            (true, format!("📷 {}", t!("viewer.picture"))),
        ];
        let needed: f32 =
            words.iter().filter(|(shown, _)| *shown).map(|(_, text)| bar_button_width(ui, text) + 4.0).sum();
        // In the top right corner they leave most of the width to a plugin's tools, and stand as
        // far right as they reach.
        // Beside a plugin's tools only their signs stand (the words are in the tooltips).
        let short = self.tools_right || needed > bar.width();
        if self.tools_right {
            let signs: f32 = ["🎥 ▾", "📏", "⬜", "🕸", "📷"]
                .iter()
                .zip(&words)
                .filter(|(_, (shown, _))| *shown)
                .map(|(sign, _)| bar_button_width(ui, sign) + 4.0)
                .sum();
            let width = if short { signs } else { needed };
            // What they took when last drawn, once they were; the first frame goes by the words.
            let width = if self.bar_drawn > 0.0 { self.bar_drawn } else { width };
            ui.add_space((bar.width() - width).max(0.0));
        }
        let start = ui.cursor().min.x;
        let label = |index: usize, sign: &str| if short { sign.to_owned() } else { words[index].1.clone() };
        let views = super::menus::button(ui, &label(0, "🎥 ▾"), |ui| {
            for (index, preset) in PRESETS.iter().enumerate() {
                if super::menus::item_key(ui, "camera", &t!(preset.label), preset.key.name()) {
                    self.show_preset(index);
                }
            }
            self.view_options_menu(ui);
        });
        if short {
            views.response.on_hover_text(t!("viewer.views"));
        }
        // While painting the left button is the tool's: no measuring.
        let measuring = self.measure.is_some();
        if can_measure
            && bar_button_if(ui, &label(1, "📏"), !self.growing, measuring)
                .on_hover_text(t!("viewer.measure_hint"))
                .clicked()
        {
            self.measure = if measuring { None } else { Some(Measure::default()) };
        }
        if self.frame.is_some()
            && bar_button_if(ui, &label(2, "⬜"), true, self.frame_shown)
                .on_hover_text(t!("viewer.frame_hint"))
                .clicked()
        {
            self.frame_shown = !self.frame_shown;
            self.dirty = true;
        }
        if triangles
            && bar_button_if(ui, &label(3, "🕸"), true, self.wireframe)
                .on_hover_text(t!("viewer.wireframe_hint"))
                .clicked()
        {
            self.toggle_wireframe();
        }
        let saving = self.saving.is_some();
        let picture = bar_button_if(ui, &label(4, "📷"), !saving && !self.growing, false)
            .on_hover_text(t!("viewer.picture_hint"));
        if picture.clicked() {
            message = self.save_picture(rs, renderer, mesh, rect.size()).err();
        }
        let drawn = picture.rect.right() - start;
        if (drawn - self.bar_drawn).abs() > 0.5 {
            // Stand right from the next frame on.
            self.bar_drawn = drawn;
            ui.ctx().request_repaint();
        }
        message
    }

    /// Renders the current view (`shown` points large on screen) large and writes it as PNG on
    /// a thread.
    fn save_picture(
        &mut self,
        rs: &egui_wgpu::RenderState,
        renderer: &Renderer,
        mesh: &GpuMesh,
        shown: egui::Vec2,
    ) -> Result<(), String> {
        let aspect = shown.x / shown.y;
        let (w, h) =
            if aspect >= 1.0 { (PICTURE_SIZE, PICTURE_SIZE / aspect) } else { (PICTURE_SIZE * aspect, PICTURE_SIZE) };
        // The wireframe's lines as wide as on screen, measured against the model.
        let view = ViewParams { edges: self.edges(w / shown.x), ..self.view };
        let image = renderer
            .render_image(&rs.device, &rs.queue, mesh, &view, w.round() as u32, h.round() as u32)
            .map_err(|e| t!("toast.picture_failed", error = e.to_string()).into_owned())?;
        let name = match &self.source {
            Some(MeshSource::File { path, .. }) => path.file_stem().map(|s| s.to_string_lossy().into_owned()),
            Some(MeshSource::Memory { name, .. }) => Some(name.clone()),
            None => None,
        }
        .unwrap_or_else(|| "model".to_owned());
        let dir = dirs::picture_dir().or_else(dirs::home_dir).unwrap_or_default().join("Meshgrove");
        let stamp = chrono::Local::now().format("%Y-%m-%d_%H-%M-%S");
        let path = dir.join(format!("{name}_{stamp}.png"));
        let (tx, rx) = bounded(1);
        std::thread::spawn(move || {
            let result = std::fs::create_dir_all(&dir)
                .map_err(|e| e.to_string())
                .and_then(|()| image.save(&path).map_err(|e| e.to_string()))
                .map(|()| path);
            let _ = tx.send(result);
        });
        self.saving = Some(rx);
        Ok(())
    }

    fn poll_saving(&mut self) -> Option<String> {
        let result = self.saving.as_ref()?.try_recv().ok()?;
        self.saving = None;
        Some(match result {
            Ok(path) => t!("toast.picture_saved", path = path.display().to_string()).into_owned(),
            Err(e) => t!("toast.picture_failed", error = e).into_owned(),
        })
    }

    /// Starts loading the triangles when measuring needs them; collects them when ready.
    fn poll_triangles(&mut self) {
        let Some(measure) = self.measure.as_mut().filter(|_| !self.growing) else { return };
        if let Some(rx) = &measure.loading {
            if let Ok(result) = rx.try_recv() {
                measure.loading = None;
                match result {
                    Ok(soup) => measure.triangles = Some(Arc::new(soup)),
                    Err(e) => measure.error = Some(e),
                }
            }
            return;
        }
        if measure.triangles.is_some() || measure.error.is_some() {
            return;
        }
        let (path, kind, plate) = match self.source.clone() {
            Some(MeshSource::File { path, kind, plate }) => (path, kind, plate),
            Some(MeshSource::Memory { soup, .. }) => {
                measure.triangles = Some(soup);
                return;
            }
            None => return,
        };
        let (tx, rx) = bounded(1);
        std::thread::spawn(move || {
            let _ = tx.send(crate::meshes::load_triangles(&path, kind, plate));
        });
        measure.loading = Some(rx);
    }

    /// Puts a measuring point where the click hits the model.
    fn pick(&mut self, mesh: &GpuMesh, rect: Rect, pointer: Option<Pos2>) {
        let bounds = self.fitted(mesh);
        let (Some(measure), Some(pos)) = (&mut self.measure, pointer) else { return };
        let Some(soup) = &measure.triangles else { return };
        let ndc = Vec2::new(
            (pos.x - rect.center().x) / (rect.width() * 0.5),
            (rect.center().y - pos.y) / (rect.height() * 0.5),
        );
        let (origin, dir) = view_ray(&bounds, &self.view, rect.aspect_ratio(), ndc);
        let Some(t) = meshgrove_core::mesh::ray_hit(soup, origin, dir) else { return };
        if measure.points.len() >= 2 {
            measure.points.clear();
        }
        measure.points.push(origin + dir * t);
    }

    /// The bed under the model: what lies behind the picture of the model (`front` false) or in
    /// front of it.
    fn paint_bed(&self, ui: &Ui, mesh: &GpuMesh, rect: Rect, front: bool) {
        let Some(bed) = self.placed_bed(&mesh.bounds) else { return };
        let screen = Screen::new(view_projection(&self.fitted(mesh), &self.view, rect.aspect_ratio()), rect);
        let ink = ui.visuals().widgets.noninteractive.fg_stroke.color;
        let volume = self.bed.is_none() && self.file_view.as_ref().is_some_and(|v| v.options.build_volume);
        bed.paint(&ui.painter_at(rect), &screen, ink, front, volume);
    }

    /// The rows the views menu of a view of model files adds under the views: the bed, the
    /// build volume and the compass.
    fn view_options_menu(&mut self, ui: &mut Ui) {
        let Some(view) = &self.file_view else { return };
        let (mut options, no_printers) = (view.options.clone(), view.printers.is_empty());
        super::menus::separator(ui);
        let bed = if no_printers {
            super::menus::step(ui, "", &t!("viewer.bed"), false, false).on_hover_text(t!("viewer.bed_no_printers"))
        } else {
            super::menus::check_key(ui, &t!("viewer.bed"), "B", &mut options.bed).on_hover_text(t!("viewer.bed_hint"))
        };
        let volume = super::menus::check_key(ui, &t!("viewer.build_volume"), "", &mut options.build_volume)
            .on_hover_text(t!("viewer.build_volume_hint"));
        let compass = super::menus::check_key(ui, &t!("viewer.compass"), "", &mut options.compass)
            .on_hover_text(t!("viewer.compass_hint"));
        if bed.changed() || volume.changed() || compass.changed() {
            self.change_options(|o| *o = options);
        }
    }

    /// The printer under the model and the quick switch to another one: a small button in the
    /// bottom left corner while the bed shows (not while measuring, whose result stands there).
    fn bed_switch(&mut self, ui: &mut Ui, rect: Rect, mesh: &GpuMesh) {
        if !self.tools || self.measure.is_some() || self.bed.is_some() {
            return;
        }
        let (Some(view), Some(bed)) = (&self.file_view, self.placed_bed(&mesh.bounds)) else { return };
        let mark = match bed.fit {
            Fit::Fits => String::new(),
            Fit::Rotated(angle) => format!(" ↻ {}°", super::details::angle(angle)),
            Fit::TooBig(_) => " ✖".to_owned(),
        };
        let hint = super::details::fit_text(bed.fit, &bed.name);
        let height = solidcraft_theme::Tokens::get().control_height;
        let room = Rect::from_min_size(
            pos2(rect.left() + 6.0, rect.bottom() - 6.0 - height),
            vec2(rect.width() - 12.0, height),
        );
        let mut child = ui
            .new_child(egui::UiBuilder::new().max_rect(room).layout(egui::Layout::left_to_right(egui::Align::Center)));
        let full = format!("🖶 {}{mark} ▾", bed.name);
        let label = if super::settings_kit::bar_button_width(&child, &full) <= room.width() {
            full
        } else {
            format!("🖶{mark} ▾")
        };
        let (mut chosen, printers) = (view.options.bed_printer.clone(), &view.printers);
        let size = mesh.bounds.size().to_array();
        let menu = super::menus::button(&mut child, &label, |ui| {
            let auto = bed::choose(size, printers, None).map(|(p, _)| p.name.clone()).unwrap_or_default();
            let mut picked = super::menus::choice(ui, &mut chosen, None, "", &t!("viewer.bed_auto", printer = auto));
            super::menus::separator(ui);
            for p in printers {
                let volume = crate::i18n::compact_size([p.x, p.y, p.z]);
                picked |= super::menus::choice_noted(ui, &mut chosen, Some(p.name.clone()), &p.name, &volume);
            }
            picked
        });
        menu.response.on_hover_text(hint);
        if menu.inner == Some(true) {
            self.change_options(|o| o.bed_printer = chosen);
        }
    }

    /// Where the compass stands in a view filling `rect`, while it shows: in the top right
    /// corner, under the row of buttons, in a view of model files large enough for it.
    fn compass_centre(&self, rect: Rect) -> Option<Pos2> {
        let shown = self.tools && self.painting.is_none() && self.file_view.as_ref().is_some_and(|v| v.options.compass);
        shown.then(|| compass_spot(rect, self.layer_slider_area(rect).is_some())).flatten()
    }

    /// Whether `at` is on the compass (its circle or its home button): a click there is the
    /// compass's.
    fn over_compass(&self, rect: Rect, at: Pos2) -> bool {
        self.compass_centre(rect).is_some_and(|c| {
            c.distance(at) <= COMPASS_RADIUS
                || Rect::from_center_size(c - vec2(37.0, 37.0), vec2(28.0, 28.0)).contains(at)
        })
    }

    /// The view compass from the kit: a click on an axis looks from there, its home button
    /// goes back to the angled view. Dragging on it turns the model as anywhere in the view.
    fn compass(&mut self, ui: &mut Ui, rect: Rect, response: &egui::Response) {
        use solidcraft_ui_kit::view_compass::{self, Compass, ViewAction, ViewAxes};
        let Some(centre) = self.compass_centre(rect) else { return };
        let (to_eye, right, up, _) = self.view.axes();
        let axis = |v: Vec3| v.as_dvec3().to_array();
        let compass = Compass {
            clip: rect,
            centre,
            axes: ViewAxes { right: axis(right), up: axis(up), back: axis(to_eye) },
            hover: response.hover_pos(),
            orbiting: response.dragged(),
            snap_hint: false,
            home_label: t!("viewer.view_iso").into_owned(),
        };
        match ui.push_id("view-compass", |ui| view_compass::show(ui, &compass)).inner {
            Some(ViewAction::Snap { axis, .. }) => {
                if let Some(index) = preset_from(axis) {
                    self.show_preset(index);
                }
            }
            Some(ViewAction::Home) => self.reset_view(),
            None => {}
        }
    }

    /// The plugin's sizes on the model, each on an edge facing the camera; a click on one types
    /// a new size.
    fn paint_dimensions(&mut self, ui: &mut Ui, mesh: &GpuMesh, rect: Rect) {
        if self.dimensions.is_empty() {
            return;
        }
        let (bounds, aspect, view) = (self.fitted(mesh), rect.aspect_ratio(), &self.view);
        let project = |p: Vec3| {
            project_point(&bounds, view, aspect, p)
                .map(|n| pos2(rect.center().x + n.x * rect.width() * 0.5, rect.center().y - n.y * rect.height() * 0.5))
        };
        let towards = |p: Vec3| {
            let ndc = project_point(&bounds, view, aspect, p).unwrap_or(Vec2::ZERO);
            view_ray(&bounds, view, aspect, ndc).1
        };
        let placed: Vec<_> =
            self.dimensions.iter().map(|d| super::dimensions::place(d, &project, &towards, rect)).collect();
        let units = meshgrove_core::config::display_units();
        let typed = super::dimensions::show(ui, rect, &self.dimensions, &placed, &mut self.dimensions_ui, units);
        self.typed.extend(typed);
    }

    /// The frame round the model. Called twice: before the picture of the model for what lies
    /// behind it (`front` false: the faces and edges turned away from the camera), and after it
    /// for what is in front. Sides the model sticks out of are red, and their edges always drawn
    /// over the model, so a model too large for its space shows from any direction.
    fn paint_frame(&self, ui: &Ui, mesh: &GpuMesh, rect: Rect, front: bool) {
        let Some(frame) = self.shown_frame() else { return };
        let (bounds, aspect) = (self.fitted(mesh), rect.aspect_ratio());
        let to_screen = |p: Vec3| {
            project_point(&bounds, &self.view, aspect, p)
                .map(|n| pos2(rect.center().x + n.x * rect.width() * 0.5, rect.center().y - n.y * rect.height() * 0.5))
        };
        // The direction the camera looks along at a point.
        let towards = |p: Vec3| {
            let ndc = project_point(&bounds, &self.view, aspect, p).unwrap_or(Vec2::ZERO);
            view_ray(&bounds, &self.view, aspect, ndc).1
        };
        let painter = ui.painter_at(rect);
        let (fits, over) = (Color32::from_rgb(0x3B, 0xA3, 0xFF), Color32::from_rgb(0xFF, 0x4D, 0x4D));
        let corners = frame_corners(&frame);
        let quad = |ids: [usize; 4]| ids.into_iter().map(|i| to_screen(corners[i])).collect::<Option<Vec<Pos2>>>();
        let flat = (0..3).find(|&a| frame.size()[a] < 1e-3);
        let mut exceeded = frame_exceeded(&frame, &mesh.bounds);
        let away = match flat {
            // A rectangle: all of it is behind the model when the camera looks at it from the
            // model's side. What stands on it does not stick out of it.
            Some(axis) => {
                (exceeded[2 * axis], exceeded[2 * axis + 1]) = (false, false);
                let normal = Vec3::AXES[axis];
                let side = normal.dot(mesh.bounds.center() - frame.min);
                [side * normal.dot(-towards(frame.center())) >= 0.0; 6]
            }
            None => frame_faces_away(&frame, towards),
        };
        for (face, ids) in FRAME_FACES.iter().enumerate() {
            // Of a rectangle only the one face; of a box the far faces lightly, and red panes
            // where the model comes through.
            let shown = match flat {
                Some(axis) => face == 2 * axis,
                None => away[face] || exceeded[face],
            };
            if shown
                && away[face] != front
                && let Some(points) = quad(*ids)
            {
                let fill = if exceeded[face] { over.gamma_multiply(0.16) } else { fits.gamma_multiply(0.10) };
                painter.add(egui::Shape::convex_polygon(points, fill, Stroke::NONE));
            }
        }
        for (ends, faces) in frame_edges() {
            // Of a rectangle, not the edges across its thickness.
            if flat.is_some_and(|axis| faces.iter().all(|f| f / 2 != axis)) {
                continue;
            }
            let red = faces.iter().any(|&f| exceeded[f]);
            let behind = away[faces[0]] && away[faces[1]] && !red;
            if behind != front
                && let (Some(a), Some(b)) = (to_screen(corners[ends[0]]), to_screen(corners[ends[1]]))
            {
                let stroke = match (red, front) {
                    (true, _) => Stroke::new(2.0, over),
                    (false, true) => Stroke::new(1.5, fits),
                    (false, false) => Stroke::new(1.0, fits.gamma_multiply(0.7)),
                };
                painter.line_segment([a, b], stroke);
            }
        }
    }

    fn paint_measure(&self, ui: &Ui, mesh: &GpuMesh, rect: Rect) {
        let Some(measure) = &self.measure else { return };
        let painter = ui.painter_at(rect);
        let accent = Color32::from_rgb(255, 196, 0);
        let bounds = self.fitted(mesh);
        let to_screen = |p: Vec3| {
            project_point(&bounds, &self.view, rect.aspect_ratio(), p)
                .map(|n| pos2(rect.center().x + n.x * rect.width() * 0.5, rect.center().y - n.y * rect.height() * 0.5))
        };
        let screen: Vec<Pos2> = measure.points.iter().filter_map(|&p| to_screen(p)).collect();
        if let [a, b] = screen[..] {
            painter.line_segment([a, b], Stroke::new(2.0, accent));
        }
        for p in &screen {
            painter.circle(*p, 4.5, accent, Stroke::new(1.5, Color32::BLACK));
        }
        let text = match (&measure.error, measure.loading.is_some(), &measure.points[..]) {
            (Some(e), _, _) => e.clone(),
            (None, true, _) => t!("viewer.measure_loading").into_owned(),
            (None, false, [a, b]) => {
                let d = *b - *a;
                format!(
                    "{}   (ΔX {} · ΔY {} · ΔZ {})",
                    i18n::length(d.length()),
                    i18n::length_value(d.x.abs()),
                    i18n::length_value(d.y.abs()),
                    i18n::length_value(d.z.abs())
                )
            }
            (None, false, [_]) => t!("viewer.measure_second").into_owned(),
            (None, false, _) => t!("viewer.measure_first").into_owned(),
        };
        let galley = painter.layout_no_wrap(text, egui::FontId::proportional(13.0), Color32::WHITE);
        let pos = pos2(rect.center().x - galley.size().x / 2.0, rect.bottom() - galley.size().y - 10.0);
        painter.rect_filled(Rect::from_min_size(pos, galley.size()).expand(5.0), 5.0, Color32::from_black_alpha(170));
        painter.galley(pos, galley, Color32::WHITE);
    }
}

/// What the pointer and keys did this frame, for the paint gestures. Everything that takes the
/// context's lock (a `Response`'s hover and click state, `ctx` calls) is read before the
/// input is looked at: egui's lock is not re-entrant, so calling one inside `input(|i| …)`
/// deadlocks.
fn paint_frame(ui: &Ui, response: &egui::Response) -> paint::Frame {
    let buttons = [
        (PointerButton::Primary, paint::Button::Primary),
        (PointerButton::Secondary, paint::Button::Secondary),
        (PointerButton::Middle, paint::Button::Middle),
    ];
    let inside = response.hovered();
    let double_clicked = response.double_clicked();
    ui.input(|i| paint::Frame {
        pos: i.pointer.latest_pos(),
        inside,
        shift: i.modifiers.shift,
        pressed: buttons.iter().filter(|(b, _)| i.pointer.button_pressed(*b)).map(|(_, p)| *p).collect(),
        released: buttons.iter().filter(|(b, _)| i.pointer.button_released(*b)).map(|(_, p)| *p).collect(),
        delta: i.pointer.delta(),
        scroll: i.smooth_scroll_delta.y,
        double_clicked,
    })
}

/// `n` points of the circle of `radius` round `centre` in the plane across `normal`.
fn brush_circle(centre: Vec3, normal: Vec3, radius: f32, n: usize) -> Vec<Vec3> {
    let normal = normal.try_normalize().unwrap_or(Vec3::Z);
    let u = normal.any_orthonormal_vector();
    let v = normal.cross(u);
    (0..n)
        .map(|i| {
            let a = i as f32 / n as f32 * std::f32::consts::TAU;
            centre + (u * a.cos() + v * a.sin()) * radius
        })
        .collect()
}

/// The corners of a frame, numbered by bits: 1 = far in x, 2 = far in y, 4 = far in z.
fn frame_corners(frame: &Aabb) -> [Vec3; 8] {
    std::array::from_fn(|i| {
        let pick = |axis: usize| if i >> axis & 1 == 1 { frame.max[axis] } else { frame.min[axis] };
        Vec3::new(pick(0), pick(1), pick(2))
    })
}

/// The corners of a frame's faces, in order round each: face `2 * axis` is the near one along
/// that axis, `2 * axis + 1` the far one.
const FRAME_FACES: [[usize; 4]; 6] =
    [[0, 2, 6, 4], [1, 3, 7, 5], [0, 1, 5, 4], [2, 3, 7, 6], [0, 1, 3, 2], [4, 5, 7, 6]];

/// The twelve edges of a frame: the two corners each joins and the two faces it lies between.
fn frame_edges() -> impl Iterator<Item = ([usize; 2], [usize; 2])> {
    (0..3).flat_map(|along| {
        let (b, c) = ((along + 1) % 3, (along + 2) % 3);
        (0..4).map(move |k| {
            let (far_b, far_c) = (k & 1, k >> 1);
            let start = far_b << b | far_c << c;
            ([start, start | 1 << along], [2 * b + far_b, 2 * c + far_c])
        })
    })
}

/// Which faces of a frame are turned away from a camera that looks along `towards(point)` at
/// a point: what lies on them is behind whatever stands in the frame.
fn frame_faces_away(frame: &Aabb, towards: impl Fn(Vec3) -> Vec3) -> [bool; 6] {
    let centre = frame.center();
    std::array::from_fn(|face| {
        let (axis, far) = (face / 2, face % 2 == 1);
        let mut on_face = centre;
        on_face[axis] = if far { frame.max[axis] } else { frame.min[axis] };
        let outward = if far { Vec3::AXES[axis] } else { -Vec3::AXES[axis] };
        outward.dot(towards(on_face)) > 0.0
    })
}

/// The faces of a frame the model sticks out of (by more than a twentieth of a millimetre).
fn frame_exceeded(frame: &Aabb, model: &Aabb) -> [bool; 6] {
    std::array::from_fn(|face| {
        let (axis, far) = (face / 2, face % 2 == 1);
        if far { model.max[axis] > frame.max[axis] + 0.05 } else { model.min[axis] < frame.min[axis] - 0.05 }
    })
}

/// A standard view.
struct Preset {
    /// The key of its name in the locale files.
    label: &'static str,
    azimuth: f32,
    elevation: f32,
    /// Its key, as the slicers (OrcaSlicer, Bambu Studio, PrusaSlicer) have it.
    key: Key,
}

/// The standard views, in the order of the menu.
const PRESETS: &[Preset] = &[
    Preset { label: "viewer.view_iso", azimuth: 30.0, elevation: 25.0, key: Key::Num0 },
    Preset { label: "viewer.view_front", azimuth: 0.0, elevation: 0.0, key: Key::Num3 },
    Preset { label: "viewer.view_back", azimuth: 180.0, elevation: 0.0, key: Key::Num4 },
    Preset { label: "viewer.view_left", azimuth: -90.0, elevation: 0.0, key: Key::Num5 },
    Preset { label: "viewer.view_right", azimuth: 90.0, elevation: 0.0, key: Key::Num6 },
    Preset { label: "viewer.view_top", azimuth: 0.0, elevation: 89.5, key: Key::Num1 },
    Preset { label: "viewer.view_bottom", azimuth: 0.0, elevation: -89.5, key: Key::Num2 },
];

/// The standard view whose key (0–6, also on the number pad) was pressed this frame, without
/// Ctrl: its place in [`PRESETS`], for [`ModelViewer::show_preset`]. The key is used up.
pub fn pressed_view(input: &mut egui::InputState) -> Option<usize> {
    PRESETS.iter().position(|p| input.consume_key(Modifiers::NONE, p.key))
}

/// Whether the key that shows and hides the print bed (B) was pressed this frame; used up.
pub fn pressed_bed(input: &mut egui::InputState) -> bool {
    input.consume_key(Modifiers::NONE, Key::B)
}

/// The standard view that looks from the side an axis of the compass points to (`"-y"`: the
/// front).
fn preset_from(axis: &str) -> Option<usize> {
    let label = match axis {
        "x" => "viewer.view_right",
        "-x" => "viewer.view_left",
        "y" => "viewer.view_back",
        "-y" => "viewer.view_front",
        "z" => "viewer.view_top",
        "-z" => "viewer.view_bottom",
        _ => return None,
    };
    PRESETS.iter().position(|p| p.label == label)
}

/// Where the compass stands in a view filling `rect`: in the top right corner under the row of
/// buttons, left of G-code's layer slider and its label (`slider`), if the view is large enough.
fn compass_spot(rect: Rect, slider: bool) -> Option<Pos2> {
    let beside = if slider { LayerSlider::ROOM } else { 0.0 };
    let room = rect.width() >= COMPASS_ROOM.x + beside && rect.height() >= COMPASS_ROOM.y;
    let top = rect.top() + 6.0 + solidcraft_theme::Tokens::get().control_height + 8.0;
    room.then(|| pos2(rect.right() - beside - 8.0 - COMPASS_RADIUS, top + COMPASS_RADIUS))
}

/// The kit's compass is this large (the radius of its circle, in points)...
const COMPASS_RADIUS: f32 = 49.5;
/// ...so it shows in views at least this large.
const COMPASS_ROOM: egui::Vec2 = vec2(360.0, 300.0);

/// Turning the model must not zoom or shift it: fixed pivot and distance.
/// Full deflection of the 3D mouse turns the model this fast (degrees per second)...
const ORBIT_DEGREES_PER_SECOND: f32 = 110.0;
/// ...pans this many bounding radii per second at zoom 1...
const PAN_RADII_PER_SECOND: f32 = 0.9;
/// ...and zooms by this factor (as e^x) per second.
const ZOOM_PER_SECOND: f32 = 1.3;

/// The view after the camera moved for `dt` seconds. Twisting the knob clockwise turns the model
/// clockwise seen from above; pushing or lifting moves the model the same way.
fn driven(view: &ViewParams, m: &CameraMotion, dt: f32) -> ViewParams {
    let zoom = view.zoom.max(0.01);
    let mut out = ViewParams {
        pan: view.pan - glam::Vec2::new(m.pan_x, m.pan_y) * (PAN_RADII_PER_SECOND * dt / zoom),
        zoom: (zoom * (m.zoom * ZOOM_PER_SECOND * dt).exp()).clamp(0.2, 50.0),
        ..*view
    };
    let turn = |v: f32| (v * ORBIT_DEGREES_PER_SECOND * dt).to_radians();
    if view.orientation.is_some() {
        // Free orbit: about the camera's own axes, with roll.
        out.free_turn(turn(m.orbit_h), turn(m.orbit_v), turn(m.roll));
    } else {
        out.azimuth_deg += m.orbit_h * ORBIT_DEGREES_PER_SECOND * dt;
        out.elevation_deg = (out.elevation_deg + m.orbit_v * ORBIT_DEGREES_PER_SECOND * dt).clamp(-89.5, 89.5);
    }
    out
}

fn orbit_view() -> ViewParams {
    ViewParams { framing: Framing::Orbit, ..ViewParams::default() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_has_its_far_side_behind_the_model_and_its_near_side_in_front() {
        let frame = Aabb { min: Vec3::new(-1.0, -2.0, -3.0), max: Vec3::new(1.0, 2.0, 3.0) };
        // Every corner is on three faces, every edge joins two corners that differ along one
        // axis, and lies on the two faces its corners share.
        let corners = frame_corners(&frame);
        let on = |face: usize, corner: usize| FRAME_FACES[face].contains(&corner);
        let edges: Vec<_> = frame_edges().collect();
        assert_eq!(edges.len(), 12);
        for (ends, faces) in &edges {
            let d = corners[ends[1]] - corners[ends[0]];
            assert_eq!([d.x, d.y, d.z].iter().filter(|v| **v != 0.0).count(), 1, "{ends:?}");
            assert!(faces.iter().all(|&f| on(f, ends[0]) && on(f, ends[1])), "{ends:?} on {faces:?}");
        }
        for (face, ids) in FRAME_FACES.iter().enumerate() {
            let (axis, far) = (face / 2, face % 2 == 1);
            let at = if far { frame.max[axis] } else { frame.min[axis] };
            assert!(ids.iter().all(|&i| corners[i][axis] == at), "face {face}");
        }
        // Looking down and along +y from the front left: the bottom, the back (far y) and the
        // right (far x) are turned away, and three edges lie between two of them.
        let towards = |_: Vec3| Vec3::new(0.3, 0.6, -0.7).normalize();
        let away = frame_faces_away(&frame, towards);
        assert_eq!(away, [false, true, false, true, true, false]);
        let behind = edges.iter().filter(|(_, f)| away[f[0]] && away[f[1]]).count();
        assert_eq!(behind, 3);
        // A model wider than the frame on its near x side and taller than it: those two faces.
        let model = Aabb { min: Vec3::new(-1.5, -2.0, -3.0), max: Vec3::new(1.0, 1.0, 3.2) };
        assert_eq!(frame_exceeded(&frame, &model), [true, false, false, false, false, true]);
        assert_eq!(frame_exceeded(&frame, &frame), [false; 6]);
        // From the opposite side it is the other three faces.
        let away = frame_faces_away(&frame, |_| Vec3::new(-0.3, -0.6, 0.7).normalize());
        assert_eq!(away, [true, false, true, false, false, true]);
    }

    /// Paints in a real (headless) egui context: a stroke, a Shift stroke, a double click, a
    /// turn with the right button. egui's lock is not re-entrant, so reading a `Response` inside
    /// `input(|i| …)` locks up; this runs on a thread and fails when a frame does not finish.
    /// A small box in a large build volume: the camera keeps both in the picture, unless the
    /// plugin asks it to fit the model; the frame is shown either way.
    #[test]
    fn the_camera_fits_the_model_alone_when_asked() {
        let model = Aabb { min: glam::Vec3::splat(-10.0), max: glam::Vec3::splat(10.0) };
        let volume = Aabb { min: glam::Vec3::splat(-125.0), max: glam::Vec3::splat(125.0) };
        let mut viewer = ModelViewer::new();
        assert_eq!(viewer.fitted_bounds(model), model, "no frame");
        viewer.set_frame(Some(volume));
        assert_eq!(viewer.fitted_bounds(model), volume, "model and frame");
        viewer.set_fit_model(true);
        assert_eq!(viewer.fitted_bounds(model), model, "the model alone");
        assert_eq!(viewer.shown_frame(), Some(volume), "the frame is still drawn");
        viewer.set_fit_model(false);
        assert_eq!(viewer.fitted_bounds(model), volume);
    }

    fn printer(name: &str, side: f32) -> Printer {
        Printer {
            name: name.into(),
            x: side,
            y: side,
            z: side,
            nozzle: None,
            materials: Vec::new(),
            gcode_names: Vec::new(),
        }
    }

    /// With the bed on, the camera keeps the whole plate of the printer the model fits on in the
    /// picture; switching it (the B key, the menus) goes back to the owner once, for the
    /// settings. A plugin's bed is drawn but left to run out of the picture, and its view has no
    /// options.
    #[test]
    fn the_bed_of_the_printer_the_model_fits_on_comes_into_the_picture() {
        let printers = [printer("Bambu Lab A1 mini", 180.0), printer("Anycubic Kobra S1", 250.0)];
        let model = Aabb { min: Vec3::new(-100.0, -15.0, -10.0), max: Vec3::new(100.0, 15.0, 10.0) };
        let mut viewer = ModelViewer::new();
        viewer.follow_options(&printers, &ViewerOptions::default());
        viewer.place_bed(model);
        assert_eq!(viewer.fitted_bounds(model), model, "no bed at first");
        viewer.toggle_bed();
        let options = viewer.take_options().expect("the switch goes to the settings");
        assert!(options.bed);
        assert!(viewer.take_options().is_none(), "once");
        viewer.place_bed(model);
        let fitted = viewer.fitted_bounds(model);
        assert!(fitted.size().x >= 250.0 && fitted.size().y >= 250.0, "the Kobra S1's plate: {fitted:?}");
        assert_eq!(fitted.min.z, -10.0, "the model stands on it");
        assert_eq!(viewer.placed_bed(&model).map(|b| b.name.as_str()), Some("Anycubic Kobra S1"));
        // The settings choose the A1 mini: the model only fits turned on it.
        viewer.follow_options(&printers, &ViewerOptions { bed_printer: Some("Bambu Lab A1 mini".into()), ..options });
        viewer.place_bed(model);
        let bed = viewer.placed_bed(&model).unwrap();
        assert_eq!(bed.name, "Bambu Lab A1 mini");
        assert!(matches!(bed.fit, Fit::Rotated(_)) && bed.turn_deg > 0.0);

        let mut plugin = ModelViewer::new();
        plugin.set_bed(Some([256.0, 256.0]));
        plugin.place_bed(model);
        assert!(plugin.placed_bed(&model).is_some());
        assert_eq!(plugin.fitted_bounds(model), model);
        plugin.toggle_bed();
        assert!(plugin.take_options().is_none());
    }

    /// 0–6 as in the slicers (also with Shift, not with Ctrl, which switches the gallery) and the
    /// compass's axes show the standard views; B switches the bed.
    #[test]
    fn keys_and_compass_show_the_standard_views() {
        let ctx = egui::Context::default();
        let key =
            |key, modifiers| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers };
        let pressed = |events: Vec<egui::Event>| {
            let mut out = (None, false);
            let mut output = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
                out = (ui.input_mut(pressed_view), ui.input_mut(pressed_bed));
            });
            output.textures_delta.clear();
            out
        };
        let name = |index: Option<usize>| index.map(|i| PRESETS[i].label);
        assert_eq!(name(pressed(vec![key(Key::Num3, Modifiers::NONE)]).0), Some("viewer.view_front"));
        assert_eq!(name(pressed(vec![key(Key::Num1, Modifiers::NONE)]).0), Some("viewer.view_top"));
        assert_eq!(name(pressed(vec![key(Key::Num0, Modifiers::NONE)]).0), Some("viewer.view_iso"));
        assert_eq!(pressed(vec![key(Key::Num1, Modifiers::COMMAND)]), (None, false), "Ctrl+1 is the tiles'");
        assert_eq!(pressed(vec![key(Key::Num7, Modifiers::NONE)]), (None, false));
        assert_eq!(pressed(vec![key(Key::B, Modifiers::NONE)]), (None, true));
        let keys: Vec<&str> = PRESETS.iter().map(|p| p.key.name()).collect();
        assert_eq!(keys, ["0", "3", "4", "5", "6", "1", "2"]);

        // Each axis of the compass looks from its side.
        let mut viewer = ModelViewer::new();
        for axis in ["x", "-x", "y", "-y", "z", "-z"] {
            viewer.show_preset(preset_from(axis).unwrap());
            let towards: Vec3 = solidcraft_ui_kit::view_compass::AXES
                .iter()
                .find(|(n, _)| *n == axis)
                .map(|(_, d)| Vec3::new(d[0] as f32, d[1] as f32, d[2] as f32))
                .unwrap();
            assert!(viewer.view.axes().0.dot(towards) > 0.99, "{axis}: {:?}", viewer.view.axes().0);
        }
        assert_eq!(preset_from("w"), None);
    }

    /// The compass stands left of G-code's layer slider, clear of the label beside its knob
    /// (seen covering "Layer 200/200" once both were in one view).
    #[test]
    fn the_compass_keeps_clear_of_the_layer_slider() {
        let view = Rect::from_min_size(pos2(0.0, 0.0), vec2(720.0, 650.0));
        let alone = compass_spot(view, false).unwrap();
        let beside = compass_spot(view, true).unwrap();
        assert_eq!(alone.y, beside.y);
        assert!(beside.x + COMPASS_RADIUS <= view.right() - LayerSlider::ROOM);
        assert_eq!(compass_spot(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 650.0)), true), None, "no room");

        // The longest label (German, five-digit counts) fits in the room the slider keeps.
        let ctx = egui::Context::default();
        let mut width = 0.0;
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let font = egui::FontId::proportional(13.0);
            let label = ui.painter().layout_no_wrap("Schicht 99999/99999".into(), font, egui::Color32::WHITE);
            // The knob's track is 18 from the edge, the label 16 left of it, its backing 5 wider.
            width = 18.0 + 16.0 + label.size().x + 5.0;
        });
        output.textures_delta.clear();
        assert!(width <= LayerSlider::ROOM, "{width}");
    }

    /// What the user turned stays while a model grows and once it is whole; another model
    /// starts with the usual view, and measuring waits for all the triangles.
    #[test]
    fn a_growing_model_keeps_the_camera() {
        let Ok(gpu) = meshgrove_render::HeadlessRenderer::new() else {
            eprintln!("skipping GPU test");
            return;
        };
        let (device, queue, _) = gpu.parts();
        let mesh = |size| {
            let cube = meshgrove_core::Mesh::cube(size);
            Arc::new(meshgrove_render::upload_mesh(device, queue, &cube).unwrap())
        };
        let file = |name: &str| MeshSource::File { path: name.into(), kind: Kind::Stl, plate: None };
        let mut viewer = ModelViewer::new();
        let usual = viewer.view.azimuth_deg;
        let part = mesh(1.0);
        viewer.grow_mesh(part.clone(), file("a.stl"));
        viewer.measure = Some(Measure::default());
        viewer.poll_triangles();
        assert!(viewer.measure.as_ref().unwrap().loading.is_none(), "its file is still being read");
        viewer.view.azimuth_deg = usual + 70.0;
        viewer.dirty = false;
        viewer.grow_mesh(part, file("a.stl"));
        assert!(!viewer.dirty, "nothing new to draw");
        viewer.grow_mesh(mesh(2.0), file("a.stl"));
        assert!(viewer.dirty && viewer.growing);
        viewer.set_mesh(Some((mesh(3.0), file("a.stl"))));
        assert!(!viewer.growing);
        assert_eq!(viewer.view.azimuth_deg, usual + 70.0);

        viewer.grow_mesh(mesh(1.0), file("b.stl"));
        assert_eq!(viewer.view.azimuth_deg, usual, "another model");
        viewer.view.azimuth_deg = usual + 70.0;
        viewer.set_mesh(Some((mesh(3.0), file("c.stl"))));
        assert_eq!(viewer.view.azimuth_deg, usual, "another model, in place of an unfinished one");
    }

    #[test]
    fn painting_runs_frames_without_locking_up() {
        let (done, finished) = bounded(1);
        let worker = std::thread::spawn(move || {
            let ctx = egui::Context::default();
            let mut viewer = ModelViewer::new();
            let mode = PaintMode {
                tool: Tool::Brush,
                radius_mm: 2.0,
                tint: Some([255, 0, 0, 255]),
                erase_tint: None,
                surface_degrees: None,
            };
            viewer.set_paint(Some(mode));
            // A cube on the GPU when there is one, so the strokes hit something and get tinted.
            let gpu = meshgrove_render::HeadlessRenderer::new().ok();
            if let Some(gpu) = &gpu {
                let (device, queue, _) = gpu.parts();
                let soup: Vec<[f32; 3]> =
                    meshgrove_core::Mesh::cube(20.0).to_soup().into_iter().map(|p| p.map(|c| c - 10.0)).collect();
                let bounds = Aabb { min: Vec3::splat(-10.0), max: Vec3::splat(10.0) };
                let colors = vec![meshgrove_render::default_model_color(); soup.len()];
                let mesh = meshgrove_render::upload_soup(device, queue, &soup, bounds, Some(&colors));
                let tree = Arc::new(Bvh::build(&soup));
                viewer.update_mesh(Arc::new(mesh), MeshSource::Memory { name: "cube".into(), soup: Arc::new(soup) });
                viewer.set_picking(Some(tree));
            }
            let queue = gpu.as_ref().map(|g| g.parts().1);
            let centre = pos2(150.0, 150.0);
            let button = |button, pressed, shift| egui::Event::PointerButton {
                pos: centre,
                button,
                pressed,
                modifiers: egui::Modifiers { shift, ..Default::default() },
            };
            let moved = |dx: f32| egui::Event::PointerMoved(centre + vec2(dx, 0.0));
            let frames: Vec<Vec<egui::Event>> = vec![
                vec![moved(0.0)],
                vec![moved(0.0)],
                vec![button(PointerButton::Primary, true, false)],
                vec![moved(6.0)],
                vec![button(PointerButton::Primary, false, false)],
                vec![button(PointerButton::Primary, true, true)],
                vec![button(PointerButton::Primary, false, true)],
                vec![button(PointerButton::Primary, true, false)],
                vec![button(PointerButton::Primary, false, false)],
                vec![button(PointerButton::Secondary, true, false)],
                vec![moved(30.0)],
                vec![egui::Event::PointerButton {
                    pos: centre + vec2(30.0, 0.0),
                    button: PointerButton::Secondary,
                    pressed: false,
                    modifiers: Default::default(),
                }],
                vec![],
            ];
            let mut out = Vec::new();
            for (n, events) in frames.into_iter().enumerate() {
                // Shift as the window reports it: down for the second stroke, up after it.
                let mut events = events;
                match n {
                    5 => events.insert(0, egui::Event::ModifiersChanged(egui::Modifiers::SHIFT)),
                    7 => events.insert(0, egui::Event::ModifiersChanged(egui::Modifiers::NONE)),
                    _ => {}
                }
                let raw = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(300.0, 300.0))),
                    time: Some(n as f64 * 0.05),
                    events,
                    ..Default::default()
                };
                let mut output = ctx.run_ui(raw, |ui| {
                    let (rect, response) = ui.allocate_exact_size(vec2(300.0, 300.0), Sense::click_and_drag());
                    viewer.paint_input(ui, rect, &response, queue);
                    if let Some(mesh) = viewer.mesh.clone() {
                        viewer.paint_brush(ui, &mesh, rect);
                    }
                });
                output.textures_delta.clear();
                out.extend(viewer.take_paint(false));
            }
            let _ = done.send((out, gpu.is_some(), viewer.view));
            // The mesh goes before the device it lives on.
            drop(viewer);
            drop(gpu);
        });
        let (out, hit, view) = finished.recv_timeout(std::time::Duration::from_secs(60)).expect("every frame finishes");
        worker.join().unwrap();
        let strokes: Vec<(paint::Phase, bool, usize)> = out
            .iter()
            .map(|o| match o {
                paint::Out::Stroke { phase, erase, hits, .. } => (*phase, *erase, hits.len()),
                other => panic!("{other:?}"),
            })
            .collect();
        let starts: Vec<bool> = strokes.iter().filter(|s| s.0 == paint::Phase::Start).map(|s| s.1).collect();
        assert_eq!(starts, [false, true, false], "three strokes, the second with Shift: {strokes:?}");
        assert_eq!(strokes.iter().filter(|s| s.0 == paint::Phase::End).count(), 3);
        if hit {
            assert!(strokes.iter().map(|s| s.2).sum::<usize>() >= 3, "the cube was hit: {strokes:?}");
        }
        assert_ne!(view.azimuth_deg, orbit_view().azimuth_deg, "the right button turned the model");
        assert_eq!(view.zoom, 1.0, "and the double click left the camera alone");
    }

    /// The click tool with `surface_degrees`: the side of the cube under the pointer lights up
    /// (and only it), follows the pointer, and goes back to its colour when the pointer leaves,
    /// the tool changes or the colours are written anew.
    #[test]
    fn the_surface_under_the_pointer_lights_up() {
        let (done, finished) = bounded(1);
        let worker = std::thread::spawn(move || {
            let Ok(gpu) = meshgrove_render::HeadlessRenderer::new() else {
                let _ = done.send(None);
                return;
            };
            let (device, queue, _) = gpu.parts();
            let ctx = egui::Context::default();
            let mut viewer = ModelViewer::new();
            let click = PaintMode {
                tool: Tool::Click,
                radius_mm: 5.0,
                tint: None,
                erase_tint: None,
                surface_degrees: Some(30.0),
            };
            viewer.set_paint(Some(click));
            let soup: Vec<[f32; 3]> =
                meshgrove_core::Mesh::cube(20.0).to_soup().into_iter().map(|p| p.map(|c| c - 10.0)).collect();
            let bounds = Aabb { min: Vec3::splat(-10.0), max: Vec3::splat(10.0) };
            let colors = vec![meshgrove_render::default_model_color(); soup.len()];
            let mesh = meshgrove_render::upload_soup(device, queue, &soup, bounds, Some(&colors));
            let tree = Arc::new(Bvh::build(&soup));
            viewer.update_mesh(Arc::new(mesh), MeshSource::Memory { name: "cube".into(), soup: Arc::new(soup) });
            viewer.set_picking(Some(tree));
            let frame = |viewer: &mut ModelViewer, at: Pos2, shift: bool| {
                let raw = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(300.0, 300.0))),
                    events: vec![
                        egui::Event::ModifiersChanged(egui::Modifiers { shift, ..Default::default() }),
                        egui::Event::PointerMoved(at),
                    ],
                    ..Default::default()
                };
                // Two frames: egui knows what the pointer is over from the frame before.
                for raw in [raw.clone(), raw] {
                    let mut output = ctx.run_ui(raw, |ui| {
                        let (rect, response) = ui.allocate_exact_size(vec2(300.0, 300.0), Sense::click_and_drag());
                        viewer.paint_input(ui, rect, &response, Some(queue));
                        viewer.light_surface(queue, shift);
                    });
                    output.textures_delta.clear();
                }
                let hover = viewer.painting.as_ref().and_then(|p| p.hover).map(|h| h.triangle);
                (hover, viewer.light.lit.clone(), viewer.light.shift)
            };
            // Over the middle, then a bit aside on the same side, then off the model.
            let mut seen = vec![
                frame(&mut viewer, pos2(150.0, 150.0), false),
                frame(&mut viewer, pos2(152.0, 152.0), false),
                frame(&mut viewer, pos2(150.0, 150.0), true),
                frame(&mut viewer, pos2(2.0, 2.0), false),
            ];
            // Back on it, then the colours come anew (an overlay), then another tool.
            seen.push(frame(&mut viewer, pos2(150.0, 150.0), false));
            viewer.set_base_colors(Arc::new(vec![[200, 0, 0, 255]; 12]));
            let stale = viewer.light.stale;
            seen.push(frame(&mut viewer, pos2(150.0, 150.0), false));
            viewer.set_paint(Some(PaintMode { tool: Tool::Brush, surface_degrees: None, ..click }));
            seen.push(frame(&mut viewer, pos2(150.0, 150.0), false));
            let _ = done.send(Some((seen, stale, viewer.light.stale)));
            drop(viewer);
            drop(gpu);
        });
        let result = finished.recv_timeout(std::time::Duration::from_secs(60)).expect("the frames finish");
        worker.join().unwrap();
        let Some((seen, stale, after)) = result else {
            eprintln!("no GPU here: the light is not checked");
            return;
        };
        let (hover, lit, _) = &seen[0];
        let t = hover.expect("the pointer is over the cube");
        // The cube's sides are two triangles each, in order.
        let side = vec![t / 2 * 2, t / 2 * 2 + 1];
        assert_eq!(*lit, side, "the side under the pointer, and only it");
        assert_eq!(seen[1].1, side, "the same side a little aside");
        assert!(seen[2].2 && seen[2].1 == side, "with Shift it shows taking a mark back");
        assert!(seen[3].0.is_none() && seen[3].1.is_empty(), "off the model nothing is lit");
        assert_eq!(seen[4].1, side, "back on it");
        assert!(stale && !after, "new colours: the light is laid again");
        assert_eq!(seen[5].1, side);
        assert!(seen[6].1.is_empty(), "the brush lights nothing up");
    }

    #[test]
    fn the_brush_circle_lies_on_the_surface_round_the_point() {
        let centre = Vec3::new(1.0, 2.0, 3.0);
        for normal in [Vec3::Z, Vec3::new(1.0, 1.0, 0.0), -Vec3::X] {
            let circle = brush_circle(centre, normal, 4.0, 32);
            assert_eq!(circle.len(), 32);
            for p in &circle {
                assert!(((*p - centre).length() - 4.0).abs() < 1e-4, "{p}");
                assert!((*p - centre).dot(normal.normalize()).abs() < 1e-4, "across the normal");
            }
        }
        assert_eq!(brush_circle(centre, Vec3::ZERO, 1.0, 8).len(), 8, "a degenerate normal still draws");
    }

    #[test]
    fn the_3d_mouse_moves_the_camera_and_stays_within_limits() {
        let view = orbit_view();
        let still = driven(&view, &CameraMotion::default(), 0.016);
        assert_eq!(still, view);
        let turn = driven(&view, &CameraMotion { orbit_h: 1.0, ..Default::default() }, 0.5);
        assert!((turn.azimuth_deg - view.azimuth_deg - 55.0).abs() < 1e-3, "110 degrees per second at full travel");
        let up = driven(&view, &CameraMotion { orbit_v: 1.0, ..Default::default() }, 10.0);
        assert_eq!(up.elevation_deg, 89.5, "never over the pole");
        let pushed = driven(&view, &CameraMotion { pan_x: 1.0, pan_y: 1.0, ..Default::default() }, 0.1);
        assert!(pushed.pan.x < 0.0 && pushed.pan.y < 0.0, "the model follows the knob");
        let zoomed = driven(&view, &CameraMotion { zoom: 1.0, ..Default::default() }, 1.0);
        assert!(zoomed.zoom > view.zoom);
        assert_eq!(driven(&view, &CameraMotion { zoom: -1.0, ..Default::default() }, 100.0).zoom, 0.2);
        // Free orbit rolls and goes over the pole.
        let mut free = view;
        free.set_free(true);
        let rolled = driven(&free, &CameraMotion { roll: 1.0, ..Default::default() }, 0.5);
        assert!(rolled.axes().2.dot(free.axes().2) < 0.9, "55 degrees of roll");
        assert!((rolled.axes().0 - free.axes().0).length() < 1e-4, "the view direction stays");
        let over = driven(&free, &CameraMotion { orbit_v: 1.0, ..Default::default() }, 1.5);
        assert!(over.axes().2.z < 0.0, "upside down: no 89.5 degree limit");
    }
}
