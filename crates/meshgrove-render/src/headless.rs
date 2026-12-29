use std::sync::{Arc, Mutex};

use image::RgbaImage;
use meshgrove_core::Mesh;

use crate::renderer::{GpuMesh, Renderer, ViewParams};

#[derive(Debug, thiserror::Error)]
pub enum RenderError {
    #[error("no usable GPU adapter: {0}")]
    NoAdapter(String),
    #[error("could not create GPU device: {0}")]
    Device(String),
    #[error("mesh has no finite vertices")]
    EmptyMesh,
    #[error("GPU readback failed: {0}")]
    Readback(String),
}

/// Draws pictures without a window: thumbnails, and those of the Dolphin thumbnailer.
pub struct HeadlessRenderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    renderer: Renderer,
    /// Held while a picture is sent.
    submitting: Arc<Mutex<()>>,
    pub adapter_info: wgpu::AdapterInfo,
}

impl HeadlessRenderer {
    /// On a device of its own. Backend selection honours `WGPU_BACKEND` / `WGPU_ADAPTER_NAME`
    /// (e.g. lavapipe in CI).
    pub fn new() -> Result<HeadlessRenderer, RenderError> {
        pollster::block_on(Self::with(crate::renderer::device_features))
    }

    /// On the device a window draws on, with the window's `renderer`. For a program that has a
    /// window on a software renderer: Windows' crashes now and then where two devices draw at
    /// once. `submitting` is to be held while a window opens or changes its size: wgpu wants the
    /// device to come to rest for that, and ends the program if something is sent just then.
    pub fn beside_window(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        adapter_info: wgpu::AdapterInfo,
        renderer: &Renderer,
        submitting: Arc<Mutex<()>>,
    ) -> HeadlessRenderer {
        let (device, queue, renderer) = (device.clone(), queue.clone(), renderer.clone());
        HeadlessRenderer { device, queue, renderer, submitting, adapter_info }
    }

    /// With a device that has the `features` chosen for its adapter.
    async fn with(features: impl Fn(&wgpu::Adapter) -> wgpu::Features) -> Result<HeadlessRenderer, RenderError> {
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle_from_env();
        // Vulkan (lavapipe in CI) is all we need; skipping GL avoids EGL noise at shutdown.
        desc.backends = wgpu::Backends::from_env().unwrap_or(wgpu::Backends::PRIMARY);
        desc.flags.remove(crate::renderer::UNUSED_INSTANCE_FLAGS);
        let instance = wgpu::Instance::new(desc);
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                force_fallback_adapter: false,
                compatible_surface: None,
                apply_limit_buckets: false,
            })
            .await
            .map_err(|e| RenderError::NoAdapter(e.to_string()))?;
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("meshgrove headless"),
                // Take everything the adapter offers so huge meshes and textures fit.
                required_limits: adapter.limits(),
                required_features: features(&adapter),
                ..Default::default()
            })
            .await
            .map_err(|e| RenderError::Device(e.to_string()))?;
        let renderer = Renderer::new(&device, &adapter);
        Ok(HeadlessRenderer { device, queue, renderer, submitting: Arc::default(), adapter_info: adapter.get_info() })
    }

    /// The device, its queue and the renderer, for uploading and drawing meshes directly.
    pub fn parts(&self) -> (&wgpu::Device, &wgpu::Queue, &Renderer) {
        (&self.device, &self.queue, &self.renderer)
    }

    /// Renders `mesh` into a `size`×`size` image with straight (non-premultiplied) alpha.
    pub fn render(&self, mesh: &Mesh, size: u32, view: &ViewParams) -> Result<RgbaImage, RenderError> {
        let gpu_mesh = self.renderer.upload(&self.device, &self.queue, mesh).ok_or(RenderError::EmptyMesh)?;
        let target = self.renderer.create_picture_target(&self.device, size, size, wgpu::TextureUsages::COPY_SRC);
        self.renderer.read(&self.device, &self.queue, &target, &gpu_mesh, view, &self.submitting)
    }
}

impl Renderer {
    /// Draws an uploaded mesh into a new `width`×`height` image (straight alpha) and waits for
    /// it — thumbnails, and picture export from the viewer.
    pub fn render_image(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        mesh: &GpuMesh,
        view: &ViewParams,
        width: u32,
        height: u32,
    ) -> Result<RgbaImage, RenderError> {
        let target = self.create_picture_target(device, width, height, wgpu::TextureUsages::COPY_SRC);
        self.read(device, queue, &target, mesh, view, &Mutex::new(()))
    }

    /// Draws `mesh` into `target` (made with `COPY_SRC`) and reads the picture back; holds
    /// `submitting` while the drawing is sent.
    fn read(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        target: &crate::RenderTarget,
        mesh: &GpuMesh,
        view: &ViewParams,
        submitting: &Mutex<()>,
    ) -> Result<RgbaImage, RenderError> {
        // Rows in a texture→buffer copy must be padded to 256 bytes.
        let unpadded = target.width * 4;
        let padded = unpadded.div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("meshgrove readback"),
            size: padded as u64 * target.height as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        let mut encoder =
            device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("meshgrove image") });
        self.draw(queue, &mut encoder, target, mesh, view);
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &target.color,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(padded), rows_per_image: None },
            },
            wgpu::Extent3d { width: target.width, height: target.height, depth_or_array_layers: 1 },
        );
        let index = {
            let _submitting = submitting.lock().unwrap_or_else(|p| p.into_inner());
            mesh.submit(queue, encoder)
        };

        let (tx, rx) = std::sync::mpsc::channel();
        readback.map_async(wgpu::MapMode::Read, .., move |result| {
            let _ = tx.send(result);
        });
        // Not for what a window has sent since.
        let sent = wgpu::PollType::Wait { submission_index: Some(index), timeout: None };
        device.poll(sent).map_err(|e| RenderError::Readback(e.to_string()))?;
        rx.recv()
            .map_err(|e| RenderError::Readback(e.to_string()))?
            .map_err(|e| RenderError::Readback(e.to_string()))?;

        let mut pixels = Vec::with_capacity((unpadded * target.height) as usize);
        {
            let data = readback.get_mapped_range(..).map_err(|e| RenderError::Readback(e.to_string()))?;
            for row in data.chunks_exact(padded as usize) {
                pixels.extend_from_slice(&row[..unpadded as usize]);
            }
        }
        readback.unmap();
        unpremultiply(&mut pixels);
        Ok(RgbaImage::from_raw(target.width, target.height, pixels).expect("buffer size matches image size"))
    }
}

/// MSAA-resolved edges against a transparent clear are premultiplied; PNG wants straight alpha.
fn unpremultiply(pixels: &mut [u8]) {
    for px in pixels.as_chunks_mut::<4>().0 {
        let a = px[3];
        if a != 0 && a != 255 {
            for c in &mut px[..3] {
                *c = ((*c as u32 * 255 + a as u32 / 2) / a as u32).min(255) as u8;
            }
        }
    }
}

/// Held by a test that draws: tests run side by side, and Windows' software renderer crashes now
/// and then where several devices draw at once.
#[cfg(test)]
pub(crate) fn alone() -> std::sync::MutexGuard<'static, ()> {
    static DRAWING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    DRAWING.lock().unwrap_or_else(|p| p.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// On a software renderer the views of a window are drawn with one sample per pixel, so
    /// every pixel is the model or not; a picture that is kept has its edges smoothed.
    #[test]
    fn a_software_renderers_views_go_without_smoothed_edges() {
        let _alone = alone();
        let gpu = match HeadlessRenderer::new() {
            Ok(gpu) => gpu,
            Err(e) if std::env::var_os("MESHGROVE_REQUIRE_GPU").is_none() => {
                eprintln!("skipping GPU test: {e}");
                return;
            }
            Err(e) => panic!("{e}"),
        };
        let (device, queue, _) = gpu.parts();
        let smooth = gpu.renderer.smooth();
        let renderer = Renderer::with(device, smooth, true);
        assert!(renderer.software());
        let mesh = renderer.upload(device, queue, &Mesh::cube(20.0)).unwrap();
        let view = ViewParams::default();
        let half = |image: &RgbaImage| image.pixels().filter(|p| p[3] != 0 && p[3] != 255).count();
        let covered = |image: &RgbaImage| image.pixels().filter(|p| p[3] == 255).count();

        let target = renderer.create_target(device, 128, 128, wgpu::TextureUsages::COPY_SRC);
        let shown = renderer.read(device, queue, &target, &mesh, &view, &Mutex::new(())).unwrap();
        assert_eq!(half(&shown), 0, "a view has no half-covered pixels");
        assert!(covered(&shown) > 2000, "the cube is drawn: {}", covered(&shown));

        let kept = renderer.render_image(device, queue, &mesh, &view, 128, 128).unwrap();
        if smooth > 1 {
            assert!(half(&kept) > 50, "a kept picture has smoothed edges: {}", half(&kept));
        }
        // With a graphics card both are the same.
        let renderer = Renderer::with(device, smooth, false);
        assert!(!renderer.software());
        let target = renderer.create_target(device, 128, 128, wgpu::TextureUsages::COPY_SRC);
        let shown = renderer.read(device, queue, &target, &mesh, &view, &Mutex::new(())).unwrap();
        assert_eq!(shown, kept);
    }

    /// Thumbnails drawn on a window's device, while the window draws too, look like those from a
    /// device of their own.
    #[test]
    fn pictures_drawn_beside_a_window_look_the_same() {
        let _alone = alone();
        let gpu = match HeadlessRenderer::new() {
            Ok(gpu) => gpu,
            Err(e) if std::env::var_os("MESHGROVE_REQUIRE_GPU").is_none() => {
                eprintln!("skipping GPU test: {e}");
                return;
            }
            Err(e) => panic!("{e}"),
        };
        let (cube, view) = (Mesh::cube(20.0), ViewParams::default());
        let usual = gpu.render(&cube, 96, &view).unwrap();

        let window = Renderer::with(&gpu.device, gpu.renderer.smooth(), true);
        let beside =
            HeadlessRenderer::beside_window(&gpu.device, &gpu.queue, gpu.adapter_info.clone(), &window, Arc::default());
        let shown = window.upload(&gpu.device, &gpu.queue, &cube).unwrap();
        std::thread::scope(|s| {
            let pictures = s.spawn(|| (0..20).map(|_| beside.render(&cube, 96, &view).unwrap()).collect::<Vec<_>>());
            while !pictures.is_finished() {
                let target = window.create_target(&gpu.device, 320, 200, wgpu::TextureUsages::COPY_SRC);
                window.read(&gpu.device, &gpu.queue, &target, &shown, &view, &Mutex::new(())).unwrap();
            }
            assert!(pictures.join().unwrap().iter().all(|picture| *picture == usual));
        });
    }

    /// A mesh whose buffers the program fills itself (a software renderer's) is drawn like
    /// any other, colours and their later changes included.
    #[test]
    fn a_mesh_in_buffers_the_program_fills_looks_the_same() {
        let _alone = alone();
        let direct = wgpu::Features::MAPPABLE_PRIMARY_BUFFERS;
        let (Ok(usual), Ok(filled)) = (
            pollster::block_on(HeadlessRenderer::with(|_| wgpu::Features::empty())),
            pollster::block_on(HeadlessRenderer::with(|adapter| adapter.features() & direct)),
        ) else {
            assert!(std::env::var_os("MESHGROVE_REQUIRE_GPU").is_none(), "no GPU");
            eprintln!("skipping GPU test: no adapter");
            return;
        };
        if !filled.device.features().contains(direct) {
            eprintln!("skipping: the adapter has no buffers a program can fill itself");
            return;
        }
        assert!(!usual.device.features().contains(direct));
        let mut cube = Mesh::cube(20.0);
        let view = ViewParams::default();
        assert_eq!(filled.render(&cube, 128, &view).unwrap(), usual.render(&cube, 128, &view).unwrap());

        let n = cube.triangle_count();
        cube.colors = Some((0..n).map(|i| if i < n / 2 { [230, 30, 30, 255] } else { [30, 30, 230, 255] }).collect());
        let pictures = [&filled, &usual].map(|gpu| {
            let mesh = gpu.renderer.upload(&gpu.device, &gpu.queue, &cube).unwrap();
            let before = gpu.renderer.render_image(&gpu.device, &gpu.queue, &mesh, &view, 128, 128).unwrap();
            assert!(mesh.tint_triangles(&gpu.queue, &[0, 1, 2], [20, 200, 20, 255]));
            let after = gpu.renderer.render_image(&gpu.device, &gpu.queue, &mesh, &view, 128, 128).unwrap();
            assert_ne!(before, after, "the new colour shows");
            (before, after)
        });
        assert_eq!(pictures[0], pictures[1]);
    }

    /// G-code toolpaths are drawn as the print stands at a layer: what lies above it stays
    /// out of the picture, the camera stays where it is, and the top layer shows it all.
    #[test]
    fn toolpaths_show_the_print_up_to_a_layer() {
        use crate::renderer::{PathSegment, PreparedMesh, Toolpaths};
        use meshgrove_core::loaders::gcode::GcodeLayer;
        let _alone = alone();
        let gpu = match HeadlessRenderer::new() {
            Ok(gpu) => gpu,
            Err(e) if std::env::var_os("MESHGROVE_REQUIRE_GPU").is_none() => {
                eprintln!("skipping GPU test: {e}");
                return;
            }
            Err(e) => panic!("{e}"),
        };
        // A hollow tower 20 mm wide and 20 mm high: 40 layers of a square.
        let mut paths = Toolpaths { width: 0.8, height: 0.5, ..Default::default() };
        let corners = [[0.0, 0.0], [20.0, 0.0], [20.0, 20.0], [0.0, 20.0], [0.0, 0.0]];
        for layer in 0..40u32 {
            let z = 0.5 * (layer + 1) as f32;
            for side in corners.windows(2) {
                let [a, b] = [side[0], side[1]].map(|[x, y]| [x, y, z]);
                paths.segments.push(PathSegment { from: a, to: b, color: [200, 80, 40, 255], layer });
            }
            paths.layers.push(GcodeLayer { end: paths.segments.len() as u32, z });
        }
        let (device, queue, renderer) = gpu.parts();
        let mesh = PreparedMesh::of_paths(paths).unwrap().upload(device, queue);
        assert!(mesh.is_toolpaths() && mesh.layers().len() == 40);
        assert_eq!(mesh.byte_size(), 160 * 32);
        assert!((mesh.bounds.size() - glam::Vec3::new(20.8, 20.8, 20.0)).length() < 1e-4, "{:?}", mesh.bounds);

        let picture = |layer| {
            let view = ViewParams { layer, ..ViewParams::default() };
            renderer.render_image(device, queue, &mesh, &view, 128, 128).unwrap()
        };
        let drawn_above =
            |image: &RgbaImage, row: u32| image.enumerate_pixels().filter(|(_, y, p)| *y < row && p[3] > 0).count();
        let all = picture(None);
        assert!(drawn_above(&all, 40) > 100, "the tower's top is drawn: {}", drawn_above(&all, 40));
        let low = picture(Some(4));
        if let Some(dir) = std::env::var_os("MESHGROVE_TEST_PICTURES") {
            all.save(std::path::Path::new(&dir).join("toolpaths-all.png")).unwrap();
            low.save(std::path::Path::new(&dir).join("toolpaths-layer5.png")).unwrap();
        }
        assert_eq!(drawn_above(&low, 40), 0, "nothing above the fifth layer");
        assert!(low.pixels().filter(|p| p[3] > 0).count() > 200, "the first layers are");
        assert_eq!(picture(Some(39)), all, "the top layer shows all of it as it is");
        assert_eq!(picture(Some(400)), all, "so does a layer the print does not have");
    }
}
