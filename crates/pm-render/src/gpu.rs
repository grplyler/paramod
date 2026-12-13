//! wgpu backend: shadow map, id/depth prepass, SSAO, MSAA colour pass with edges, readback.
use crate::{Backdrop, Camera, RenderOptions, SectionPlane};
use anyhow::{Context, Result, anyhow};
use bytemuck::{Pod, Zeroable};
use pm_core::{
    Material, PartMesh,
    glam::{Mat4, Vec3, camera::rh},
};
use std::panic::{AssertUnwindSafe, catch_unwind};
use wgpu::util::DeviceExt;

const SHADOW_SIZE: u32 = 2048;
const MSAA: u32 = 4;
const COLOR_FMT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
const DEPTH_FMT: wgpu::TextureFormat = wgpu::TextureFormat::Depth24PlusStencil8;

const COMMON: &str = include_str!("common.wgsl");
const SCENE: &str = include_str!("scene.wgsl");
const POST: &str = include_str!("post.wgsl");

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Globals {
    view_proj: [[f32; 4]; 4],
    proj: [[f32; 4]; 4],
    inv_proj: [[f32; 4]; 4],
    light_vp: [[f32; 4]; 4],
    cam_pos: [f32; 4],
    view_dir: [f32; 4],
    key_dir: [f32; 4],
    fill_dir: [f32; 4],
    rim_dir: [f32; 4],
    screen: [f32; 4],
    scene: [f32; 4],
    ground: [f32; 4],
    flags: [f32; 4],
    bg_top: [f32; 4],
    bg_bot: [f32; 4],
    misc: [f32; 4],
    shadow: [f32; 4],
    sec_n: [f32; 4],
    sec_u: [f32; 4],
    sec_v: [f32; 4],
    sec_flags: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct PartU {
    color: [f32; 4],
    params: [f32; 4],
    misc: [f32; 4],
    /// Part bounding sphere: centre xyz, radius (scales the wood grain).
    size: [f32; 4],
    model: [[f32; 4]; 4],
    /// Cap quad extent in section-plane coordinates: u min, u max, v min, v max.
    cap: [f32; 4],
}

impl PartU {
    fn overlay(misc_z: f32) -> Self {
        Self {
            color: [0.0; 4],
            params: [0.0; 4],
            misc: [0.0, 0.0, misc_z, 0.0],
            size: [0.0, 0.0, 0.0, 1.0],
            model: Mat4::IDENTITY.to_cols_array_2d(),
            cap: [0.0; 4],
        }
    }
}

fn part_size(m: &pm_core::Mesh) -> [f32; 4] {
    match m.aabb() {
        Some(b) => {
            let c = [(b.min[0] + b.max[0]) * 0.5, (b.min[1] + b.max[1]) * 0.5, (b.min[2] + b.max[2]) * 0.5];
            let d = [b.max[0] - b.min[0], b.max[1] - b.min[1], b.max[2] - b.min[2]];
            [c[0], c[1], c[2], (0.5 * (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()).max(1e-4)]
        }
        None => [0.0, 0.0, 0.0, 1.0],
    }
}

struct GpuPart {
    part: usize,
    /// Index in the slice given to `set_meshes` (selects the entry of `set_part_transforms`).
    src: usize,
    /// CPU copy for the section outline.
    cpu_pos: Vec<[f32; 3]>,
    cpu_idx: Vec<u32>,
    lo: Vec3,
    hi: Vec3,
    vbuf: wgpu::Buffer,
    ibuf: wgpu::Buffer,
    index_count: u32,
    ebuf: Option<wgpu::Buffer>,
    edge_count: u32,
    ubuf: wgpu::Buffer,
    bg: wgpu::BindGroup,
    color: [f32; 4],
    params: [f32; 4],
    size: [f32; 4],
    translucent: bool,
}

struct Targets {
    w: u32,
    h: u32,
    msaa_color: wgpu::TextureView,
    msaa_depth: wgpu::TextureView,
    resolve: wgpu::Texture,
    resolve_view: wgpu::TextureView,
    pre_depth: wgpu::TextureView,
    id_tex: wgpu::Texture,
    id_view: wgpu::TextureView,
    ao_raw_view: wgpu::TextureView,
    ao_view: wgpu::TextureView,
    bg_main: wgpu::BindGroup,
    bg_ssao: wgpu::BindGroup,
    bg_blur: wgpu::BindGroup,
    readback: wgpu::Buffer,
    padded_bpr: u32,
}

pub struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    bgl_main: wgpu::BindGroupLayout,
    bgl_post_ao: wgpu::BindGroupLayout,
    bgl_post_blur: wgpu::BindGroupLayout,
    bgl_part: wgpu::BindGroupLayout,
    p_shadow: wgpu::RenderPipeline,
    p_mark_shadow: wgpu::RenderPipeline,
    p_cap_shadow: wgpu::RenderPipeline,
    p_mark_pre: wgpu::RenderPipeline,
    p_cap_pre: wgpu::RenderPipeline,
    p_mark_col: wgpu::RenderPipeline,
    p_cap_col: wgpu::RenderPipeline,
    p_pre_mesh: wgpu::RenderPipeline,
    p_pre_ground: wgpu::RenderPipeline,
    p_bg: wgpu::RenderPipeline,
    p_ground: wgpu::RenderPipeline,
    p_mesh: wgpu::RenderPipeline,
    p_glass: wgpu::RenderPipeline,
    p_edge: wgpu::RenderPipeline,
    p_ssao: wgpu::RenderPipeline,
    p_blur: wgpu::RenderPipeline,
    globals_buf: wgpu::Buffer,
    globals_bg: wgpu::BindGroup,
    light_buf: wgpu::Buffer,
    light_bg: wgpu::BindGroup,
    ground_buf: wgpu::Buffer,
    ground_bg: wgpu::BindGroup,
    shadow_att: wgpu::TextureView,
    shadow_view: wgpu::TextureView,
    shadow_samp: wgpu::Sampler,
    lin_samp: wgpu::Sampler,
    outline_buf: wgpu::Buffer,
    outline_bg: wgpu::BindGroup,
    outline_count: u32,
    outline_key: Option<(SectionPlane, u64)>,
    /// Bumped whenever geometry or part transforms change (invalidates the section outline).
    geom_version: u64,
    transforms: Vec<Mat4>,
    parts: Vec<GpuPart>,
    bounds: (Vec3, Vec3),
    targets: Option<Targets>,
    has_frame: bool,
}

fn srgb_to_linear(c: [f32; 3], a: f32) -> [f32; 4] {
    let f = |v: f32| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
    [f(c[0]), f(c[1]), f(c[2]), a]
}

fn v4(v: Vec3, w: f32) -> [f32; 4] {
    [v.x, v.y, v.z, w]
}

fn material_params(m: Material) -> [f32; 4] {
    match m {
        Material::Plastic => [0.38, 0.0, 1.0, 0.0],
        Material::Matte => [0.90, 0.0, 0.3, 1.0],
        Material::Metal => [0.30, 1.0, 1.0, 2.0],
        Material::Glass => [0.05, 0.0, 1.6, 3.0],
        Material::Wood => [0.55, 0.0, 0.6, 4.0],
    }
}

impl Gpu {
    pub fn new() -> Result<Self> {
        catch_unwind(AssertUnwindSafe(Self::new_inner)).unwrap_or_else(|_| Err(anyhow!("wgpu panicked during setup")))
    }

    fn new_inner() -> Result<Self> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .or_else(|_| {
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                force_fallback_adapter: true,
                ..Default::default()
            }))
        })
        .map_err(|e| anyhow!("no GPU adapter (including software fallback): {e}"))?;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("pm-render"),
            required_limits: adapter.limits(),
            ..Default::default()
        }))
        .context("request_device")?;

        let shader = |name: &str, body: &str| {
            device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(name),
                source: wgpu::ShaderSource::Wgsl(format!("{COMMON}\n{body}").into()),
            })
        };
        let m_scene = shader("scene", SCENE);
        let m_post = shader("post", POST);

        let uni = |binding: u32, vis: wgpu::ShaderStages| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: vis,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let tex = |binding: u32, sample_type: wgpu::TextureSampleType| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type,
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let samp = |binding: u32, ty: wgpu::SamplerBindingType| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(ty),
            count: None,
        };
        let both = wgpu::ShaderStages::VERTEX_FRAGMENT;
        let bgl = |label: &str, entries: &[wgpu::BindGroupLayoutEntry]| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some(label), entries })
        };
        let bgl_globals = bgl("globals", &[uni(0, both)]);
        let bgl_part = bgl("part", &[uni(0, both)]);
        let bgl_main = bgl(
            "main-tex",
            &[
                tex(0, wgpu::TextureSampleType::Depth),
                samp(1, wgpu::SamplerBindingType::Comparison),
                tex(2, wgpu::TextureSampleType::Float { filterable: true }),
                samp(3, wgpu::SamplerBindingType::Filtering),
            ],
        );
        let bgl_post_ao = bgl("post-ao", &[tex(0, wgpu::TextureSampleType::Depth)]);
        let bgl_post_blur = bgl(
            "post-blur",
            &[tex(0, wgpu::TextureSampleType::Depth), tex(1, wgpu::TextureSampleType::Float { filterable: true })],
        );

        let layout = |label: &str, groups: &[&wgpu::BindGroupLayout]| {
            let groups: Vec<Option<&wgpu::BindGroupLayout>> = groups.iter().map(|g| Some(*g)).collect();
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: &groups,
                immediate_size: 0,
            })
        };
        let l_gp = layout("l-gp", &[&bgl_globals, &bgl_part]);
        let l_gpm = layout("l-gpm", &[&bgl_globals, &bgl_part, &bgl_main]);
        let l_ssao = layout("l-ssao", &[&bgl_globals, &bgl_post_ao]);
        let l_blur = layout("l-blur", &[&bgl_globals, &bgl_post_blur]);

        let mesh_attrs = [
            wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x3, offset: 0, shader_location: 0 },
            wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x3, offset: 12, shader_location: 1 },
        ];
        let mesh_layout = wgpu::VertexBufferLayout {
            array_stride: 24,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &mesh_attrs,
        };
        let edge_attrs = [
            wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x3, offset: 0, shader_location: 0 },
            wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x3, offset: 12, shader_location: 1 },
        ];
        let edge_layout = wgpu::VertexBufferLayout {
            array_stride: 24,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &edge_attrs,
        };

        let depth_state = |write: bool, compare: wgpu::CompareFunction, bias: wgpu::DepthBiasState| {
            Some(wgpu::DepthStencilState {
                format: DEPTH_FMT,
                depth_write_enabled: Some(write),
                depth_compare: Some(compare),
                stencil: wgpu::StencilState::default(),
                bias,
            })
        };
        let no_bias = wgpu::DepthBiasState::default();
        let ms = wgpu::MultisampleState { count: MSAA, mask: !0, alpha_to_coverage_enabled: false };
        let ms1 = wgpu::MultisampleState::default();
        let tri = wgpu::PrimitiveState::default();

        let blend_alpha = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::SrcAlpha,
                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                operation: wgpu::BlendOperation::Add,
            },
        };
        // Premultiplied "over": the shaders emit premultiplied colour for glass and the transparent ground.
        let blend_pre = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                operation: wgpu::BlendOperation::Add,
            },
        };
        let color_target = |blend: Option<wgpu::BlendState>| {
            Some(wgpu::ColorTargetState { format: COLOR_FMT, blend, write_mask: wgpu::ColorWrites::ALL })
        };

        let shadow_bias = wgpu::DepthBiasState { constant: 2, slope_scale: 2.5, clamp: 0.0 };
        let p_shadow = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("shadow"),
            layout: Some(&l_gp),
            vertex: wgpu::VertexState {
                module: &m_scene,
                entry_point: Some("vs_mesh"),
                compilation_options: Default::default(),
                buffers: &[Some(mesh_layout.clone())],
            },
            primitive: tri,
            depth_stencil: depth_state(true, wgpu::CompareFunction::Less, shadow_bias),
            multisample: ms1,
            fragment: Some(wgpu::FragmentState {
                module: &m_scene,
                entry_point: Some("fs_clip"),
                compilation_options: Default::default(),
                targets: &[],
            }),
            multiview_mask: None,
            cache: None,
        });
        // Section caps by per-part stencil counting: the marking draw counts front/back faces of
        // the clipped part (no depth test, no colour); the cap quad then fills where the count is
        // non-zero and resets the stencil to zero for the next part.
        let mark_face = |op| wgpu::StencilFaceState {
            compare: wgpu::CompareFunction::Always,
            fail_op: wgpu::StencilOperation::Keep,
            depth_fail_op: wgpu::StencilOperation::Keep,
            pass_op: op,
        };
        let cap_face = wgpu::StencilFaceState {
            compare: wgpu::CompareFunction::NotEqual,
            fail_op: wgpu::StencilOperation::Keep,
            depth_fail_op: wgpu::StencilOperation::Zero,
            pass_op: wgpu::StencilOperation::Zero,
        };
        let mark_ds = |bias: wgpu::DepthBiasState| {
            Some(wgpu::DepthStencilState {
                format: DEPTH_FMT,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: wgpu::StencilState {
                    front: mark_face(wgpu::StencilOperation::DecrementWrap),
                    back: mark_face(wgpu::StencilOperation::IncrementWrap),
                    read_mask: 0xff,
                    write_mask: 0xff,
                },
                bias,
            })
        };
        let cap_ds = |compare: wgpu::CompareFunction, bias: wgpu::DepthBiasState| {
            Some(wgpu::DepthStencilState {
                format: DEPTH_FMT,
                depth_write_enabled: Some(true),
                depth_compare: Some(compare),
                stencil: wgpu::StencilState { front: cap_face, back: cap_face, read_mask: 0xff, write_mask: 0xff },
                bias,
            })
        };
        let no_write = |format| Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::empty() });
        let cap_pipes = |label: &str,
                         layout: &wgpu::PipelineLayout,
                         ms: wgpu::MultisampleState,
                         compare: wgpu::CompareFunction,
                         bias: wgpu::DepthBiasState,
                         mark_fs: &str,
                         cap_fs: &str,
                         mark_target: Option<wgpu::ColorTargetState>,
                         cap_target: Option<wgpu::ColorTargetState>| {
            let mark_targets: Vec<Option<wgpu::ColorTargetState>> = mark_target.into_iter().map(Some).collect();
            let cap_targets: Vec<Option<wgpu::ColorTargetState>> = cap_target.into_iter().map(Some).collect();
            let mark = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(&format!("mark-{label}")),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module: &m_scene,
                    entry_point: Some("vs_mesh"),
                    compilation_options: Default::default(),
                    buffers: &[Some(mesh_layout.clone())],
                },
                primitive: tri,
                depth_stencil: mark_ds(bias),
                multisample: ms,
                fragment: Some(wgpu::FragmentState {
                    module: &m_scene,
                    entry_point: Some(mark_fs),
                    compilation_options: Default::default(),
                    targets: &mark_targets,
                }),
                multiview_mask: None,
                cache: None,
            });
            let cap = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(&format!("cap-{label}")),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module: &m_scene,
                    entry_point: Some("vs_cap"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: tri,
                depth_stencil: cap_ds(compare, bias),
                multisample: ms,
                fragment: Some(wgpu::FragmentState {
                    module: &m_scene,
                    entry_point: Some(cap_fs),
                    compilation_options: Default::default(),
                    targets: &cap_targets,
                }),
                multiview_mask: None,
                cache: None,
            });
            (mark, cap)
        };
        let (p_mark_shadow, p_cap_shadow) = cap_pipes(
            "shadow", &l_gp, ms1, wgpu::CompareFunction::Less, shadow_bias, "fs_clip", "fs_cap_shadow", None, None,
        );
        let (p_mark_pre, p_cap_pre) = cap_pipes(
            "pre",
            &l_gp,
            ms1,
            wgpu::CompareFunction::Less,
            no_bias,
            "fs_clip_id",
            "fs_cap_pre",
            no_write(wgpu::TextureFormat::R32Uint),
            Some(wgpu::ColorTargetState { format: wgpu::TextureFormat::R32Uint, blend: None, write_mask: wgpu::ColorWrites::ALL }),
        );
        let (p_mark_col, p_cap_col) = cap_pipes(
            "col",
            &l_gpm,
            ms,
            wgpu::CompareFunction::LessEqual,
            no_bias,
            "fs_clip_col",
            "fs_cap",
            no_write(COLOR_FMT),
            Some(wgpu::ColorTargetState { format: COLOR_FMT, blend: None, write_mask: wgpu::ColorWrites::ALL }),
        );
        let id_target = Some(wgpu::ColorTargetState {
            format: wgpu::TextureFormat::R32Uint,
            blend: None,
            write_mask: wgpu::ColorWrites::ALL,
        });
        let p_pre_mesh = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("pre-mesh"),
            layout: Some(&l_gp),
            vertex: wgpu::VertexState {
                module: &m_scene,
                entry_point: Some("vs_mesh"),
                compilation_options: Default::default(),
                buffers: &[Some(mesh_layout.clone())],
            },
            primitive: tri,
            depth_stencil: depth_state(true, wgpu::CompareFunction::Less, no_bias),
            multisample: ms1,
            fragment: Some(wgpu::FragmentState {
                module: &m_scene,
                entry_point: Some("fs_pre"),
                compilation_options: Default::default(),
                targets: &[id_target.clone()],
            }),
            multiview_mask: None,
            cache: None,
        });
        let p_pre_ground = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("pre-ground"),
            layout: Some(&l_gp),
            vertex: wgpu::VertexState {
                module: &m_scene,
                entry_point: Some("vs_ground"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: tri,
            depth_stencil: depth_state(true, wgpu::CompareFunction::Less, no_bias),
            multisample: ms1,
            fragment: Some(wgpu::FragmentState {
                module: &m_scene,
                entry_point: Some("fs_pre"),
                compilation_options: Default::default(),
                targets: &[id_target],
            }),
            multiview_mask: None,
            cache: None,
        });
        fn full_vs(m: &wgpu::ShaderModule) -> wgpu::VertexState<'_> {
            wgpu::VertexState { module: m, entry_point: Some("vs_full"), compilation_options: Default::default(), buffers: &[] }
        }
        let p_bg = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("bg"),
            layout: Some(&l_gp),
            vertex: full_vs(&m_scene),
            primitive: tri,
            depth_stencil: depth_state(false, wgpu::CompareFunction::Always, no_bias),
            multisample: ms,
            fragment: Some(wgpu::FragmentState {
                module: &m_scene,
                entry_point: Some("fs_bg"),
                compilation_options: Default::default(),
                targets: &[color_target(None)],
            }),
            multiview_mask: None,
            cache: None,
        });
        let p_ground = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("ground"),
            layout: Some(&l_gpm),
            vertex: wgpu::VertexState {
                module: &m_scene,
                entry_point: Some("vs_ground"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: tri,
            depth_stencil: depth_state(false, wgpu::CompareFunction::LessEqual, no_bias),
            multisample: ms,
            fragment: Some(wgpu::FragmentState {
                module: &m_scene,
                entry_point: Some("fs_ground"),
                compilation_options: Default::default(),
                targets: &[color_target(Some(blend_pre))],
            }),
            multiview_mask: None,
            cache: None,
        });
        let mesh_pipeline = |label: &str, blend: Option<wgpu::BlendState>, write: bool| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&l_gpm),
                vertex: wgpu::VertexState {
                    module: &m_scene,
                    entry_point: Some("vs_mesh"),
                    compilation_options: Default::default(),
                    buffers: &[Some(mesh_layout.clone())],
                },
                primitive: tri,
                depth_stencil: depth_state(write, wgpu::CompareFunction::LessEqual, no_bias),
                multisample: ms,
                fragment: Some(wgpu::FragmentState {
                    module: &m_scene,
                    entry_point: Some("fs_mesh"),
                    compilation_options: Default::default(),
                    targets: &[color_target(blend)],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let p_mesh = mesh_pipeline("mesh", None, true);
        let p_glass = mesh_pipeline("glass", Some(blend_pre), false);
        let _ = blend_alpha;
        let p_edge = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("edges"),
            layout: Some(&l_gp),
            vertex: wgpu::VertexState {
                module: &m_scene,
                entry_point: Some("vs_edge"),
                compilation_options: Default::default(),
                buffers: &[Some(edge_layout)],
            },
            primitive: tri,
            depth_stencil: depth_state(false, wgpu::CompareFunction::LessEqual, no_bias),
            multisample: ms,
            fragment: Some(wgpu::FragmentState {
                module: &m_scene,
                entry_point: Some("fs_edge"),
                compilation_options: Default::default(),
                targets: &[color_target(None)],
            }),
            multiview_mask: None,
            cache: None,
        });
        let r8 = Some(wgpu::ColorTargetState {
            format: wgpu::TextureFormat::R8Unorm,
            blend: None,
            write_mask: wgpu::ColorWrites::ALL,
        });
        let post_pipeline = |label: &str, layout: &wgpu::PipelineLayout, fs: &str| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(layout),
                vertex: full_vs(&m_post),
                primitive: tri,
                depth_stencil: None,
                multisample: ms1,
                fragment: Some(wgpu::FragmentState {
                    module: &m_post,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &[r8.clone()],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let p_ssao = post_pipeline("ssao", &l_ssao, "fs_ssao");
        let p_blur = post_pipeline("blur", &l_blur, "fs_blur");

        let zero_globals = Globals::zeroed();
        let mk_globals = |label: &str| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents: bytemuck::bytes_of(&zero_globals),
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            })
        };
        let globals_buf = mk_globals("globals");
        let light_buf = mk_globals("light-globals");
        let g_bg = |buf: &wgpu::Buffer| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("globals"),
                layout: &bgl_globals,
                entries: &[wgpu::BindGroupEntry { binding: 0, resource: buf.as_entire_binding() }],
            })
        };
        let globals_bg = g_bg(&globals_buf);
        let light_bg = g_bg(&light_buf);
        let ground_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("ground-part"),
            contents: bytemuck::bytes_of(&PartU::overlay(1.0)),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let ground_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ground-part"),
            layout: &bgl_part,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: ground_buf.as_entire_binding() }],
        });

        let outline_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("section-outline"),
            size: 24,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let outline_ubuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("outline-part"),
            contents: bytemuck::bytes_of(&PartU::overlay(1.0)),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let outline_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("outline-part"),
            layout: &bgl_part,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: outline_ubuf.as_entire_binding() }],
        });

        let shadow_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("shadow"),
            size: wgpu::Extent3d { width: SHADOW_SIZE, height: SHADOW_SIZE, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FMT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let shadow_att = shadow_tex.create_view(&Default::default());
        let shadow_view = shadow_tex.create_view(&wgpu::TextureViewDescriptor {
            aspect: wgpu::TextureAspect::DepthOnly,
            ..Default::default()
        });
        let shadow_samp = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("shadow-samp"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            compare: Some(wgpu::CompareFunction::LessEqual),
            ..Default::default()
        });
        let lin_samp = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("lin-samp"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        Ok(Self {
            device,
            queue,
            bgl_main,
            bgl_post_ao,
            bgl_post_blur,
            bgl_part,
            p_shadow,
            p_mark_shadow,
            p_cap_shadow,
            p_mark_pre,
            p_cap_pre,
            p_mark_col,
            p_cap_col,
            p_pre_mesh,
            p_pre_ground,
            p_bg,
            p_ground,
            p_mesh,
            p_glass,
            p_edge,
            p_ssao,
            p_blur,
            globals_buf,
            globals_bg,
            light_buf,
            light_bg,
            ground_buf,
            ground_bg,
            shadow_att,
            shadow_view,
            shadow_samp,
            lin_samp,
            outline_buf,
            outline_bg,
            outline_count: 0,
            outline_key: None,
            geom_version: 0,
            transforms: Vec::new(),
            parts: Vec::new(),
            bounds: (Vec3::splat(-1.0), Vec3::splat(1.0)),
            targets: None,
            has_frame: false,
        })
    }

    pub fn set_meshes(&mut self, meshes: &[PartMesh]) {
        let r = catch_unwind(AssertUnwindSafe(|| self.set_meshes_inner(meshes)));
        if r.is_err() {
            eprintln!("pm-render: panic while uploading meshes");
            self.parts.clear();
        }
    }

    fn set_meshes_inner(&mut self, meshes: &[PartMesh]) {
        self.parts.clear();
        self.has_frame = false;
        self.geom_version += 1;
        let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        for (src, pm) in meshes.iter().enumerate() {
            let m = &pm.mesh;
            let n = m.positions.len();
            if n == 0 || m.indices.len() < 3 {
                continue;
            }
            let mut indices: Vec<u32> = Vec::with_capacity(m.indices.len());
            for t in m.indices.chunks_exact(3) {
                if t.iter().all(|&i| (i as usize) < n) {
                    indices.extend_from_slice(t);
                }
            }
            if indices.is_empty() {
                continue;
            }
            let normals = if m.normals.len() == n { m.normals.clone() } else { smooth_normals(&m.positions, &indices) };
            let mut verts: Vec<f32> = Vec::with_capacity(n * 6);
            let (mut plo, mut phi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
            for (p, nrm) in m.positions.iter().zip(&normals) {
                verts.extend_from_slice(p);
                verts.extend_from_slice(nrm);
                plo = plo.min(Vec3::from(*p));
                phi = phi.max(Vec3::from(*p));
            }
            lo = lo.min(plo);
            hi = hi.max(phi);
            let edges: Vec<f32> = m.edges.iter().flat_map(|e| [e[0][0], e[0][1], e[0][2], e[1][0], e[1][1], e[1][2]]).collect();
            let vbuf = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(&pm.name),
                contents: bytemuck::cast_slice(&verts),
                usage: wgpu::BufferUsages::VERTEX,
            });
            let ibuf = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(&pm.name),
                contents: bytemuck::cast_slice(&indices),
                usage: wgpu::BufferUsages::INDEX,
            });
            let ebuf = (!edges.is_empty()).then(|| {
                self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some(&pm.name),
                    contents: bytemuck::cast_slice(&edges),
                    usage: wgpu::BufferUsages::VERTEX,
                })
            });
            let ubuf = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(&pm.name),
                size: std::mem::size_of::<PartU>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(&pm.name),
                layout: &self.bgl_part,
                entries: &[wgpu::BindGroupEntry { binding: 0, resource: ubuf.as_entire_binding() }],
            });
            self.parts.push(GpuPart {
                part: pm.part,
                src,
                cpu_pos: m.positions.clone(),
                cpu_idx: indices.clone(),
                lo: plo,
                hi: phi,
                vbuf,
                ibuf,
                index_count: indices.len() as u32,
                ebuf,
                edge_count: (edges.len() / 6) as u32,
                ubuf,
                bg,
                color: pm.color,
                params: material_params(pm.material),
                size: part_size(&pm.mesh),
                translucent: pm.material == Material::Glass || pm.color[3] < 0.98,
            });
        }
        self.bounds = if lo.x <= hi.x { (lo, hi) } else { (Vec3::splat(-1.0), Vec3::splat(1.0)) };
    }

    pub fn set_part_transforms(&mut self, transforms: &[Mat4]) {
        self.transforms.clear();
        self.transforms.extend(transforms.iter().copied().map(|m| if m.is_finite() { m } else { Mat4::IDENTITY }));
        self.geom_version += 1;
    }

    fn model_of(&self, p: &GpuPart) -> Mat4 {
        self.transforms.get(p.src).copied().unwrap_or(Mat4::IDENTITY)
    }

    /// Rebuild the cut outline (plane x mesh segments) when the plane, geometry or transforms changed.
    fn update_outline(&mut self, sec: Option<SectionPlane>, n: Vec3) {
        let Some(sec) = sec else {
            self.outline_count = 0;
            self.outline_key = None;
            return;
        };
        if self.outline_key == Some((sec, self.geom_version)) {
            return;
        }
        self.outline_key = Some((sec, self.geom_version));
        let mut segs: Vec<f32> = Vec::new();
        let mut dist: Vec<f32> = Vec::new();
        let mut world: Vec<Vec3> = Vec::new();
        for p in &self.parts {
            let m = self.model_of(p);
            world.clear();
            dist.clear();
            world.extend(p.cpu_pos.iter().map(|q| m.transform_point3(Vec3::from(*q))));
            dist.extend(world.iter().map(|w| w.dot(n) - sec.offset));
            let (mut dmin, mut dmax) = (f32::MAX, f32::MIN);
            for &d in &dist {
                dmin = dmin.min(d);
                dmax = dmax.max(d);
            }
            if dmin > 0.0 || dmax <= 0.0 {
                continue;
            }
            for t in p.cpu_idx.chunks_exact(3) {
                let d = [dist[t[0] as usize], dist[t[1] as usize], dist[t[2] as usize]];
                let inside = [d[0] <= 0.0, d[1] <= 0.0, d[2] <= 0.0];
                if inside[0] == inside[1] && inside[1] == inside[2] {
                    continue;
                }
                let mut pts = [Vec3::ZERO; 2];
                let mut k = 0;
                for (a, b) in [(0usize, 1usize), (1, 2), (2, 0)] {
                    if inside[a] != inside[b] && k < 2 {
                        let (wa, wb) = (world[t[a] as usize], world[t[b] as usize]);
                        let f = d[a] / (d[a] - d[b]);
                        pts[k] = wa + (wb - wa) * f;
                        k += 1;
                    }
                }
                if k == 2 && (pts[0] - pts[1]).length_squared() > 0.0 {
                    segs.extend_from_slice(&pts[0].to_array());
                    segs.extend_from_slice(&pts[1].to_array());
                }
            }
        }
        self.outline_count = (segs.len() / 6) as u32;
        if self.outline_count > 0 {
            self.outline_buf = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("section-outline"),
                contents: bytemuck::cast_slice(&segs),
                usage: wgpu::BufferUsages::VERTEX,
            });
        }
    }

    fn ensure_targets(&mut self, w: u32, h: u32) {
        if self.targets.as_ref().is_some_and(|t| t.w == w && t.h == h) {
            return;
        }
        let d = &self.device;
        let size = wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 };
        let mk = |label: &str, format, usage, samples| {
            d.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size,
                mip_level_count: 1,
                sample_count: samples,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            texture_binding_view_dimension: None,
            })
        };
        let ra = wgpu::TextureUsages::RENDER_ATTACHMENT;
        let tb = wgpu::TextureUsages::TEXTURE_BINDING;
        let cs = wgpu::TextureUsages::COPY_SRC;
        let msaa_color = mk("msaa-color", COLOR_FMT, ra, MSAA).create_view(&Default::default());
        let msaa_depth = mk("msaa-depth", DEPTH_FMT, ra, MSAA).create_view(&Default::default());
        let resolve = mk("resolve", COLOR_FMT, ra | cs, 1);
        let resolve_view = resolve.create_view(&Default::default());
        let pre_depth_tex = mk("pre-depth", DEPTH_FMT, ra | tb, 1);
        let pre_depth = pre_depth_tex.create_view(&Default::default());
        let pre_depth_sample = pre_depth_tex.create_view(&wgpu::TextureViewDescriptor {
            aspect: wgpu::TextureAspect::DepthOnly,
            ..Default::default()
        });
        let id_tex = mk("ids", wgpu::TextureFormat::R32Uint, ra | cs, 1);
        let id_view = id_tex.create_view(&Default::default());
        let ao_raw_view = mk("ao-raw", wgpu::TextureFormat::R8Unorm, ra | tb, 1).create_view(&Default::default());
        let ao_view = mk("ao", wgpu::TextureFormat::R8Unorm, ra | tb, 1).create_view(&Default::default());
        let bg_main = d.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("main-tex"),
            layout: &self.bgl_main,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&self.shadow_view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.shadow_samp) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&ao_view) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&self.lin_samp) },
            ],
        });
        let bg_ssao = d.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ssao"),
            layout: &self.bgl_post_ao,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&pre_depth_sample) }],
        });
        let bg_blur = d.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("blur"),
            layout: &self.bgl_post_blur,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&pre_depth_sample) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&ao_raw_view) },
            ],
        });
        let padded_bpr = (w * 4).div_ceil(256) * 256;
        let readback = d.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: (padded_bpr * h) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        self.targets = Some(Targets {
            w,
            h,
            msaa_color,
            msaa_depth,
            resolve,
            resolve_view,
            pre_depth,
            id_tex,
            id_view,
            ao_raw_view,
            ao_view,
            bg_main,
            bg_ssao,
            bg_blur,
            readback,
            padded_bpr,
        });
    }

    pub fn render(&mut self, camera: &Camera, opts: &RenderOptions, w: u32, h: u32) -> Result<Vec<u8>> {
        catch_unwind(AssertUnwindSafe(|| self.render_inner(camera, opts, w, h)))
            .unwrap_or_else(|_| Err(anyhow!("wgpu panicked while rendering")))
    }

    fn render_inner(&mut self, cam: &Camera, opts: &RenderOptions, w: u32, h: u32) -> Result<Vec<u8>> {
        self.ensure_targets(w, h);
        let (static_lo, _) = self.bounds;
        // Section plane (unit normal) and in-plane axes.
        let sec = opts.section.filter(|s| s.normal.is_finite() && s.offset.is_finite() && s.normal.length_squared() > 1e-12);
        let sec = sec.map(|s| SectionPlane { normal: s.normal.normalize(), ..s });
        let sn = sec.map_or(Vec3::Z, |s| s.normal);
        let helper = if sn.z.abs() < 0.9 { Vec3::Z } else { Vec3::X };
        let su = helper.cross(sn).normalize();
        let sv = sn.cross(su);
        let sec_off = sec.map_or(0.0, |s| s.offset);
        // Bounds including part transforms (camera planes, shadow frustum); ground stays put.
        let (mut lo, mut hi) = self.bounds;
        // Per part: model matrix, cap rectangle (None when the plane misses the part).
        let mut models: Vec<Mat4> = Vec::with_capacity(self.parts.len());
        let mut caps: Vec<Option<[f32; 4]>> = Vec::with_capacity(self.parts.len());
        for p in &self.parts {
            let m = self.model_of(p);
            models.push(m);
            let (mut wlo, mut whi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
            let (mut dlo, mut dhi) = (f32::MAX, f32::MIN);
            let (mut ulo, mut uhi, mut vlo, mut vhi) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
            for i in 0..8 {
                let c = Vec3::new(
                    if i & 1 == 0 { p.lo.x } else { p.hi.x },
                    if i & 2 == 0 { p.lo.y } else { p.hi.y },
                    if i & 4 == 0 { p.lo.z } else { p.hi.z },
                );
                let wp = m.transform_point3(c);
                wlo = wlo.min(wp);
                whi = whi.max(wp);
                let d = wp.dot(sn) - sec_off;
                dlo = dlo.min(d);
                dhi = dhi.max(d);
                let (u, v) = (wp.dot(su), wp.dot(sv));
                ulo = ulo.min(u);
                uhi = uhi.max(u);
                vlo = vlo.min(v);
                vhi = vhi.max(v);
            }
            lo = lo.min(wlo);
            hi = hi.max(whi);
            let pad = 0.01 * (uhi - ulo).max(vhi - vlo) + 1e-4;
            caps.push((sec.is_some() && dlo <= 0.0 && dhi > 0.0).then_some([ulo - pad, uhi + pad, vlo - pad, vhi + pad]));
        }
        self.update_outline(sec, sn);
        let center = (lo + hi) * 0.5;
        let radius = ((hi - lo).length() * 0.5).max(1e-4);
        let eye = cam.position();
        let dc = (eye - center).length().max(1e-6);
        let (near, far) = if cam.ortho {
            (dc - 8.0 * radius, dc + 8.0 * radius)
        } else {
            ((dc - 1.3 * radius).max(dc * 0.01).max(radius * 1e-3), dc + 8.0 * radius)
        };
        let aspect = w as f32 / h as f32;
        let view = cam.view_matrix();
        let proj = cam.proj_matrix(aspect, near, far);
        let view_proj = proj * view;
        let (right, up, fwd) = cam.basis();
        let fwd_h = Vec3::new(fwd.x, fwd.y, 0.0).normalize_or_zero();
        let right_h = Vec3::new(right.x, right.y, 0.0).normalize_or_zero();
        let key = (-right_h * 0.55 - fwd_h * 0.5 + Vec3::Z * 0.85).normalize();
        let fill = (right_h * 0.8 - fwd_h * 0.4 + Vec3::Z * 0.25).normalize();
        let rim = (right_h * 0.2 + fwd_h * 0.9 + Vec3::Z * 0.5).normalize();
        let _ = up;

        let s = 1.8 * radius;
        let light_eye = center + key * (4.0 * radius);
        let light_up = if key.z.abs() > 0.99 { Vec3::Y } else { Vec3::Z };
        let light_vp = rh::proj::directx::orthographic(-s, s, -s, s, 1.5 * radius, 7.0 * radius)
            * rh::view::look_at_mat4(light_eye, center, light_up);

        let ground_z = static_lo.z - 0.0015 * radius;
        let show_ground = opts.grid && eye.z > ground_z + 1e-4 * radius || (opts.shadows && eye.z > ground_z);
        let show_ground = show_ground && !self.parts.is_empty();
        let spacing = 10f32.powf((radius / 3.0).log10().floor());
        let (bg_top, bg_bot, light_theme) = match opts.backdrop {
            Backdrop::Dark => (srgb_to_linear([0.17, 0.185, 0.215], 1.0), srgb_to_linear([0.085, 0.09, 0.105], 1.0), 0.0),
            Backdrop::Light => (srgb_to_linear([0.95, 0.955, 0.97], 1.0), srgb_to_linear([0.78, 0.80, 0.84], 1.0), 1.0),
            Backdrop::Transparent => ([0.0; 4], [0.0; 4], 0.0),
        };
        let transparent = opts.backdrop == Backdrop::Transparent;
        let edge_bias = if cam.ortho { 0.002 * dc / (far - near) } else { 0.002 * near / dc };
        let edge_px = 1.4 * (h as f32 / 800.0).clamp(1.0, 3.0);
        let globals = Globals {
            view_proj: view_proj.to_cols_array_2d(),
            proj: proj.to_cols_array_2d(),
            inv_proj: proj.inverse().to_cols_array_2d(),
            light_vp: light_vp.to_cols_array_2d(),
            cam_pos: v4(eye, if cam.ortho { 1.0 } else { 0.0 }),
            view_dir: v4(-fwd, 0.0),
            key_dir: v4(key, 0.0),
            fill_dir: v4(fill, 0.0),
            rim_dir: v4(rim, 0.0),
            screen: [w as f32, h as f32, 1.0 / w as f32, 1.0 / h as f32],
            scene: v4(center, radius),
            ground: [ground_z, 5.5 * radius, spacing, if opts.grid { 1.0 } else { 0.0 }],
            flags: [
                opts.shadows as u8 as f32,
                opts.ao as u8 as f32,
                opts.edges as u8 as f32,
                transparent as u8 as f32,
            ],
            bg_top,
            bg_bot,
            misc: [edge_px, edge_bias, 0.14 * radius, 2.0 * s / SHADOW_SIZE as f32],
            shadow: [1.0 / SHADOW_SIZE as f32, 0.0008, show_ground as u8 as f32, light_theme],
            sec_n: v4(sn, sec_off),
            sec_u: v4(su, 0.0),
            sec_v: v4(sv, 0.0),
            sec_flags: [
                sec.is_some() as u8 as f32,
                sec.is_some_and(|s| s.caps) as u8 as f32,
                sec.is_some_and(|s| s.hatch) as u8 as f32,
                0.0,
            ],
        };
        let mut light_globals = globals;
        light_globals.view_proj = light_vp.to_cols_array_2d();
        self.queue.write_buffer(&self.globals_buf, 0, bytemuck::bytes_of(&globals));
        self.queue.write_buffer(&self.light_buf, 0, bytemuck::bytes_of(&light_globals));
        self.queue.write_buffer(
            &self.ground_buf,
            0,
            bytemuck::bytes_of(&PartU::overlay(1.0)),
        );
        for (i, p) in self.parts.iter().enumerate() {
            let hl = if opts.selected == Some(p.part) {
                2.0
            } else if opts.hovered == Some(p.part) {
                1.0
            } else {
                0.0
            };
            let u = PartU {
                color: p.color,
                params: p.params,
                misc: [(i + 1) as f32, hl, 0.0, (i % 2) as f32],
                size: p.size,
                model: models[i].to_cols_array_2d(),
                cap: caps[i].unwrap_or([0.0; 4]),
            };
            self.queue.write_buffer(&p.ubuf, 0, bytemuck::bytes_of(&u));
        }

        let t = self.targets.as_ref().expect("targets");
        let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("frame") });

        fn depth_clear(view: &wgpu::TextureView) -> wgpu::RenderPassDepthStencilAttachment<'_> {
            wgpu::RenderPassDepthStencilAttachment {
                view,
                depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Store }),
                stencil_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(0), store: wgpu::StoreOp::Discard }),
            }
        }
        let do_caps = sec.is_some_and(|s| s.caps);
        // Caps of opaque parts the plane cuts.
        let cap_parts: Vec<&GpuPart> = if do_caps {
            self.parts.iter().zip(&caps).filter(|(p, c)| c.is_some() && !p.translucent).map(|(p, _)| p).collect()
        } else {
            Vec::new()
        };

        // 1. shadow map
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("shadow"),
                color_attachments: &[],
                depth_stencil_attachment: Some(depth_clear(&self.shadow_att)),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            if opts.shadows {
                pass.set_pipeline(&self.p_shadow);
                pass.set_bind_group(0, &self.light_bg, &[]);
                for p in self.parts.iter().filter(|p| !p.translucent) {
                    pass.set_bind_group(1, &p.bg, &[]);
                    pass.set_vertex_buffer(0, p.vbuf.slice(..));
                    pass.set_index_buffer(p.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..p.index_count, 0, 0..1);
                }
                for p in &cap_parts {
                    pass.set_bind_group(1, &p.bg, &[]);
                    pass.set_pipeline(&self.p_mark_shadow);
                    pass.set_vertex_buffer(0, p.vbuf.slice(..));
                    pass.set_index_buffer(p.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..p.index_count, 0, 0..1);
                    pass.set_pipeline(&self.p_cap_shadow);
                    pass.set_stencil_reference(0);
                    pass.draw(0..6, 0..1);
                }
            }
        }
        // 2. id + depth prepass
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("prepass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &t.id_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: Some(depth_clear(&t.pre_depth)),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &self.globals_bg, &[]);
            if show_ground {
                pass.set_pipeline(&self.p_pre_ground);
                pass.set_bind_group(1, &self.ground_bg, &[]);
                pass.draw(0..6, 0..1);
            }
            pass.set_pipeline(&self.p_pre_mesh);
            for p in &self.parts {
                pass.set_bind_group(1, &p.bg, &[]);
                pass.set_vertex_buffer(0, p.vbuf.slice(..));
                pass.set_index_buffer(p.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..p.index_count, 0, 0..1);
            }
            for p in &cap_parts {
                pass.set_bind_group(1, &p.bg, &[]);
                pass.set_pipeline(&self.p_mark_pre);
                pass.set_vertex_buffer(0, p.vbuf.slice(..));
                pass.set_index_buffer(p.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..p.index_count, 0, 0..1);
                pass.set_pipeline(&self.p_cap_pre);
                pass.set_stencil_reference(0);
                pass.draw(0..6, 0..1);
            }
        }
        // 3. SSAO + blur
        if opts.ao {
            let post = |enc: &mut wgpu::CommandEncoder, label, target: &wgpu::TextureView, pipe: &wgpu::RenderPipeline, bg: &wgpu::BindGroup| {
                let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some(label),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: target,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::WHITE), store: wgpu::StoreOp::Store },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_pipeline(pipe);
                pass.set_bind_group(0, &self.globals_bg, &[]);
                pass.set_bind_group(1, bg, &[]);
                pass.draw(0..3, 0..1);
            };
            post(&mut enc, "ssao", &t.ao_raw_view, &self.p_ssao, &t.bg_ssao);
            post(&mut enc, "blur", &t.ao_view, &self.p_blur, &t.bg_blur);
        }
        // 4. colour pass
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("color"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &t.msaa_color,
                    depth_slice: None,
                    resolve_target: Some(&t.resolve_view),
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Discard },
                })],
                depth_stencil_attachment: Some(depth_clear(&t.msaa_depth)),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &self.globals_bg, &[]);
            pass.set_bind_group(1, &self.ground_bg, &[]);
            pass.set_bind_group(2, &t.bg_main, &[]);
            if !transparent {
                pass.set_pipeline(&self.p_bg);
                pass.draw(0..3, 0..1);
            }
            if show_ground {
                pass.set_pipeline(&self.p_ground);
                pass.draw(0..6, 0..1);
            }
            pass.set_pipeline(&self.p_mesh);
            for p in self.parts.iter().filter(|p| !p.translucent) {
                pass.set_bind_group(1, &p.bg, &[]);
                pass.set_vertex_buffer(0, p.vbuf.slice(..));
                pass.set_index_buffer(p.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..p.index_count, 0, 0..1);
            }
            for p in &cap_parts {
                pass.set_bind_group(1, &p.bg, &[]);
                pass.set_pipeline(&self.p_mark_col);
                pass.set_vertex_buffer(0, p.vbuf.slice(..));
                pass.set_index_buffer(p.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..p.index_count, 0, 0..1);
                pass.set_pipeline(&self.p_cap_col);
                pass.set_stencil_reference(0);
                pass.draw(0..6, 0..1);
            }
            if opts.edges {
                pass.set_pipeline(&self.p_edge);
                for p in &self.parts {
                    if let Some(eb) = &p.ebuf {
                        pass.set_bind_group(1, &p.bg, &[]);
                        pass.set_vertex_buffer(0, eb.slice(..));
                        pass.draw(0..6, 0..p.edge_count);
                    }
                }
            }
            if sec.is_some() && self.outline_count > 0 {
                pass.set_pipeline(&self.p_edge);
                pass.set_bind_group(1, &self.outline_bg, &[]);
                pass.set_vertex_buffer(0, self.outline_buf.slice(..));
                pass.draw(0..6, 0..self.outline_count);
            }
            pass.set_pipeline(&self.p_glass);
            for p in self.parts.iter().filter(|p| p.translucent) {
                pass.set_bind_group(1, &p.bg, &[]);
                pass.set_vertex_buffer(0, p.vbuf.slice(..));
                pass.set_index_buffer(p.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..p.index_count, 0, 0..1);
            }
        }
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &t.resolve,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &t.readback,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(t.padded_bpr), rows_per_image: Some(h) },
            },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
        self.queue.submit([enc.finish()]);

        let mut data = read_buffer(&self.device, &t.readback, (t.padded_bpr * h) as u64)?;
        // drop row padding in place
        let row = (w * 4) as usize;
        let pad = t.padded_bpr as usize;
        if pad != row {
            for y in 1..h as usize {
                data.copy_within(y * pad..y * pad + row, y * row);
            }
        }
        data.truncate(row * h as usize);
        if transparent {
            unpremultiply(&mut data);
        }
        self.has_frame = true;
        Ok(data)
    }

    pub fn pick(&mut self, x: u32, y: u32) -> Option<usize> {
        if !self.has_frame {
            return None;
        }
        let r = catch_unwind(AssertUnwindSafe(|| self.pick_inner(x, y)));
        r.unwrap_or(None)
    }

    fn pick_inner(&mut self, x: u32, y: u32) -> Option<usize> {
        let t = self.targets.as_ref()?;
        if x >= t.w || y >= t.h {
            return None;
        }
        let buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("pick"),
            size: 256,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = self.device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &t.id_tex,
                mip_level: 0,
                origin: wgpu::Origin3d { x, y, z: 0 },
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buf,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(256), rows_per_image: Some(1) },
            },
            wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
        );
        self.queue.submit([enc.finish()]);
        let data = read_buffer(&self.device, &buf, 256).ok()?;
        let id = u32::from_le_bytes(data[0..4].try_into().ok()?);
        if id == 0 { None } else { self.parts.get(id as usize - 1).map(|p| p.part) }
    }
}

fn read_buffer(device: &wgpu::Device, buf: &wgpu::Buffer, size: u64) -> Result<Vec<u8>> {
    let slice = buf.slice(..size);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    device.poll(wgpu::PollType::wait_indefinitely()).map_err(|e| anyhow!("gpu poll failed: {e:?}"))?;
    rx.recv().context("map callback dropped")?.map_err(|e| anyhow!("buffer map failed: {e:?}"))?;
    let data = slice.get_mapped_range()?.to_vec();
    buf.unmap();
    Ok(data)
}

/// The transparent backdrop renders premultiplied (in linear light); convert to straight sRGB alpha.
fn unpremultiply(rgba: &mut [u8]) {
    let dec = |v: u8| {
        let c = v as f32 / 255.0;
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    };
    let enc = |c: f32| {
        let c = c.clamp(0.0, 1.0);
        let s = if c <= 0.0031308 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 };
        (s * 255.0 + 0.5) as u8
    };
    for px in rgba.chunks_exact_mut(4) {
        let a = px[3];
        if a == 255 {
            continue;
        }
        if a == 0 {
            px[0] = 0;
            px[1] = 0;
            px[2] = 0;
            continue;
        }
        let af = a as f32 / 255.0;
        for c in &mut px[..3] {
            *c = enc(dec(*c) / af);
        }
    }
}

fn smooth_normals(pos: &[[f32; 3]], idx: &[u32]) -> Vec<[f32; 3]> {
    let mut n = vec![Vec3::ZERO; pos.len()];
    for t in idx.chunks_exact(3) {
        let (a, b, c) = (Vec3::from(pos[t[0] as usize]), Vec3::from(pos[t[1] as usize]), Vec3::from(pos[t[2] as usize]));
        let fnorm = (b - a).cross(c - a);
        for &i in t {
            n[i as usize] += fnorm;
        }
    }
    n.into_iter().map(|v| v.normalize_or_zero().to_array()).collect()
}
