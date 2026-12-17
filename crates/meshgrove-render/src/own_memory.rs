//! Buffers for the software renderer of Windows, in ordinary memory.
//!
//! What wgpu lets a program write to lies in memory that bypasses the processor's caches: right
//! for a graphics card that fetches it from there, but here the processor draws, and reads such
//! memory many times slower than any other. So these buffers are made with DirectX itself.

use std::ptr::{NonNull, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};

use meshgrove_core::loaders::stl::Corners;
use wgpu::hal::{api::Dx12, dx12};
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_UNKNOWN, DXGI_SAMPLE_DESC};

/// The memory of a vertex buffer, to be filled once, in blocks, by any number of threads.
pub(crate) struct OwnMemory {
    at: NonNull<Corners>,
    triangles: usize,
    block: usize,
    /// Which blocks are being written or have been.
    taken: Vec<AtomicBool>,
    /// Keeps the memory where it is.
    _buffer: ID3D12Resource,
}

// SAFETY: the memory belongs to the process, not to a thread, and `taken` gives each part of it
// to one thread alone.
unsafe impl Send for OwnMemory {}
// SAFETY: as above.
unsafe impl Sync for OwnMemory {}

impl OwnMemory {
    /// A vertex buffer for so many triangles, written in blocks of `block`. `None` where wgpu
    /// draws with something else than DirectX, or there is no memory left.
    pub fn vertices(device: &wgpu::Device, triangles: usize, block: usize) -> Option<(wgpu::Buffer, OwnMemory)> {
        let size = (triangles * size_of::<Corners>()) as u64;
        let (buffer, at, _buffer) = buffer(device, "meshgrove mesh vertices", size, wgpu::BufferUsages::VERTEX)?;
        let taken = (0..triangles.div_ceil(block)).map(|_| AtomicBool::new(false)).collect();
        Some((buffer, OwnMemory { at: at.cast(), triangles, block, taken, _buffer }))
    }

    /// Writes block `block` of the buffer, as [`crate::MeshUpload::write`]. `None` if it was
    /// written before.
    pub fn write<R>(&self, block: usize, fill: impl FnOnce(wgpu::WriteOnly<'_, [Corners]>) -> R) -> Option<R> {
        if self.taken.get(block)?.swap(true, Ordering::AcqRel) {
            return None;
        }
        let first = block * self.block;
        let count = self.block.min(self.triangles - first);
        // SAFETY: `taken` has as many blocks as the buffer, so these triangles lie in it; they are
        // bytes, aligned anywhere. No other call gets them, and the renderer reads them only once
        // the mesh is drawn, which is after all of it is written.
        let room = unsafe { wgpu::WriteOnly::new(NonNull::slice_from_raw_parts(self.at.add(first), count)) };
        Some(fill(room))
    }
}

/// A buffer of `size` bytes, and where it lies in memory for as long as there is the resource.
/// `None` where wgpu draws with something else than DirectX, or there is no memory left.
fn buffer(
    device: &wgpu::Device,
    label: &str,
    size: u64,
    usage: wgpu::BufferUsages,
) -> Option<(wgpu::Buffer, NonNull<u8>, ID3D12Resource)> {
    let memory = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_CUSTOM,
        CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_WRITE_BACK,
        MemoryPoolPreference: D3D12_MEMORY_POOL_L0,
        CreationNodeMask: 0,
        VisibleNodeMask: 0,
    };
    let shape = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Alignment: 0,
        Width: size,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: DXGI_FORMAT_UNKNOWN,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: D3D12_RESOURCE_FLAG_NONE,
    };
    let (mut made, mut at) = (None::<ID3D12Resource>, null_mut());
    // SAFETY: all that is passed lives until the calls return, and describes a plain buffer of
    // `size` bytes, which DirectX hands over zeroed.
    let made = unsafe {
        let directx = device.as_hal::<Dx12>()?;
        let (kind, state) = (D3D12_HEAP_FLAG_NONE, D3D12_RESOURCE_STATE_COMMON);
        directx.raw_device().CreateCommittedResource(&memory, kind, &shape, state, None, &mut made).ok()?;
        let made = made?;
        made.Map(0, None, Some(&mut at)).ok()?;
        made
    };
    let described = wgpu::BufferDescriptor { label: Some(label), size, usage, mapped_at_creation: false };
    // SAFETY: the resource is a buffer of this device and of this size, and may be used as any
    // buffer that the graphics side only reads.
    let buffer = unsafe {
        let raw = dx12::Device::buffer_from_raw(made.clone(), size);
        device.create_buffer_from_hal::<Dx12>(raw, &described)
    };
    Some((buffer, NonNull::new(at.cast())?, made))
}

/// A buffer that holds `data`, only to be read from then on, for a device whose software renderer
/// takes what comes through the queue slowly: 18 ms for a thumbnail, where it is 0.4 ms from here.
/// `None` where such memory cannot be had: the queue has to do it.
pub fn buffer_from(device: &wgpu::Device, data: &[u8], usage: wgpu::BufferUsages) -> Option<wgpu::Buffer> {
    if data.is_empty() {
        return None;
    }
    let (buffer, at, _) = buffer(device, "meshgrove data", data.len() as u64, usage)?;
    // SAFETY: there is room for all of `data`, and nothing else knows of the buffer yet, which
    // keeps the memory.
    unsafe { at.copy_from_nonoverlapping(NonNull::from(data).cast(), data.len()) };
    Some(buffer)
}
