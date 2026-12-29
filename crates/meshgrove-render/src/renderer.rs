use glam::{Mat4, Quat, Vec2, Vec3};
use meshgrove_core::loaders::gcode::GcodeLayer;
use meshgrove_core::{Aabb, Mesh};
use std::borrow::Cow;
use std::sync::{Arc, Mutex, OnceLock};

use crate::upload::{filled_buffer, upload_around};

pub const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// sRGB so the shader can work in linear light and PNGs / egui get gamma-correct pixels.
pub const COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

const FOV_Y_DEG: f32 = 28.0;

/// How the camera frames the model.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Framing {
    /// Tightest fit for exactly this angle, centred on screen (still thumbnails).
    #[default]
    Tight,
    /// Fixed pivot (box centre) and one distance that fits every angle, so turning the model
    /// never zooms or shifts it (3D viewer, hover turntable).
    Orbit,
}

/// How a model is looked at. Angles in degrees; azimuth 0 looks from the front (−Y),
/// positive azimuth moves the camera to the right; elevation 90 looks straight down.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewParams {
    pub azimuth_deg: f32,
    pub elevation_deg: f32,
    /// 1.0 = the model fills the view; larger values zoom in.
    pub zoom: f32,
    /// Pan in units of the model's bounding radius (screen right / screen up).
    pub pan: Vec2,
    /// sRGB, 0..1.
    pub model_color: [f32; 3],
    /// Straight sRGB + alpha, 0..1. Alpha 0 gives transparent thumbnails.
    pub background: [f32; 4],
    pub framing: Framing,
    /// Studio lighting with glossy highlights instead of the plain thumbnail lighting.
    pub studio: bool,
    /// Wireframe: the edges of the triangles are drawn on the shaded surface, this many pixels
    /// of the rendered picture wide. 0 draws none.
    pub edges: f32,
    /// Free orbit: the orientation of the camera (see [`orientation_of`]), which also allows
    /// turning about the view axis and going over the poles. When set, it replaces the azimuth
    /// and elevation, which keep the model upright.
    pub orientation: Option<Quat>,
    /// Toolpaths (G-code): the print up to this layer (counted from 0), that layer lit up.
    /// `None`, or the top layer, shows all of it as it is.
    pub layer: Option<u32>,
}

impl Default for ViewParams {
    fn default() -> Self {
        ViewParams {
            azimuth_deg: 30.0,
            elevation_deg: 25.0,
            zoom: 1.0,
            pan: Vec2::ZERO,
            model_color: [0.80, 0.82, 0.85],
            background: [0.0, 0.0, 0.0, 0.0],
            framing: Framing::Tight,
            studio: false,
            edges: 0.0,
            orientation: None,
            layer: None,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Uniforms {
    view_proj: [[f32; 4]; 4],
    eye: [f32; 4],
    base_color: [f32; 4],
    key_dir: [f32; 4],
    fill_dir: [f32; 4],
    /// x: the width of the triangles' edges in pixels, 0 for none.
    wire: [f32; 4],
    /// xyz: [`GpuMesh::origin`].
    origin: [f32; 4],
    /// Toolpaths: x the width of the lines, y their height, z the layer that is lit up (−1 for
    /// none).
    path: [f32; 4],
}

/// A mesh uploaded to the GPU. It is shown recentred on its bounding-box centre, for float
/// precision.
pub struct GpuMesh {
    pub(crate) chunks: Vec<Chunk>,
    /// Vertices in each chunk but the last (a multiple of three).
    pub(crate) per_chunk: usize,
    /// The centre, in the coordinates of the vertex buffers. The shader takes it from every
    /// vertex: a file's triangles can be uploaded before all are read and the centre is known.
    pub(crate) origin: Vec3,
    /// Bounds in the recentred coordinates.
    pub bounds: Aabb,
    pub triangle_count: usize,
    /// More triangles are on their way into the vertex buffers: held while some go there.
    pub(crate) filling: Option<Arc<Mutex<()>>>,
    /// G-code toolpaths, drawn instead of triangles.
    pub(crate) paths: Option<GpuPaths>,
}

/// One extruded line of a toolpath, as the GPU draws it: a box as wide as the line and a layer
/// high from `from` to `to` (the nozzle's path along its top), in an sRGB colour.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct PathSegment {
    pub from: [f32; 3],
    pub to: [f32; 3],
    pub color: [u8; 4],
    /// The layer it belongs to, counted from 0.
    pub layer: u32,
}

/// The toolpaths of a G-code file, ready to be drawn.
#[derive(Debug, Clone, Default)]
pub struct Toolpaths {
    /// In print order; the layers are runs of them.
    pub segments: Vec<PathSegment>,
    pub layers: Vec<GcodeLayer>,
    /// Width and height of the extruded lines, in mm.
    pub width: f32,
    pub height: f32,
}

/// Segments in one instance buffer, 64 MiB: well below wgpu's default `max_buffer_size`.
const PATH_CHUNK: usize = (64 << 20) / size_of::<PathSegment>();
/// The corners of a toolpath's box: its top and both sides, two triangles each.
const PATH_CORNERS: u32 = 18;

/// Toolpaths on the GPU: their segments in buffers of [`PATH_CHUNK`], one instance each.
pub(crate) struct GpuPaths {
    buffers: Vec<(wgpu::Buffer, u32)>,
    layers: Vec<GcodeLayer>,
    width: f32,
    height: f32,
}

impl GpuPaths {
    fn upload(device: &wgpu::Device, paths: &Toolpaths) -> GpuPaths {
        let buffers = paths
            .segments
            .chunks(PATH_CHUNK)
            .map(|part| (filled_buffer(device, "meshgrove toolpaths", bytemuck::cast_slice(part)), part.len() as u32))
            .collect();
        GpuPaths { buffers, layers: paths.layers.clone(), width: paths.width, height: paths.height }
    }

    fn segments(&self) -> u32 {
        self.buffers.iter().map(|(_, n)| n).sum()
    }

    /// How many segments the view shows: those up to the end of its layer.
    fn shown(&self, layer: Option<u32>) -> u32 {
        layer.and_then(|l| self.layers.get(l as usize)).map_or(self.segments(), |l| l.end)
    }

    fn uniform(&self, layer: Option<u32>) -> [f32; 4] {
        let lit = match layer {
            Some(l) if (l as usize) + 1 < self.layers.len() => l as f32,
            _ => -1.0,
        };
        [self.width, self.height, lit, 0.0]
    }
}

/// The model colour of [`ViewParams::default`] as sRGB bytes: what a mesh with colours of its
/// own shows where it has none to show (a triangle no overlay class covers).
pub fn default_model_color() -> [u8; 4] {
    let [r, g, b] = ViewParams::default().model_color.map(|c| (c * 255.0).round() as u8);
    [r, g, b, 255]
}

/// One vertex buffer of positions, plus one of sRGB colours for coloured meshes.
pub(crate) struct Chunk {
    pub(crate) positions: wgpu::Buffer,
    pub(crate) colors: Option<wgpu::Buffer>,
    pub(crate) vertices: u32,
}

impl GpuMesh {
    /// GPU memory used by the vertex buffers.
    pub fn byte_size(&self) -> usize {
        let paths = self.paths.as_ref().map_or(0, |p| p.segments() as usize * size_of::<PathSegment>());
        paths
            + self.chunks.iter().map(|c| c.vertices as usize * if c.colors.is_some() { 16 } else { 12 }).sum::<usize>()
    }

    /// The layers of G-code toolpaths, bottom first; none for a mesh.
    pub fn layers(&self) -> &[GcodeLayer] {
        self.paths.as_ref().map_or(&[], |p| &p.layers)
    }

    /// Whether these are G-code toolpaths, not triangles.
    pub fn is_toolpaths(&self) -> bool {
        self.paths.is_some()
    }

    /// Submits `encoder`, in which this mesh was drawn. Not with the queue itself: between
    /// making a submission ready and sending it wgpu lets others write to the same buffers, and
    /// what they write is then taken for not there yet and cleared, after it arrived. A mesh
    /// that is still being filled waits for its turn here.
    pub fn submit(&self, queue: &wgpu::Queue, encoder: wgpu::CommandEncoder) -> wgpu::SubmissionIndex {
        let drawing = encoder.finish();
        let _turn = self.filling.as_ref().map(|turn| turn.lock().unwrap_or_else(|p| p.into_inner()));
        queue.submit([drawing])
    }

    /// Whether the mesh brings its own colours (and ignores `ViewParams::model_color`).
    pub fn is_colored(&self) -> bool {
        self.chunks.iter().any(|c| c.colors.is_some())
    }

    /// Gives every triangle the colour of its entry (sRGB): an overlay over the whole mesh.
    /// Only for a mesh uploaded with colours; `false` (and nothing changes) when it has none,
    /// or `colors` is not one per triangle. Needs only the queue, so it can run on a thread.
    pub fn set_triangle_colors(&self, queue: &wgpu::Queue, colors: &[[u8; 4]]) -> bool {
        if colors.len() != self.triangle_count || !self.is_colored() {
            return false;
        }
        let per_vertex: Vec<[u8; 4]> = colors.iter().flat_map(|&c| [c; 3]).collect();
        for (chunk, part) in self.chunks.iter().zip(per_vertex.chunks(self.per_chunk)) {
            if let Some(buffer) = &chunk.colors {
                queue.write_buffer(buffer, 0, bytemuck::cast_slice(part));
            }
        }
        true
    }

    /// Gives triangles `triangles` (indices, ascending) the colour `color` (sRGB), writing only
    /// those: a few hundred where a brush passes. `false` for a mesh without colours.
    pub fn tint_triangles(&self, queue: &wgpu::Queue, triangles: &[u32], color: [u8; 4]) -> bool {
        if !self.is_colored() {
            return false;
        }
        let per_chunk_tris = self.per_chunk / 3;
        let mut i = 0;
        while i < triangles.len() {
            let first = triangles[i] as usize;
            if first >= self.triangle_count {
                break;
            }
            // A run of neighbours in one chunk is one write.
            let chunk = first / per_chunk_tris;
            let mut last = first;
            while i + 1 < triangles.len()
                && triangles[i + 1] as usize == last + 1
                && (last + 1) / per_chunk_tris == chunk
                && last + 1 < self.triangle_count
            {
                i += 1;
                last += 1;
            }
            if let Some(buffer) = &self.chunks[chunk].colors {
                let start = (first - chunk * per_chunk_tris) * 3;
                let run = vec![color; (last - first + 1) * 3];
                queue.write_buffer(buffer, (start * 4) as u64, bytemuck::cast_slice(&run));
            }
            i += 1;
        }
        true
    }
}

/// Where one view gets drawn: an optional MSAA buffer, the resolved colour texture and depth.
pub struct RenderTarget {
    pub width: u32,
    pub height: u32,
    /// Samples per pixel of its MSAA and depth buffers; 1 without an MSAA buffer.
    samples: u32,
    msaa_view: Option<wgpu::TextureView>,
    pub color: wgpu::Texture,
    pub color_view: wgpu::TextureView,
    depth_view: wgpu::TextureView,
    uniforms: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
}

/// A clone shares the pipelines.
#[derive(Clone)]
pub struct Renderer {
    /// For pictures that are kept: with smoothed edges where the adapter can.
    pictures: Arc<Pipelines>,
    /// For the views of a window. The same as `pictures`, except on a software renderer.
    views: Arc<Pipelines>,
    bind_group_layout: wgpu::BindGroupLayout,
    software: bool,
}

/// The pipelines a mesh is drawn with. Building one translates the shader for the graphics
/// driver, which takes tens of milliseconds where that is DirectX: each is built once, when
/// first asked for, and the one every model needs is started ahead on a thread of its own.
struct Pipelines {
    device: wgpu::Device,
    shader: wgpu::ShaderModule,
    layout: wgpu::PipelineLayout,
    sample_count: u32,
    plain: OnceLock<wgpu::RenderPipeline>,
    /// The same with a second vertex buffer of per-vertex colours.
    colored: OnceLock<wgpu::RenderPipeline>,
    /// G-code toolpaths: one instance of [`PathSegment`] per box.
    paths: OnceLock<wgpu::RenderPipeline>,
}

const POSITIONS: wgpu::VertexBufferLayout = wgpu::VertexBufferLayout {
    array_stride: 12,
    step_mode: wgpu::VertexStepMode::Vertex,
    attributes: &wgpu::vertex_attr_array![0 => Float32x3],
};

const COLORS: wgpu::VertexBufferLayout = wgpu::VertexBufferLayout {
    array_stride: 4,
    step_mode: wgpu::VertexStepMode::Vertex,
    attributes: &wgpu::vertex_attr_array![1 => Unorm8x4],
};

const SEGMENTS: wgpu::VertexBufferLayout = wgpu::VertexBufferLayout {
    array_stride: size_of::<PathSegment>() as u64,
    step_mode: wgpu::VertexStepMode::Instance,
    attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Unorm8x4, 3 => Uint32],
};

impl Pipelines {
    fn plain(&self) -> &wgpu::RenderPipeline {
        self.plain.get_or_init(|| self.build("meshgrove mesh pipeline", "vs_main", &[Some(POSITIONS)]))
    }

    fn colored(&self) -> &wgpu::RenderPipeline {
        self.colored.get_or_init(|| {
            self.build("meshgrove coloured mesh pipeline", "vs_colored", &[Some(POSITIONS), Some(COLORS)])
        })
    }

    fn paths(&self) -> &wgpu::RenderPipeline {
        self.paths.get_or_init(|| self.build("meshgrove toolpath pipeline", "vs_path", &[Some(SEGMENTS)]))
    }

    fn build(
        &self,
        label: &str,
        entry_point: &str,
        buffers: &[Option<wgpu::VertexBufferLayout>],
    ) -> wgpu::RenderPipeline {
        self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(label),
            layout: Some(&self.layout),
            vertex: wgpu::VertexState {
                module: &self.shader,
                entry_point: Some(entry_point),
                compilation_options: Default::default(),
                buffers,
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                // No culling: winding in STL files is unreliable and meshes may be open.
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Less),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState { count: self.sample_count, ..Default::default() },
            fragment: Some(wgpu::FragmentState {
                module: &self.shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: COLOR_FORMAT,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        })
    }
}

impl Renderer {
    /// A renderer for pictures that are kept (thumbnails): edges smoothed wherever the adapter
    /// can, however long a picture takes.
    pub fn new(device: &wgpu::Device, adapter: &wgpu::Adapter) -> Renderer {
        Renderer::with(device, smooth_samples(adapter), false)
    }

    /// A renderer for a window. Where no graphics card draws but the processor (a software
    /// renderer: virtual machines, remote sessions), its views go without smoothed edges,
    /// which there cost several times the time; pictures it saves keep them.
    pub fn for_window(device: &wgpu::Device, adapter: &wgpu::Adapter) -> Renderer {
        let software = adapter.get_info().device_type == wgpu::DeviceType::Cpu;
        if software {
            log::info!("software renderer ({}): the 3D views draw in simple quality", adapter.get_info().name);
        }
        Renderer::with(device, smooth_samples(adapter), software)
    }

    /// `smooth`: the samples per pixel of pictures that are kept; `software`: the views of a
    /// window go with one.
    pub(crate) fn with(device: &wgpu::Device, smooth: u32, software: bool) -> Renderer {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("meshgrove mesh shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/mesh.wgsl").into()),
        });
        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("meshgrove uniforms"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("meshgrove mesh layout"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });
        let pipelines = |sample_count| {
            Arc::new(Pipelines {
                device: device.clone(),
                shader: shader.clone(),
                layout: layout.clone(),
                sample_count,
                plain: OnceLock::new(),
                colored: OnceLock::new(),
                paths: OnceLock::new(),
            })
        };
        let pictures = pipelines(smooth);
        let views = if software && smooth > 1 { pipelines(1) } else { pictures.clone() };
        // Ready by the time the first model is drawn, without holding up whoever asked for
        // the renderer; a draw that comes sooner waits for it. Without the thread the first
        // draw builds it.
        let ahead = views.clone();
        let _ = std::thread::Builder::new().name("mesh-pipeline".into()).spawn(move || {
            ahead.plain();
        });
        Renderer { pictures, views, bind_group_layout, software }
    }

    /// Whether the processor draws instead of a graphics card: views then keep to the simple
    /// picture quality.
    pub fn software(&self) -> bool {
        self.software
    }

    pub fn upload(&self, device: &wgpu::Device, queue: &wgpu::Queue, mesh: &Mesh) -> Option<GpuMesh> {
        upload_mesh(device, queue, mesh)
    }

    /// Where a view of a window is drawn. `extra_usage` lets callers add e.g.
    /// `TEXTURE_BINDING` (egui).
    pub fn create_target(
        &self,
        device: &wgpu::Device,
        width: u32,
        height: u32,
        extra_usage: wgpu::TextureUsages,
    ) -> RenderTarget {
        self.target(device, width, height, extra_usage, self.views.sample_count)
    }

    /// Samples per pixel of pictures that are kept.
    #[cfg(test)]
    pub(crate) fn smooth(&self) -> u32 {
        self.pictures.sample_count
    }

    /// Where a picture that is kept is drawn (`extra_usage`: `COPY_SRC` for the readback).
    pub(crate) fn create_picture_target(
        &self,
        device: &wgpu::Device,
        width: u32,
        height: u32,
        extra_usage: wgpu::TextureUsages,
    ) -> RenderTarget {
        self.target(device, width, height, extra_usage, self.pictures.sample_count)
    }

    fn target(
        &self,
        device: &wgpu::Device,
        width: u32,
        height: u32,
        extra_usage: wgpu::TextureUsages,
        samples: u32,
    ) -> RenderTarget {
        let size = wgpu::Extent3d { width: width.max(1), height: height.max(1), depth_or_array_layers: 1 };
        let texture = |label, format, samples, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size,
                mip_level_count: 1,
                sample_count: samples,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
        };
        let color = texture("meshgrove color", COLOR_FORMAT, 1, wgpu::TextureUsages::RENDER_ATTACHMENT | extra_usage);
        let msaa_view = (samples > 1).then(|| {
            texture("meshgrove msaa", COLOR_FORMAT, samples, wgpu::TextureUsages::RENDER_ATTACHMENT)
                .create_view(&Default::default())
        });
        let depth_view = texture("meshgrove depth", DEPTH_FORMAT, samples, wgpu::TextureUsages::RENDER_ATTACHMENT)
            .create_view(&Default::default());
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("meshgrove uniforms"),
            size: std::mem::size_of::<Uniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("meshgrove uniforms"),
            layout: &self.bind_group_layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: uniforms.as_entire_binding() }],
        });
        RenderTarget {
            width: size.width,
            height: size.height,
            samples,
            msaa_view,
            color_view: color.create_view(&Default::default()),
            color,
            depth_view,
            uniforms,
            bind_group,
        }
    }

    /// Records one draw of `mesh` into `target`, to be sent with [`GpuMesh::submit`]. The
    /// uniform write goes through the queue, so draw a given target at most once per submission.
    pub fn draw(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &RenderTarget,
        mesh: &GpuMesh,
        view: &ViewParams,
    ) {
        self.draw_fitted(queue, encoder, target, mesh, &mesh.bounds, view);
    }

    /// Like [`Renderer::draw`], with the camera fitted to `bounds` instead of the mesh's own:
    /// for a view that keeps more than the mesh in the picture.
    pub fn draw_fitted(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &RenderTarget,
        mesh: &GpuMesh,
        bounds: &Aabb,
        view: &ViewParams,
    ) {
        let aspect = target.width as f32 / target.height as f32;
        let camera = Camera::fit(bounds, view, aspect);
        let mut uniforms = camera.uniforms(view, mesh.origin);
        if let Some(paths) = &mesh.paths {
            uniforms.path = paths.uniform(view.layer);
        }
        queue.write_buffer(&target.uniforms, 0, bytemuck::bytes_of(&uniforms));

        let [r, g, b, a] = view.background;
        // Clear values are linear and premultiplied, matching what egui and our PNG export expect.
        let clear = wgpu::Color {
            r: srgb_to_linear(r) as f64 * a as f64,
            g: srgb_to_linear(g) as f64 * a as f64,
            b: srgb_to_linear(b) as f64 * a as f64,
            a: a as f64,
        };
        let (view_tex, resolve) = match &target.msaa_view {
            Some(msaa) => (msaa, Some(&target.color_view)),
            None => (&target.color_view, None),
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("meshgrove mesh pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: view_tex,
                depth_slice: None,
                resolve_target: resolve,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(clear),
                    store: if resolve.is_some() { wgpu::StoreOp::Discard } else { wgpu::StoreOp::Store },
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &target.depth_view,
                depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Discard }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        let pipelines = if target.samples == self.views.sample_count { &self.views } else { &self.pictures };
        pass.set_bind_group(0, &target.bind_group, &[]);
        if let Some(paths) = &mesh.paths {
            // The print up to the view's layer: the segments before that layer's end.
            pass.set_pipeline(pipelines.paths());
            let mut left = paths.shown(view.layer);
            for (buffer, count) in &paths.buffers {
                let drawn = left.min(*count);
                if drawn == 0 {
                    break;
                }
                pass.set_vertex_buffer(0, buffer.slice(..));
                pass.draw(0..PATH_CORNERS, 0..drawn);
                left -= drawn;
            }
        }
        for chunk in &mesh.chunks {
            pass.set_pipeline(if chunk.colors.is_some() { pipelines.colored() } else { pipelines.plain() });
            pass.set_vertex_buffer(0, chunk.positions.slice(..));
            if let Some(colors) = &chunk.colors {
                pass.set_vertex_buffer(1, colors.slice(..));
            }
            pass.draw(0..chunk.vertices, 0..1);
        }
    }
}

/// What wgpu prepares on every device by default and nothing here uses: the check of indirect
/// draws, for which it builds two pipelines whenever a device is made. Under DirectX their
/// shaders are translated anew each time, some 30 ms of every start. Take these flags from an
/// instance's descriptor.
pub const UNUSED_INSTANCE_FLAGS: wgpu::InstanceFlags = wgpu::InstanceFlags::VALIDATION_INDIRECT_CALL;

/// A device on the adapter of `instance` (its backends) that a graphics card drives, the one
/// `power` prefers, made with `descriptor`; `None` where those backends find none at all, or the
/// device cannot be made. Where they find only a software renderer `software` decides about
/// that one. With `only_card` also `None` where they find more than one card.
///
/// For a window that should take one graphics interface where it can, and leave the choice
/// among all of them to wgpu where it cannot.
pub fn graphics_card_device(
    instance: wgpu::InstanceDescriptor,
    power: wgpu::PowerPreference,
    only_card: bool,
    software: &dyn Fn() -> bool,
    descriptor: &dyn Fn(&wgpu::Adapter) -> wgpu::DeviceDescriptor<'static>,
) -> Option<(wgpu::Instance, wgpu::Adapter, wgpu::Device, wgpu::Queue)> {
    let instance = wgpu::Instance::new(instance);
    let card = |adapter: &wgpu::Adapter| adapter.get_info().device_type != wgpu::DeviceType::Cpu;
    if only_card {
        let cards = pollster::block_on(instance.enumerate_adapters(wgpu::Backends::all()));
        if cards.iter().filter(|a| card(a)).count() != 1 {
            return None;
        }
    }
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: power,
        force_fallback_adapter: false,
        compatible_surface: None,
        apply_limit_buckets: false,
    }))
    .ok()?;
    if !card(&adapter) && !software() {
        return None;
    }
    let (device, queue) = pollster::block_on(adapter.request_device(&descriptor(&adapter))).ok()?;
    Some((instance, adapter, device, queue))
}

/// Whether a Windows that has no graphics card for DirectX has none for OpenGL either. Then
/// there is none (a virtual machine, a remote session): every driver for Windows speaks OpenGL,
/// and wgpu would come to DirectX's software renderer too, after trying everything once more.
pub fn without_card() -> bool {
    let opengl = || {
        let instance = wgpu::InstanceDescriptor {
            backends: wgpu::Backends::GL,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        };
        pollster::block_on(wgpu::Instance::new(instance).enumerate_adapters(wgpu::Backends::GL))
    };
    cfg!(windows) && opengl().iter().all(|adapter| adapter.get_info().device_type == wgpu::DeviceType::Cpu)
}

/// What a device of `adapter` needs beyond the usual so that meshes reach it quickly: ask
/// for it when the device is made.
///
/// A mesh usually reaches the graphics side through a copy made there. A software renderer
/// under DirectX takes that copy at some 6 MiB a second, 14 seconds for a 116-MiB model in
/// which nothing of the window moves, while it draws from memory the program has written
/// itself without trouble. So there, and only there, the vertex buffers are such memory.
pub fn device_features(adapter: &wgpu::Adapter) -> wgpu::Features {
    if adapter.get_info().device_type == wgpu::DeviceType::Cpu {
        adapter.features() & wgpu::Features::MAPPABLE_PRIMARY_BUFFERS
    } else {
        wgpu::Features::empty()
    }
}

/// Samples per pixel for smoothed edges: four where the adapter can, else one.
fn smooth_samples(adapter: &wgpu::Adapter) -> u32 {
    if adapter.get_texture_format_features(COLOR_FORMAT).flags.sample_count_supported(4) { 4 } else { 1 }
}

/// The ray from the camera through a point of the view (`ndc` −1..1, y up), in the mesh's
/// recentred coordinates: (origin, normalised direction). For picking points on the model.
pub fn view_ray(bounds: &Aabb, view: &ViewParams, aspect: f32, ndc: Vec2) -> (Vec3, Vec3) {
    let inv = Camera::fit(bounds, view, aspect).view_proj.inverse();
    let near = inv.project_point3(Vec3::new(ndc.x, ndc.y, 0.0));
    let far = inv.project_point3(Vec3::new(ndc.x, ndc.y, 1.0));
    (near, (far - near).normalize())
}

/// Where a point of the mesh (recentred coordinates) appears in the view, in NDC (y up);
/// `None` when it is behind the camera.
pub fn project_point(bounds: &Aabb, view: &ViewParams, aspect: f32, point: Vec3) -> Option<Vec2> {
    let clip = view_projection(bounds, view, aspect) * point.extend(1.0);
    (clip.w > 1e-6).then(|| Vec2::new(clip.x / clip.w, clip.y / clip.w))
}

/// The matrix that takes the mesh's recentred coordinates into clip space, for the camera
/// [`Renderer::draw_fitted`] uses with these `bounds`: for drawing many points over the picture
/// with one fit of the camera.
pub fn view_projection(bounds: &Aabb, view: &ViewParams, aspect: f32) -> Mat4 {
    Camera::fit(bounds, view, aspect).view_proj
}

/// Uploads a mesh; needs no window, so it can run on a background thread.
pub fn upload_mesh(device: &wgpu::Device, queue: &wgpu::Queue, mesh: &Mesh) -> Option<GpuMesh> {
    let (soup, bounds) = (mesh.soup(), mesh.bounds()?);
    Some(upload_around(device, queue, &soup, bounds.center(), bounds, mesh.soup_colors().as_deref()))
}

/// A mesh made ready for the GPU before there is one: the work [`upload_mesh`] does on the CPU.
/// A model read while the window and the graphics start is only uploaded once they are there.
pub struct PreparedMesh {
    body: Prepared,
    bounds: Aabb,
}

enum Prepared {
    Triangles { soup: Vec<[f32; 3]>, colors: Option<Vec<[u8; 4]>> },
    Paths(Toolpaths),
}

impl PreparedMesh {
    /// None for an empty mesh.
    pub fn of(mesh: Mesh) -> Option<PreparedMesh> {
        let (bounds, colors) = (mesh.bounds()?, mesh.soup_colors());
        let soup = match mesh.soup() {
            Cow::Owned(soup) => soup,
            Cow::Borrowed(_) => mesh.positions,
        };
        Some(PreparedMesh { body: Prepared::Triangles { soup, colors }, bounds })
    }

    /// G-code toolpaths; None when nothing is extruded.
    pub fn of_paths(paths: Toolpaths) -> Option<PreparedMesh> {
        let mut points = paths.segments.iter().flat_map(|s| [Vec3::from(s.from), Vec3::from(s.to)]);
        let first = points.next()?;
        let (lo, hi) = points.fold((first, first), |(lo, hi), p| (lo.min(p), hi.max(p)));
        // The boxes reach half a line beyond the path and a layer below it.
        let (half, height) = (paths.width * 0.5, paths.height);
        let bounds = Aabb { min: lo - Vec3::new(half, half, height), max: hi + Vec3::new(half, half, 0.0) };
        Some(PreparedMesh { body: Prepared::Paths(paths), bounds })
    }

    pub fn upload(&self, device: &wgpu::Device, queue: &wgpu::Queue) -> GpuMesh {
        match &self.body {
            Prepared::Triangles { soup, colors } => {
                upload_around(device, queue, soup, self.bounds.center(), self.bounds, colors.as_deref())
            }
            Prepared::Paths(paths) => {
                let origin = self.bounds.center();
                GpuMesh {
                    chunks: Vec::new(),
                    per_chunk: 0,
                    origin,
                    bounds: Aabb { min: self.bounds.min - origin, max: self.bounds.max - origin },
                    triangle_count: 0,
                    filling: None,
                    paths: Some(GpuPaths::upload(device, paths)),
                }
            }
        }
    }
}

struct Camera {
    eye: Vec3,
    #[cfg_attr(not(test), allow(dead_code))]
    target: Vec3,
    view_proj: Mat4,
    right: Vec3,
    up: Vec3,
    forward: Vec3,
}

/// The camera orientation (a rotation of the base camera: looking along +Y, up Z) of an azimuth
/// and an elevation.
pub fn orientation_of(azimuth_deg: f32, elevation_deg: f32) -> Quat {
    let (_, right, up, forward) = basis(azimuth_deg, elevation_deg);
    Quat::from_mat3(&glam::Mat3::from_cols(right, forward, up)).normalize()
}

/// Azimuth and elevation (degrees) that look the way an orientation does, without its roll.
pub fn azimuth_elevation_of(orientation: Quat) -> (f32, f32) {
    let to_eye = orientation * Vec3::NEG_Y;
    (to_eye.x.atan2(-to_eye.y).to_degrees(), to_eye.z.clamp(-1.0, 1.0).asin().to_degrees())
}

impl ViewParams {
    /// The camera's axes: (towards the eye, right, up, forward).
    pub fn axes(&self) -> (Vec3, Vec3, Vec3, Vec3) {
        match self.orientation {
            Some(q) => {
                let to_eye = q * Vec3::NEG_Y;
                (to_eye, q * Vec3::X, q * Vec3::Z, -to_eye)
            }
            None => basis(self.azimuth_deg, self.elevation_deg),
        }
    }

    /// Switches to free orbit (`true`) or back to the upright orbit, which keeps the direction
    /// the camera looks from and drops the roll.
    pub fn set_free(&mut self, free: bool) {
        match (free, self.orientation) {
            (true, None) => self.orientation = Some(orientation_of(self.azimuth_deg, self.elevation_deg)),
            (false, Some(q)) => {
                (self.azimuth_deg, self.elevation_deg) = azimuth_elevation_of(q);
                self.orientation = None;
            }
            _ => {}
        }
    }

    /// Turns the free-orbit camera about its own axes, in radians: `yaw` moves the eye to the
    /// right (like a larger azimuth), `pitch` up (like a larger elevation), and `roll` turns the
    /// model clockwise on the screen. Starts a free orbit when there is none.
    pub fn free_turn(&mut self, yaw: f32, pitch: f32, roll: f32) {
        self.set_free(true);
        let Some(q) = self.orientation else { return };
        let (_, right, up, forward) = self.axes();
        let turn = Quat::from_axis_angle(up, yaw)
            * Quat::from_axis_angle(right, -pitch)
            * Quat::from_axis_angle(forward, -roll);
        self.orientation = Some((turn * q).normalize());
    }
}

/// Camera axes for a viewing direction: (towards the eye, right, up, forward).
fn basis(azimuth_deg: f32, elevation_deg: f32) -> (Vec3, Vec3, Vec3, Vec3) {
    let (az, el) = (azimuth_deg.to_radians(), elevation_deg.clamp(-89.5, 89.5).to_radians());
    let to_eye = Vec3::new(el.cos() * az.sin(), -el.cos() * az.cos(), el.sin());
    let forward = -to_eye;
    let right = forward.cross(Vec3::Z).normalize();
    let up = right.cross(forward);
    (to_eye, right, up, forward)
}

fn corners(b: &Aabb) -> [Vec3; 8] {
    std::array::from_fn(|i| {
        Vec3::new(
            if i & 1 == 0 { b.min.x } else { b.max.x },
            if i & 2 == 0 { b.min.y } else { b.max.y },
            if i & 4 == 0 { b.min.z } else { b.max.z },
        )
    })
}

/// Fraction of the half view the model may fill.
const FILL: f32 = 0.92;

impl Camera {
    fn fit(bounds: &Aabb, view: &ViewParams, aspect: f32) -> Camera {
        let (to_eye, right, up, forward) = view.axes();
        let tan_y = (FOV_Y_DEG.to_radians() * 0.5).tan();
        let tan_x = tan_y * aspect;
        let radius = bounds.radius().max(1e-4);
        let corners = corners(bounds);
        let start = radius / tan_x.min(tan_y).atan().sin();
        // Never put the camera inside the bounding sphere: a corner at the eye projects to infinity.
        let refine = |dist: f32, fill: f32| (dist * (fill / FILL).max(0.05)).max(radius * 1.5);

        let (mut target, mut dist) = match view.framing {
            Framing::Tight => {
                let (mut target, mut dist) = (bounds.center(), start);
                // Perspective makes the fit non-linear; a few refinement rounds converge well.
                for _ in 0..4 {
                    let (lo, hi) = project(&corners, target + to_eye * dist, (right, up, forward), tan_x, tan_y);
                    let mid = (lo + hi) * 0.5;
                    target += right * mid.x * dist * tan_x + up * mid.y * dist * tan_y;
                    dist = refine(dist, ((hi - lo) * 0.5).max_element());
                }
                (target, dist)
            }
            // Free orbit can look from anywhere, with any roll: the bounding sphere always fits.
            Framing::Orbit if view.orientation.is_some() => (bounds.center(), start / FILL),
            Framing::Orbit => {
                // Pivot stays at the box centre; the distance is the largest any viewing angle needs.
                let target = bounds.center();
                let dist = [0.0, ViewParams::default().elevation_deg, 60.0, 89.0]
                    .iter()
                    .flat_map(|&el| (0..24).map(move |i| basis(i as f32 * 15.0, el)))
                    .map(|(to_eye, right, up, forward)| {
                        let mut dist = start;
                        for _ in 0..5 {
                            let (lo, hi) =
                                project(&corners, target + to_eye * dist, (right, up, forward), tan_x, tan_y);
                            dist = refine(dist, lo.abs().max(hi.abs()).max_element());
                        }
                        dist
                    })
                    .fold(0.0, f32::max);
                (target, dist)
            }
        };

        target += (right * view.pan.x + up * view.pan.y) * radius;
        dist /= view.zoom.max(0.01);
        let eye = target + to_eye * dist;
        let near = (dist - radius * 1.5).max(dist * 0.01);
        let far = dist + radius * 1.5;
        // wgpu NDC is Y-up with depth in [0, 1], i.e. the DirectX convention.
        let proj = glam::camera::rh::proj::directx::perspective(FOV_Y_DEG.to_radians(), aspect, near, far);
        let view_m = glam::camera::rh::view::look_at_mat4(eye, target, up);
        Camera { eye, target, view_proj: proj * view_m, right, up, forward }
    }

    fn uniforms(&self, view: &ViewParams, origin: Vec3) -> Uniforms {
        let [r, g, b] = view.model_color.map(srgb_to_linear);
        let to_eye = -self.forward;
        let key = (-self.right * 0.45 + self.up * 0.55 + to_eye * 0.75).normalize();
        let fill = (self.right * 0.9 - self.up * 0.2 + to_eye * 0.3).normalize();
        Uniforms {
            view_proj: self.view_proj.to_cols_array_2d(),
            eye: self.eye.extend(if view.studio { 2.0 } else { 1.0 }).to_array(),
            base_color: [r, g, b, 1.0],
            key_dir: key.extend(0.0).to_array(),
            fill_dir: fill.extend(0.0).to_array(),
            wire: [view.edges.max(0.0), 0.0, 0.0, 0.0],
            origin: origin.extend(0.0).to_array(),
            path: [0.0, 0.0, -1.0, 0.0],
        }
    }
}

/// Bounding rectangle of the corners in normalised device coordinates, seen from `eye`.
fn project(
    corners: &[Vec3; 8],
    eye: Vec3,
    (right, up, forward): (Vec3, Vec3, Vec3),
    tan_x: f32,
    tan_y: f32,
) -> (Vec2, Vec2) {
    let (mut lo, mut hi) = (Vec2::splat(f32::INFINITY), Vec2::splat(f32::NEG_INFINITY));
    for c in corners {
        let d = *c - eye;
        let depth = d.dot(forward).max(1e-6);
        let ndc = Vec2::new(d.dot(right) / (depth * tan_x), d.dot(up) / (depth * tan_y));
        lo = lo.min(ndc);
        hi = hi.max(ndc);
    }
    (lo, hi)
}

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rod() -> Aabb {
        Aabb { min: Vec3::new(-100.0, -5.0, 0.0), max: Vec3::new(100.0, 5.0, 10.0) }
    }

    #[test]
    fn orbit_framing_keeps_pivot_and_distance_while_turning() {
        let view =
            |az, el| ViewParams { azimuth_deg: az, elevation_deg: el, framing: Framing::Orbit, ..Default::default() };
        let a = Camera::fit(&rod(), &view(0.0, 25.0), 1.0);
        for (az, el) in [(37.0, 25.0), (90.0, 25.0), (211.0, 60.0), (300.0, -10.0)] {
            let b = Camera::fit(&rod(), &view(az, el), 1.0);
            assert_eq!(b.target, a.target, "pivot moved at az {az} el {el}");
            let (da, db) = ((a.eye - a.target).length(), (b.eye - b.target).length());
            assert!((db - da).abs() < da * 1e-5, "zoomed at az {az}: {da} vs {db}");
            assert!(da < rod().radius() * 6.0, "camera too far away: {da}");
        }
    }

    #[test]
    fn free_orbit_turns_like_the_upright_orbit_and_also_rolls() {
        let upright = ViewParams { azimuth_deg: 30.0, elevation_deg: 20.0, ..Default::default() };
        let near = |a: Vec3, b: Vec3| (a - b).length() < 1e-4;
        // Free orbit starts out looking the same way.
        let mut free = upright;
        free.set_free(true);
        assert!(near(free.axes().0, upright.axes().0) && near(free.axes().1, upright.axes().1));
        assert!(near(free.axes().2, upright.axes().2));
        // Pitch is the elevation of the upright orbit; yaw is its azimuth when looking level (it
        // turns about the screen's vertical, which is the world's only then).
        let mut turned = upright;
        turned.free_turn(0.0, 5f32.to_radians(), 0.0);
        let by_angles = ViewParams { elevation_deg: 25.0, ..upright };
        assert!(near(turned.axes().0, by_angles.axes().0), "{:?} {:?}", turned.axes().0, by_angles.axes().0);
        assert!(near(turned.axes().2, by_angles.axes().2));
        let level = ViewParams { azimuth_deg: 30.0, elevation_deg: 0.0, ..Default::default() };
        let mut yawed = level;
        yawed.free_turn(10f32.to_radians(), 0.0, 0.0);
        assert!(near(yawed.axes().0, ViewParams { azimuth_deg: 40.0, ..level }.axes().0));
        // Roll turns the model clockwise on the screen: what was at three o'clock goes down.
        let mut rolled = free;
        let (_, right, up, _) = free.axes();
        rolled.free_turn(0.0, 0.0, 20f32.to_radians());
        let (to_eye_after, right_after, up_after, _) = rolled.axes();
        assert!(near(to_eye_after, free.axes().0), "the view direction stays");
        assert!(right.dot(up_after) < -0.3, "{}", right.dot(up_after));
        assert!(up.dot(right_after) > 0.3, "twelve o'clock goes right");
        // Over the pole: the upright orbit stops at 89.5 degrees, free orbit goes on.
        let mut over = free;
        over.free_turn(0.0, 120f32.to_radians(), 0.0);
        assert!(over.axes().0.z < 0.8 && over.axes().2.z < 0.0, "upside down after 120 degrees up");
        // Back to the upright orbit keeps the direction.
        let mut back = turned;
        back.set_free(false);
        assert!(back.orientation.is_none());
        assert!(near(back.axes().0, turned.axes().0));
        // The round trip of azimuth and elevation.
        let (az, el) = azimuth_elevation_of(orientation_of(-70.0, 33.0));
        assert!((az + 70.0).abs() < 1e-3 && (el - 33.0).abs() < 1e-3);
    }

    #[test]
    fn free_orbit_framing_keeps_the_model_in_view_from_any_side() {
        let b = Aabb { min: Vec3::new(-40.0, -10.0, -5.0), max: Vec3::new(40.0, 10.0, 5.0) };
        let mut view = ViewParams { framing: Framing::Orbit, ..Default::default() };
        view.set_free(true);
        for roll in [0.0f32, 0.7, 1.5] {
            view.free_turn(0.5, 0.3, roll);
            let cam = Camera::fit(&b, &view, 1.6);
            for c in corners(&b) {
                let clip = cam.view_proj * c.extend(1.0);
                let (x, y) = (clip.x / clip.w, clip.y / clip.w);
                assert!(x.abs() <= 1.0 && y.abs() <= 1.0, "corner outside the view: {x} {y}");
            }
        }
    }

    #[test]
    fn rays_and_projection_agree() {
        let b = rod();
        let view = ViewParams { azimuth_deg: 40.0, elevation_deg: 20.0, framing: Framing::Orbit, ..Default::default() };
        let corner = Vec3::new(100.0, -5.0, 10.0);
        let ndc = project_point(&b, &view, 1.5, corner).unwrap();
        assert!(ndc.abs().max_element() < 1.0, "corner in view: {ndc}");
        let (origin, dir) = view_ray(&b, &view, 1.5, ndc);
        // The ray through the corner's screen position passes the corner.
        let along = (corner - origin).dot(dir);
        assert!((origin + dir * along - corner).length() < 1e-2);
        // Straight through the centre of the view hits the pivot line.
        let (o, d) = view_ray(&b, &view, 1.5, Vec2::ZERO);
        assert!((o + d * (b.center() - o).dot(d) - b.center()).length() < 1e-2);
        // The matrix for many points puts them where the camera draws them.
        let clip = view_projection(&b, &view, 1.5) * corner.extend(1.0);
        assert!((Vec2::new(clip.x, clip.y) / clip.w - ndc).length() < 1e-5);
    }

    #[test]
    fn orbit_fits_the_model_at_every_angle_and_tight_differs() {
        let b = rod();
        for az in (0..360).step_by(10) {
            let view = ViewParams { azimuth_deg: az as f32, framing: Framing::Orbit, ..Default::default() };
            let cam = Camera::fit(&b, &view, 1.0);
            let (lo, hi) = project(
                &corners(&b),
                cam.eye,
                (cam.right, cam.up, cam.forward),
                (FOV_Y_DEG.to_radians() * 0.5).tan(),
                (FOV_Y_DEG.to_radians() * 0.5).tan(),
            );
            assert!(lo.min_element() >= -1.0 && hi.max_element() <= 1.0, "cut off at az {az}: {lo} {hi}");
        }
        let tight = |az| Camera::fit(&b, &ViewParams { azimuth_deg: az, ..Default::default() }, 1.0);
        assert!((tight(0.0).eye - tight(0.0).target).length() != (tight(90.0).eye - tight(90.0).target).length());
    }
}
