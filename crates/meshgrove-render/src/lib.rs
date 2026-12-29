//! One renderer for every place a model is drawn: gallery thumbnails (headless),
//! the 3D viewer and hover turntable (inside the GUI), and the Dolphin thumbnailer.

mod headless;
#[cfg(windows)]
mod own_memory;
mod renderer;
mod upload;

pub use headless::{HeadlessRenderer, RenderError};
#[cfg(windows)]
pub use own_memory::buffer_from;
pub use renderer::{
    COLOR_FORMAT, Framing, GpuMesh, PathSegment, PreparedMesh, RenderTarget, Renderer, Toolpaths,
    UNUSED_INSTANCE_FLAGS, ViewParams, default_model_color, device_features, graphics_card_device, project_point,
    upload_mesh, view_projection, view_ray, without_card,
};
pub use upload::{BlockSender, MeshUpload, threads as upload_threads, upload_soup};
