//! Letterboxed slide drawing: textures drawn as large as possible with their aspect ratio
//! kept, each inside its own area of the window (the whole window on the beamer; current
//! and next slide in the presenter view), on a plain background.
//!
//! Each slide is drawn with a full-screen triangle restricted by the viewport to its
//! letterbox rectangle, so no vertex buffer is needed.

use super::Gpu;

/// Colour of the bars around the slide (and of the whole window when there is no slide).
pub const BAR_COLOR: wgpu::Color = wgpu::Color::BLACK;

const SHADER: &str = r"
struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

// One triangle that covers the whole viewport (the letterbox rectangle):
// vertices (-1,-1), (3,-1), (-1,3) → uv (0,1), (2,1), (0,-1).
@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VertexOutput {
    let x = f32((index << 1u) & 2u);
    let y = f32(index & 2u);
    var out: VertexOutput;
    out.position = vec4<f32>(x * 2.0 - 1.0, y * 2.0 - 1.0, 0.0, 1.0);
    out.uv = vec2<f32>(x, 1.0 - y);
    return out;
}

@group(0) @binding(0) var slide_texture: texture_2d<f32>;
@group(0) @binding(1) var slide_sampler: sampler;

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    return textureSample(slide_texture, slide_sampler, in.uv);
}
";

/// The render pipeline for drawing slides. One per swapchain format, shared by windows.
pub struct SlidePass {
    pipeline: wgpu::RenderPipeline,
    bind_group_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
}

/// A slide image on the GPU, ready to draw.
pub struct SlideTexture {
    bind_group: wgpu::BindGroup,
    width: u32,
    height: u32,
    // Kept alive for the bind group.
    _texture: wgpu::Texture,
}

impl SlideTexture {
    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }
}

impl SlidePass {
    pub fn new(gpu: &Gpu, target_format: wgpu::TextureFormat) -> Self {
        let device = &gpu.device;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("slide shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });

        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("slide bind group layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("slide pipeline layout"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("slide pipeline"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        // Linear filtering: exact 1:1 when the page is rendered at the window size,
        // smooth while a re-render after a resize is pending.
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("slide sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        Self {
            pipeline,
            bind_group_layout,
            sampler,
        }
    }

    /// Uploads the `crop` part of an sRGB image of `image_w × image_h` pixels (4 bytes
    /// each) as a texture of the crop's size; the rest of the image isn't copied. `bgra`
    /// selects BGRA byte order (what PDFium renders) instead of RGBA, so no conversion is
    /// needed.
    pub fn upload_crop(
        &self,
        gpu: &Gpu,
        image_w: u32,
        image_h: u32,
        pixels: &[u8],
        crop: PixelRect,
        bgra: bool,
    ) -> SlideTexture {
        assert_eq!(pixels.len(), image_w as usize * image_h as usize * 4, "pixel buffer size");
        assert!(
            crop.width > 0 && crop.height > 0 && crop.x + crop.width <= image_w && crop.y + crop.height <= image_h,
            "crop {crop:?} outside {image_w}x{image_h}"
        );
        let (width, height) = (crop.width, crop.height);
        let size = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        let format = if bgra {
            wgpu::TextureFormat::Bgra8UnormSrgb
        } else {
            wgpu::TextureFormat::Rgba8UnormSrgb
        };
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("slide texture"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        gpu.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            pixels,
            wgpu::TexelCopyBufferLayout {
                offset: (u64::from(crop.y) * u64::from(image_w) + u64::from(crop.x)) * 4,
                bytes_per_row: Some(image_w * 4),
                rows_per_image: Some(height),
            },
            size,
        );

        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("slide bind group"),
            layout: &self.bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        });

        SlideTexture {
            bind_group,
            width,
            height,
            _texture: texture,
        }
    }

    /// Clears `target` to `background` (normally [`BAR_COLOR`]) and draws each slide
    /// letterboxed in its area. With no slides only the background is drawn (also used for
    /// the black and white screen). Areas must lie inside the target.
    pub fn draw(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        background: wgpu::Color,
        slides: &[SlideDraw],
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("slide pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(background),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });

        pass.set_pipeline(&self.pipeline);
        for slide in slides {
            let (texture, area) = (slide.texture, slide.area);
            let Some(rect) =
                letterbox(texture.width as f32, texture.height as f32, area.width, area.height)
            else {
                continue;
            };
            pass.set_viewport(
                (area.x + rect.x) as f32,
                (area.y + rect.y) as f32,
                rect.width as f32,
                rect.height as f32,
                0.0,
                1.0,
            );
            pass.set_bind_group(0, &texture.bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
    }
}

/// One slide to draw: `texture` letterboxed and centred in `area` (physical pixels).
pub struct SlideDraw<'a> {
    pub texture: &'a SlideTexture,
    pub area: PixelRect,
}

/// A rectangle in physical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PixelRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// The largest rectangle with the aspect ratio `content_w : content_h` that fits
/// centred in a `target_w × target_h` area. Edges are rounded to whole pixels so a
/// page rendered at exactly this size maps 1:1 to screen pixels (sharp text).
///
/// Returns `None` if either size is zero.
pub fn letterbox(content_w: f32, content_h: f32, target_w: u32, target_h: u32) -> Option<PixelRect> {
    if content_w <= 0.0 || content_h <= 0.0 || target_w == 0 || target_h == 0 {
        return None;
    }
    let content_aspect = content_w / content_h;
    let target_aspect = target_w as f32 / target_h as f32;

    let (width, height) = if content_aspect > target_aspect {
        // Wider than the target: full width, bars top and bottom.
        let height = (target_w as f32 / content_aspect).round() as u32;
        (target_w, height.clamp(1, target_h))
    } else {
        // Taller (or equal): full height, bars left and right.
        let width = (target_h as f32 * content_aspect).round() as u32;
        (width.clamp(1, target_w), target_h)
    };

    Some(PixelRect {
        x: (target_w - width) / 2,
        y: (target_h - height) / 2,
        width,
        height,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: u32, y: u32, width: u32, height: u32) -> Option<PixelRect> {
        Some(PixelRect {
            x,
            y,
            width,
            height,
        })
    }

    #[test]
    fn same_aspect_fills_target() {
        assert_eq!(letterbox(16.0, 9.0, 1920, 1080), rect(0, 0, 1920, 1080));
    }

    #[test]
    fn wide_slide_in_4_3_window_gets_bars_top_and_bottom() {
        // 1024 / (16/9) = 576 → (768 - 576) / 2 = 96
        assert_eq!(letterbox(16.0, 9.0, 1024, 768), rect(0, 96, 1024, 576));
    }

    #[test]
    fn narrow_slide_in_16_9_window_gets_bars_left_and_right() {
        // 1080 * 4/3 = 1440 → (1920 - 1440) / 2 = 240
        assert_eq!(letterbox(4.0, 3.0, 1920, 1080), rect(240, 0, 1440, 1080));
    }

    #[test]
    fn real_page_size_in_points() {
        // Test deck: 453.5 x 255.1 pt (≈16:9) on a 1280x720 window.
        assert_eq!(letterbox(453.5, 255.1, 1280, 720), rect(0, 0, 1280, 720));
    }

    #[test]
    fn very_thin_windows_never_produce_zero_size() {
        let r = letterbox(16.0, 9.0, 3000, 1).unwrap();
        assert_eq!((r.width, r.height), (2, 1));
        let r = letterbox(16.0, 9.0, 1, 3000).unwrap();
        assert_eq!((r.width, r.height), (1, 1));
        assert!(r.y + r.height <= 3000);
    }

    #[test]
    fn rect_always_fits_inside_target() {
        for (cw, ch) in [(16.0, 9.0), (4.0, 3.0), (1.0, 1.0), (32.0, 9.0), (3.0, 4.0)] {
            for (tw, th) in [(1, 1), (7, 3), (800, 600), (1366, 768), (2560, 1600), (5, 4000)] {
                let r = letterbox(cw, ch, tw, th).unwrap();
                assert!(r.width >= 1 && r.height >= 1);
                assert!(r.x + r.width <= tw, "{cw}:{ch} in {tw}x{th}: {r:?}");
                assert!(r.y + r.height <= th, "{cw}:{ch} in {tw}x{th}: {r:?}");
            }
        }
    }

    #[test]
    fn zero_sizes_give_none() {
        assert_eq!(letterbox(0.0, 9.0, 100, 100), None);
        assert_eq!(letterbox(16.0, 9.0, 0, 100), None);
        assert_eq!(letterbox(16.0, 9.0, 100, 0), None);
    }
}
