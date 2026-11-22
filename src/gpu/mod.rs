//! `wgpu` device, per-window surfaces, texture upload.
//!
//! One [`Gpu`] (instance, adapter, device, queue) is shared by all windows.
//! Each window owns a [`WindowSurface`].

pub mod egui_layer;
pub mod slide_pass;

use std::sync::Arc;

use anyhow::{Context, Result, anyhow};
use winit::dpi::PhysicalSize;
use winit::event_loop::OwnedDisplayHandle;
use winit::window::Window;

/// GPU objects shared by every window.
pub struct Gpu {
    pub instance: wgpu::Instance,
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
}

impl Gpu {
    /// Creates the GPU objects and the surface for the first window.
    ///
    /// The adapter is chosen to be compatible with that window's surface.
    pub fn new(display: OwnedDisplayHandle, window: Arc<Window>) -> Result<(Self, WindowSurface)> {
        let mut last_error = None;
        let mut found = None;
        for backends in preferred_backends() {
            match Self::try_backends(&display, &window, backends) {
                Ok(result) => {
                    found = Some(result);
                    break;
                }
                Err(err) => {
                    log::warn!("No usable adapter with {backends:?}: {err:#}");
                    last_error = Some(err);
                }
            }
        }
        let Some((instance, surface, adapter)) = found else {
            return Err(last_error.unwrap_or_else(|| anyhow!("no graphics backend available")));
        };

        let info = adapter.get_info();
        log::info!(
            "GPU: {} ({:?}, {:?} backend)",
            info.name,
            info.device_type,
            info.backend
        );

        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("lectern device"),
            // Allow textures as large as the adapter supports (4K/5K screens).
            required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
            ..Default::default()
        }))
        .context("could not open the graphics device")?;

        let gpu = Self {
            instance,
            adapter,
            device,
            queue,
        };
        let window_surface = WindowSurface::from_surface(&gpu, window, surface)?;
        Ok((gpu, window_surface))
    }

    fn try_backends(
        display: &OwnedDisplayHandle,
        window: &Arc<Window>,
        backends: wgpu::Backends,
    ) -> Result<(wgpu::Instance, wgpu::Surface<'static>, wgpu::Adapter)> {
        let mut descriptor =
            wgpu::InstanceDescriptor::new_with_display_handle_from_env(Box::new(display.clone()));
        descriptor.backends = backends;
        let instance = wgpu::Instance::new(descriptor);

        let surface = instance
            .create_surface(window.clone())
            .context("could not create a drawing surface for the window")?;

        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::None,
            force_fallback_adapter: false,
            compatible_surface: Some(&surface),
            // Only relevant for untrusted web content; a desktop app wants the real limits.
            apply_limit_buckets: false,
        }))
        .context("no compatible graphics adapter found")?;
        Ok((instance, surface, adapter))
    }
}

/// Graphics backends to try, in order.
///
/// `WGPU_BACKEND` (e.g. `vulkan`, `dx12`, `gl`) overrides the choice. Otherwise Windows uses
/// DirectX 12 first: it avoids third-party Vulkan layers (OBS, overlays, ReShade) that slow
/// down startup and can interfere with fullscreen. Other platforms use wgpu's defaults
/// (Metal on macOS, Vulkan or GL on Linux).
fn preferred_backends() -> Vec<wgpu::Backends> {
    if let Some(from_env) = wgpu::Backends::from_env() {
        return vec![from_env];
    }
    if cfg!(target_os = "windows") {
        vec![wgpu::Backends::DX12, wgpu::Backends::all()]
    } else {
        vec![wgpu::Backends::all()]
    }
}

/// A window together with its swapchain surface.
pub struct WindowSurface {
    // Field order matters: the surface must be dropped before the window.
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    /// False while the window is minimised (zero size): nothing is drawn then.
    visible: bool,
    pub window: Arc<Window>,
}

/// Two views of the same frame: sRGB for slides (exact PDF colours), non-sRGB for egui.
pub struct FrameViews {
    pub slide: wgpu::TextureView,
    pub ui: wgpu::TextureView,
}

/// What happened when trying to draw a frame.
#[derive(Debug, PartialEq, Eq)]
pub enum FrameResult {
    Drawn,
    /// Nothing drawn (minimised, occluded, timeout). Try again on the next redraw.
    Skipped,
}

impl WindowSurface {
    /// Creates a surface for an additional window (used from step 10 on).
    pub fn new(gpu: &Gpu, window: Arc<Window>) -> Result<Self> {
        let surface = gpu
            .instance
            .create_surface(window.clone())
            .context("could not create a drawing surface for the window")?;
        Self::from_surface(gpu, window, surface)
    }

    fn from_surface(gpu: &Gpu, window: Arc<Window>, surface: wgpu::Surface<'static>) -> Result<Self> {
        let size = window.inner_size();
        let mut config = surface
            .get_default_config(&gpu.adapter, size.width.max(1), size.height.max(1))
            .ok_or_else(|| anyhow!("the graphics adapter can't draw to this window"))?;

        // Prefer an sRGB format so slide colours come out exactly as in the PDF.
        let caps = surface.get_capabilities(&gpu.adapter);
        if let Some(format) = caps.formats.iter().copied().find(|f| f.is_srgb()) {
            config.format = format;
        }
        // egui expects a non-sRGB target (it does its own gamma handling), so allow a
        // second, non-sRGB view of the same frame for the UI pass.
        let ui_format = config.format.remove_srgb_suffix();
        if ui_format != config.format {
            config.view_formats = vec![ui_format];
        }
        config.present_mode = wgpu::PresentMode::AutoVsync;
        config.desired_maximum_frame_latency = 2;
        log::info!(
            "Surface: {:?}, {}x{} px, scale factor {}",
            config.format,
            config.width,
            config.height,
            window.scale_factor()
        );

        let mut this = Self {
            surface,
            config,
            visible: false,
            window,
        };
        this.resize(gpu, size);
        Ok(this)
    }

    /// Texture format of the swapchain (needed by render pipelines).
    pub fn format(&self) -> wgpu::TextureFormat {
        self.config.format
    }

    /// Texture format of the view egui paints into (the non-sRGB twin of [`Self::format`]).
    pub fn ui_format(&self) -> wgpu::TextureFormat {
        self.config.format.remove_srgb_suffix()
    }

    /// Size in physical pixels.
    pub fn size(&self) -> PhysicalSize<u32> {
        PhysicalSize::new(self.config.width, self.config.height)
    }

    /// Reconfigures the swapchain for a new window size. A zero size (minimised) pauses drawing.
    pub fn resize(&mut self, gpu: &Gpu, size: PhysicalSize<u32>) {
        if size.width == 0 || size.height == 0 {
            self.visible = false;
            return;
        }
        self.visible = true;
        self.config.width = size.width;
        self.config.height = size.height;
        self.surface.configure(&gpu.device, &self.config);
    }

    /// Acquires the next frame, lets `draw` record into it, and presents it.
    pub fn draw_frame(
        &mut self,
        gpu: &Gpu,
        draw: impl FnOnce(&mut wgpu::CommandEncoder, &FrameViews),
    ) -> FrameResult {
        if !self.visible {
            return FrameResult::Skipped;
        }

        let (frame, suboptimal) = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame) => (frame, false),
            wgpu::CurrentSurfaceTexture::Suboptimal(frame) => (frame, true),
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                return FrameResult::Skipped;
            }
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                // Reconfigure and try again on the next redraw.
                self.surface.configure(&gpu.device, &self.config);
                self.window.request_redraw();
                return FrameResult::Skipped;
            }
            wgpu::CurrentSurfaceTexture::Validation => {
                log::error!("Validation error while acquiring a frame");
                return FrameResult::Skipped;
            }
        };

        let views = FrameViews {
            slide: frame
                .texture
                .create_view(&wgpu::TextureViewDescriptor::default()),
            ui: frame.texture.create_view(&wgpu::TextureViewDescriptor {
                format: Some(self.ui_format()),
                ..Default::default()
            }),
        };
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("frame"),
            });

        draw(&mut encoder, &views);

        gpu.queue.submit([encoder.finish()]);
        self.window.pre_present_notify();
        gpu.queue.present(frame);

        if suboptimal {
            self.surface.configure(&gpu.device, &self.config);
        }
        FrameResult::Drawn
    }
}
