//! A render target that egui can show as an image: the mesh is drawn with our own MSAA and
//! depth buffers (independent of egui's pass) into a texture registered with egui.

use std::sync::{Arc, Weak};

use egui::mutex::RwLock;
use meshgrove_render::{GpuMesh, RenderTarget, Renderer, ViewParams};

#[derive(Default)]
pub struct OffscreenView {
    target: Option<(RenderTarget, egui::TextureId)>,
    /// Where the texture is registered: egui keeps it (and its memory) until it is told that
    /// the view is gone.
    registered: Weak<RwLock<egui_wgpu::Renderer>>,
}

impl Drop for OffscreenView {
    fn drop(&mut self) {
        if let (Some((_, id)), Some(renderer)) = (&self.target, self.registered.upgrade()) {
            renderer.write().free_texture(id);
        }
    }
}

impl OffscreenView {
    /// Makes sure the texture is `width`×`height` physical pixels; returns true if it was (re)created
    /// and therefore holds no picture yet.
    pub fn ensure_size(&mut self, rs: &egui_wgpu::RenderState, renderer: &Renderer, width: u32, height: u32) -> bool {
        if self.target.as_ref().is_some_and(|(t, _)| t.width == width && t.height == height) {
            return false;
        }
        let target = renderer.create_target(&rs.device, width, height, wgpu::TextureUsages::TEXTURE_BINDING);
        let mut egui_renderer = rs.renderer.write();
        let id = match &self.target {
            Some((_, id)) => {
                egui_renderer.update_egui_texture_from_wgpu_texture(
                    &rs.device,
                    &target.color_view,
                    wgpu::FilterMode::Linear,
                    *id,
                );
                *id
            }
            None => egui_renderer.register_native_texture(&rs.device, &target.color_view, wgpu::FilterMode::Linear),
        };
        self.target = Some((target, id));
        self.registered = Arc::downgrade(&rs.renderer);
        true
    }

    pub fn render(&self, rs: &egui_wgpu::RenderState, renderer: &Renderer, mesh: &GpuMesh, view: &ViewParams) {
        self.render_fitted(rs, renderer, mesh, &mesh.bounds, view);
    }

    /// Like `render`, with the camera fitted to `bounds` instead of the mesh's own.
    pub fn render_fitted(
        &self,
        rs: &egui_wgpu::RenderState,
        renderer: &Renderer,
        mesh: &GpuMesh,
        bounds: &meshgrove_core::Aabb,
        view: &ViewParams,
    ) {
        let Some((target, _)) = &self.target else { return };
        let mut encoder =
            rs.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("meshgrove offscreen") });
        renderer.draw_fitted(&rs.queue, &mut encoder, target, mesh, bounds, view);
        mesh.submit(&rs.queue, encoder);
    }

    /// The texture egui shows, once there is a target.
    pub fn texture(&self) -> Option<egui::TextureId> {
        self.target.as_ref().map(|(_, id)| *id)
    }

    pub fn paint(&self, painter: &egui::Painter, rect: egui::Rect) {
        if let Some((_, id)) = &self.target {
            let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
            painter.image(*id, rect, uv, egui::Color32::WHITE);
        }
    }
}

/// Physical pixel size of a rect in points.
pub fn pixel_size(ctx: &egui::Context, rect: egui::Rect) -> (u32, u32) {
    let ppp = ctx.pixels_per_point();
    ((rect.width() * ppp).round().max(1.0) as u32, (rect.height() * ppp).round().max(1.0) as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A view that is gone gives its picture back: egui keeps what is registered with it.
    #[test]
    fn a_view_that_is_gone_frees_its_texture() {
        let gpu = match meshgrove_render::HeadlessRenderer::new() {
            Ok(gpu) => gpu,
            Err(e) if std::env::var_os("MESHGROVE_REQUIRE_GPU").is_none() => return eprintln!("skipped: {e}"),
            Err(e) => panic!("{e}"),
        };
        let (device, _, renderer) = gpu.parts();
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let egui_renderer = Arc::new(RwLock::new(egui_wgpu::Renderer::new(device, format, Default::default())));
        let target = renderer.create_target(device, 32, 32, wgpu::TextureUsages::TEXTURE_BINDING);
        let id = egui_renderer.write().register_native_texture(device, &target.color_view, wgpu::FilterMode::Linear);
        let view = OffscreenView { target: Some((target, id)), registered: Arc::downgrade(&egui_renderer) };
        assert!(egui_renderer.read().texture(&id).is_some());
        drop(view);
        assert!(egui_renderer.read().texture(&id).is_none());
    }
}
