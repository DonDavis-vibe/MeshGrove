//! Triangles on their way to the graphics card, from several threads at once.
//!
//! A big model is mostly moved around in memory while it loads, and memory is slow beside the
//! processor and the graphics card. So its triangles are moved once: whoever reads them writes
//! them straight into memory the graphics card copies from, a block at a time, and as the
//! blocks are small and only a few are on their way at once, a model needs hardly any memory
//! besides what it takes on the card.

use std::collections::VecDeque;
use std::ops::Range;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use glam::Vec3;
use meshgrove_core::Aabb;
use meshgrove_core::loaders::stl::Corners;

use crate::renderer::{Chunk, GpuMesh};

/// Triangles in a block: about 4 MiB. Even, so that blocks lie where the program may write
/// them itself (multiples of eight bytes).
const BLOCK: usize = (4 << 20) / TRIANGLE / 2 * 2;
/// Triangles in a vertex buffer, 64 MiB: well below wgpu's default `max_buffer_size` of 256.
const CHUNK: usize = 16 * BLOCK;
const TRIANGLE: usize = size_of::<Corners>();
/// Blocks on their way to the card at once, besides those being written.
const IN_FLIGHT: usize = 8;

/// The vertex buffers of a mesh while they are filled, block by block, by any number of threads.
pub struct MeshUpload {
    device: wgpu::Device,
    queue: wgpu::Queue,
    triangles: usize,
    buffers: Vec<wgpu::Buffer>,
    in_flight: Mutex<VecDeque<wgpu::SubmissionIndex>>,
    /// Held while a block is sent, and while a drawing of the unfinished mesh is
    /// ([`GpuMesh::submit`]).
    turn: Arc<Mutex<()>>,
    /// On a software renderer the program fills the buffers themselves
    /// ([`crate::device_features`]): how many blocks of each are still to be written.
    direct: Option<Vec<AtomicUsize>>,
}

impl MeshUpload {
    /// How many blocks a mesh of so many triangles comes in.
    pub fn blocks(triangles: usize) -> usize {
        triangles.div_ceil(BLOCK)
    }

    /// The triangles of block `block`.
    pub fn block(block: usize, triangles: usize) -> Range<usize> {
        (block * BLOCK).min(triangles)..((block + 1) * BLOCK).min(triangles)
    }

    /// Room for a mesh of so many triangles.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, triangles: usize) -> MeshUpload {
        let direct = device.features().contains(wgpu::Features::MAPPABLE_PRIMARY_BUFFERS);
        let chunks = || (0..triangles.div_ceil(CHUNK)).map(|i| (triangles - i * CHUNK).min(CHUNK));
        let usage = match direct {
            true => wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::MAP_WRITE,
            false => wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        };
        let buffers = chunks()
            .map(|n| {
                device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("meshgrove mesh vertices"),
                    size: (n * TRIANGLE) as u64,
                    usage: if cfg!(test) && !direct { usage | wgpu::BufferUsages::COPY_SRC } else { usage },
                    mapped_at_creation: direct,
                })
            })
            .collect();
        MeshUpload {
            device: device.clone(),
            queue: queue.clone(),
            triangles,
            buffers,
            in_flight: Mutex::default(),
            turn: Arc::default(),
            direct: direct.then(|| chunks().map(|n| AtomicUsize::new(n.div_ceil(BLOCK))).collect()),
        }
    }

    /// Whether the mesh can be drawn while blocks of it are missing (they then show nothing).
    /// Not where the program fills the buffers themselves: one is the program's or the
    /// renderer's, never both.
    pub fn shows_early(&self) -> bool {
        self.direct.is_none()
    }

    /// Writes block `block`: `fill` gets room for exactly its triangles ([`MeshUpload::block`])
    /// and must fill all of it. Each block is to be written once. `None` when the graphics
    /// device is gone.
    pub fn write<R>(&self, block: usize, fill: impl FnOnce(wgpu::WriteOnly<'_, [Corners]>) -> R) -> Option<R> {
        let range = MeshUpload::block(block, self.triangles);
        let (buffer, at) = (&self.buffers[range.start / CHUNK], (range.start % CHUNK * TRIANGLE) as u64);
        let size = wgpu::BufferSize::new((range.len() * TRIANGLE) as u64)?;
        if let Some(missing) = &self.direct {
            let mut view = buffer.slice(at..at + size.get()).get_mapped_range_mut().ok()?;
            let filled = fill(view.slice(..).into_chunks().0);
            drop(view);
            if missing[range.start / CHUNK].fetch_sub(1, Ordering::AcqRel) == 1 {
                buffer.unmap();
            }
            return Some(filled);
        }
        let mut view = self.queue.write_buffer_with(buffer, at, size)?;
        let filled = fill(view.slice(..).into_chunks().0);
        let sent = {
            let _turn = self.turn.lock().unwrap_or_else(|p| p.into_inner());
            drop(view);
            self.queue.submit([])
        };
        // Waits for the oldest block once enough are on their way: its memory is free again then.
        let oldest = {
            let mut in_flight = self.in_flight.lock().unwrap_or_else(|p| p.into_inner());
            in_flight.push_back(sent);
            if in_flight.len() > IN_FLIGHT { in_flight.pop_front() } else { None }
        };
        if let Some(oldest) = oldest {
            let _ = self.device.poll(wgpu::PollType::Wait { submission_index: Some(oldest), timeout: None });
        }
        Some(filled)
    }

    /// The mesh these blocks make, once all are written; `bounds` is the box around its points
    /// as they were written.
    pub fn mesh(&self, bounds: Aabb) -> GpuMesh {
        self.mesh_around(bounds.center(), bounds)
    }

    /// The mesh while blocks are missing ([`MeshUpload::shows_early`]), as it will stand in
    /// `bounds`. What is written later shows in it all the same.
    pub fn mesh_so_far(&self, bounds: Aabb) -> GpuMesh {
        GpuMesh { filling: Some(self.turn.clone()), ..self.mesh(bounds) }
    }

    fn mesh_around(&self, origin: Vec3, bounds: Aabb) -> GpuMesh {
        let last = self.buffers.len().saturating_sub(1);
        let vertices = |i| if i == last { self.triangles - last * CHUNK } else { CHUNK } * 3;
        let chunk = |(i, positions): (usize, &wgpu::Buffer)| Chunk {
            positions: positions.clone(),
            colors: None,
            vertices: vertices(i) as u32,
        };
        GpuMesh {
            chunks: self.buffers.iter().enumerate().map(chunk).collect(),
            per_chunk: CHUNK * 3,
            origin,
            bounds: Aabb { min: bounds.min - origin, max: bounds.max - origin },
            triangle_count: self.triangles,
            filling: None,
        }
    }
}

/// Uploads a triangle soup that is already recentred, with `bounds` in those coordinates, and
/// one sRGB colour per vertex if it has them. Colours can be changed later
/// ([`GpuMesh::set_triangle_colors`]). For a caller that keeps the soup (to pick on it): one
/// soup serves the GPU and the picking.
pub fn upload_soup(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    soup: &[[f32; 3]],
    bounds: Aabb,
    colors: Option<&[[u8; 4]]>,
) -> GpuMesh {
    upload_around(device, queue, soup, Vec3::ZERO, bounds, colors)
}

/// [`upload_soup`] for a soup as it is in its file: the mesh is shown recentred on `origin`.
/// `bounds` is the box around the soup's points.
pub(crate) fn upload_around(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    soup: &[[f32; 3]],
    origin: Vec3,
    bounds: Aabb,
    colors: Option<&[[u8; 4]]>,
) -> GpuMesh {
    let triangles: &[Corners] = bytemuck::cast_slice(soup.as_chunks::<3>().0);
    let upload = MeshUpload::new(device, queue, triangles.len());
    let next = AtomicUsize::new(0);
    let blocks = MeshUpload::blocks(triangles.len());
    let work = || {
        loop {
            let block = next.fetch_add(1, Ordering::Relaxed);
            if block >= blocks {
                break;
            }
            upload.write(block, |mut room| room.copy_from_slice(&triangles[MeshUpload::block(block, triangles.len())]));
        }
    };
    std::thread::scope(|s| {
        for _ in 1..threads().min(blocks) {
            s.spawn(work);
        }
        work();
    });
    let mut mesh = upload.mesh_around(origin, bounds);
    if let Some(colors) = colors.filter(|c| c.len() == soup.len()) {
        let parts = colors.chunks(mesh.per_chunk);
        for (chunk, part) in mesh.chunks.iter_mut().zip(parts) {
            chunk.colors = Some(color_buffer(device, part));
        }
    }
    mesh
}

/// How many threads move triangles: more than a few only wait for the memory.
pub fn threads() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get()).min(8)
}

/// A vertex buffer of colours, which can be written again later.
fn color_buffer(device: &wgpu::Device, colors: &[[u8; 4]]) -> wgpu::Buffer {
    let usage = wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST;
    let direct = device.features().contains(wgpu::Features::MAPPABLE_PRIMARY_BUFFERS);
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("meshgrove mesh colours"),
        size: size_of_val(colors) as u64,
        usage: if direct { usage | wgpu::BufferUsages::MAP_WRITE } else { usage },
        mapped_at_creation: true,
    });
    let fill = |mut view: wgpu::BufferViewMut| view.copy_from_slice(bytemuck::cast_slice(colors));
    buffer.slice(..).get_mapped_range_mut().map(fill).expect("mapped at creation");
    buffer.unmap();
    buffer
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::HeadlessRenderer;

    /// The vertices of `mesh` as they lie on the graphics card.
    fn read_back(device: &wgpu::Device, queue: &wgpu::Queue, mesh: &GpuMesh) -> Vec<[f32; 3]> {
        let mut vertices = Vec::new();
        for chunk in &mesh.chunks {
            let size = chunk.vertices as u64 * 12;
            let back = device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let mut encoder = device.create_command_encoder(&Default::default());
            encoder.copy_buffer_to_buffer(&chunk.positions, 0, &back, 0, size);
            queue.submit([encoder.finish()]);
            back.map_async(wgpu::MapMode::Read, .., |r| r.unwrap());
            device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
            vertices.extend_from_slice(bytemuck::cast_slice(&back.get_mapped_range(..).unwrap()));
        }
        vertices
    }

    /// A graphics card whose vertex buffers can be read back (not those a program fills itself).
    fn gpu() -> Option<HeadlessRenderer> {
        match HeadlessRenderer::new() {
            Ok(gpu) => {
                let direct = gpu.parts().0.features().contains(wgpu::Features::MAPPABLE_PRIMARY_BUFFERS);
                (!direct).then_some(gpu)
            }
            Err(e) if std::env::var_os("MESHGROVE_REQUIRE_GPU").is_none() => {
                eprintln!("skipping GPU test: {e}");
                None
            }
            Err(e) => panic!("{e}"),
        }
    }

    /// A mesh that is drawn all the while its blocks arrive has every one of them in the end.
    #[test]
    fn drawing_a_mesh_loses_none_of_the_blocks_on_their_way() {
        let Some(gpu) = gpu() else { return };
        let (device, queue, renderer) = gpu.parts();
        let triangles = CHUNK * 2 + 7;
        let soup: Vec<[f32; 3]> = (0..triangles * 3).map(|i| [(i + 1) as f32, (i % 977) as f32, 1.0]).collect();
        let corners: &[Corners] = bytemuck::cast_slice(soup.as_chunks::<3>().0);
        let bounds = Aabb { min: Vec3::ZERO, max: Vec3::ONE };
        let target = renderer.create_target(device, 16, 16, wgpu::TextureUsages::empty());
        for _ in 0..8 {
            let upload = MeshUpload::new(device, queue, triangles);
            let (next, blocks) = (AtomicUsize::new(0), MeshUpload::blocks(triangles));
            std::thread::scope(|s| {
                let work = || {
                    loop {
                        let block = next.fetch_add(1, Ordering::Relaxed);
                        if block >= blocks {
                            break;
                        }
                        let part = &corners[MeshUpload::block(block, triangles)];
                        upload.write(block, |mut room| room.copy_from_slice(part));
                    }
                };
                let writers: Vec<_> = (0..4).map(|_| s.spawn(work)).collect();
                while writers.iter().any(|w| !w.is_finished()) {
                    let mesh = upload.mesh_so_far(bounds);
                    let mut encoder = device.create_command_encoder(&Default::default());
                    renderer.draw(queue, &mut encoder, &target, &mesh, &crate::ViewParams::default());
                    mesh.submit(queue, encoder);
                }
            });
            assert!(read_back(device, queue, &upload.mesh(bounds)) == soup, "a block is gone");
        }
    }

    /// Every triangle of a soup arrives where it belongs, whatever number of blocks and
    /// buffers it takes.
    #[test]
    fn every_block_arrives_in_its_place() {
        let Some(gpu) = gpu() else { return };
        let (device, queue, _) = gpu.parts();
        for triangles in [1, BLOCK - 1, BLOCK, BLOCK + 1, CHUNK, CHUNK + BLOCK + 7] {
            let soup: Vec<[f32; 3]> = (0..triangles * 3).map(|i| [i as f32, (i % 977) as f32, -(i as f32)]).collect();
            let bounds = Aabb { min: Vec3::ZERO, max: Vec3::ONE };
            let mesh = upload_soup(device, queue, &soup, bounds, None);
            assert_eq!(mesh.triangle_count, triangles);
            assert_eq!(mesh.byte_size(), triangles * 36);
            assert!(read_back(device, queue, &mesh) == soup, "{triangles} triangles");
        }
    }

    #[test]
    fn the_blocks_cover_all_triangles_once() {
        for triangles in [0, 1, BLOCK, BLOCK + 1, CHUNK * 2 + 5] {
            let mut end = 0;
            for block in 0..MeshUpload::blocks(triangles) {
                let range = MeshUpload::block(block, triangles);
                assert_eq!(range.start, end);
                assert!(!range.is_empty() && (range.start * TRIANGLE).is_multiple_of(8));
                end = range.end;
            }
            assert_eq!(end, triangles);
        }
        assert_eq!(CHUNK % BLOCK, 0, "no block lies in two buffers");
    }
}
