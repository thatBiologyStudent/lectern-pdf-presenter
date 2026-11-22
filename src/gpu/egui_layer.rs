//! egui on top of a window: input via `egui-winit`, drawing via `egui-wgpu`.
//!
//! The slide is drawn first by `SlidePass` (pixel-exact), then egui is painted over it
//! in the same frame and command encoder, so the two never flicker against each other.

use std::time::Duration;

use winit::event::WindowEvent;
use winit::window::Window;

use super::Gpu;

pub struct EguiLayer {
    ctx: egui::Context,
    state: egui_winit::State,
    renderer: egui_wgpu::Renderer,
    /// Textures egui no longer needs; freed at the start of the next frame.
    to_free: Vec<egui::TextureId>,
}

/// The result of running the UI for one frame, ready to paint.
///
/// Texture updates are already applied when this exists, so dropping it without painting
/// (a skipped frame) is safe.
pub struct EguiFrame {
    primitives: Vec<egui::ClippedPrimitive>,
    screen: egui_wgpu::ScreenDescriptor,
    /// When egui wants the next repaint (`Duration::ZERO` = immediately, `MAX` = not needed).
    pub repaint_after: Duration,
}

impl EguiFrame {
    /// Physical pixels per egui point in this frame.
    pub fn pixels_per_point(&self) -> f32 {
        self.screen.pixels_per_point
    }
}

impl EguiLayer {
    /// `format` must be the non-sRGB UI format (`WindowSurface::ui_format`).
    pub fn new(gpu: &Gpu, window: &Window, format: wgpu::TextureFormat) -> Self {
        let ctx = egui::Context::default();
        // Always dark (see `ui/theme.rs`), not the system's light / dark choice.
        ctx.set_theme(egui::Theme::Dark);
        let max_texture_side = gpu.device.limits().max_texture_dimension_2d as usize;
        let state = egui_winit::State::new(
            ctx.clone(),
            egui::ViewportId::ROOT,
            window,
            Some(window.scale_factor() as f32),
            window.theme(),
            Some(max_texture_side),
        );
        let renderer =
            egui_wgpu::Renderer::new(&gpu.device, format, egui_wgpu::RendererOptions::default());
        Self {
            ctx,
            state,
            renderer,
            to_free: Vec::new(),
        }
    }

    /// A widget has keyboard focus (then Enter belongs to it, not to the app).
    pub fn has_focused_widget(&self) -> bool {
        self.ctx.memory(|m| m.focused().is_some())
    }

    /// A menu or other popup is open (then Esc closes it and means nothing else).
    pub fn popup_open(&self) -> bool {
        self.ctx.any_popup_open()
    }

    /// Passes a window event to egui. Returns `true` if egui used it (e.g. a click on a
    /// button, or typing into a text field), in which case the app should not handle it
    /// as well.
    pub fn on_window_event(&mut self, window: &Window, event: &WindowEvent) -> bool {
        let response = self.state.on_window_event(window, event);
        if response.repaint {
            window.request_redraw();
        }
        response.consumed
    }

    /// Runs the UI code for one frame and uploads any changed textures (fonts, images).
    pub fn run(
        &mut self,
        gpu: &Gpu,
        window: &Window,
        ui: impl FnMut(&egui::Context),
    ) -> EguiFrame {
        for id in self.to_free.drain(..) {
            self.renderer.free_texture(&id);
        }

        let input = self.state.take_egui_input(window);
        let output = self.ctx.run_pass(input, ui);

        // Apply texture changes right away: egui panics if they are dropped unapplied,
        // which would happen whenever a frame is skipped (minimised, occluded).
        let mut textures_delta = output.textures_delta;
        for (id, deltas) in &textures_delta.set {
            for delta in deltas {
                self.renderer
                    .update_texture(&gpu.device, &gpu.queue, *id, delta);
            }
        }
        self.to_free.extend(textures_delta.free.drain());
        textures_delta.clear();

        self.state
            .handle_platform_output(window, output.platform_output);

        let repaint_after = output
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .map_or(Duration::MAX, |v| v.repaint_delay);
        let size = window.inner_size();
        EguiFrame {
            primitives: self.ctx.tessellate(output.shapes, output.pixels_per_point),
            screen: egui_wgpu::ScreenDescriptor {
                size_in_pixels: [size.width, size.height],
                pixels_per_point: output.pixels_per_point,
            },
            repaint_after,
        }
    }

    /// Paints a frame over whatever is already in `target` (the slide).
    /// `target` must be the non-sRGB UI view of the frame.
    pub fn paint(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        frame: EguiFrame,
    ) {
        // Only paint callbacks produce extra command buffers; we use none, but submit
        // them anyway so adding one later can't silently break.
        let extra = self.renderer.update_buffers(
            &gpu.device,
            &gpu.queue,
            encoder,
            &frame.primitives,
            &frame.screen,
        );
        if !extra.is_empty() {
            gpu.queue.submit(extra);
        }

        {
            let mut pass = encoder
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("egui pass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: target,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            // Keep the slide underneath.
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                })
                .forget_lifetime();
            self.renderer
                .render(&mut pass, &frame.primitives, &frame.screen);
        }
    }
}
