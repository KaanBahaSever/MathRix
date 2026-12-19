//! Optional safe `wgpu` 31.0 WGSL compute dispatcher for `df64` GEMM.
//!
//! If no GPU adapter is present (CI/headless/remote desktop) or shader compilation fails, returns
//! `None` so callers fall back seamlessly to the deterministic CPU engine without panicking.

use std::sync::OnceLock;

use bytemuck::{Pod, Zeroable};

use crate::df64::Df64;

struct CachedWgpuGemm {
    device: wgpu::Device,
    queue: wgpu::Queue,
    bgl: wgpu::BindGroupLayout,
    pipeline: wgpu::ComputePipeline,
    max_storage_binding: u64,
    max_workgroups_per_dim: u32,
}

static WGPU_GEMM_CTX: OnceLock<Option<CachedWgpuGemm>> = OnceLock::new();

fn get_or_init_wgpu() -> Option<&'static CachedWgpuGemm> {
    WGPU_GEMM_CTX
        .get_or_init(|| {
            if wgpu::Instance::enabled_backend_features().is_empty() {
                return None;
            }
            pollster::block_on(async {
                let instance = wgpu::Instance::default();
                let adapter = instance
                    .request_adapter(&wgpu::RequestAdapterOptions {
                        power_preference: wgpu::PowerPreference::HighPerformance,
                        ..wgpu::RequestAdapterOptions::default()
                    })
                    .await
                    .ok()?;
                let (device, queue) = adapter
                    .request_device(&wgpu::DeviceDescriptor::default())
                    .await
                    .ok()?;
                let limits = device.limits();
                let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some("mathrix_df64_gemm_wgsl"),
                    source: wgpu::ShaderSource::Wgsl(DF64_GEMM_WGSL.into()),
                });
                let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some("mathrix_df64_bgl"),
                    entries: &[
                        wgpu::BindGroupLayoutEntry {
                            binding: 0,
                            visibility: wgpu::ShaderStages::COMPUTE,
                            ty: wgpu::BindingType::Buffer {
                                ty: wgpu::BufferBindingType::Uniform,
                                has_dynamic_offset: false,
                                min_binding_size: None,
                            },
                            count: None,
                        },
                        wgpu::BindGroupLayoutEntry {
                            binding: 1,
                            visibility: wgpu::ShaderStages::COMPUTE,
                            ty: wgpu::BindingType::Buffer {
                                ty: wgpu::BufferBindingType::Storage { read_only: true },
                                has_dynamic_offset: false,
                                min_binding_size: None,
                            },
                            count: None,
                        },
                        wgpu::BindGroupLayoutEntry {
                            binding: 2,
                            visibility: wgpu::ShaderStages::COMPUTE,
                            ty: wgpu::BindingType::Buffer {
                                ty: wgpu::BufferBindingType::Storage { read_only: true },
                                has_dynamic_offset: false,
                                min_binding_size: None,
                            },
                            count: None,
                        },
                        wgpu::BindGroupLayoutEntry {
                            binding: 3,
                            visibility: wgpu::ShaderStages::COMPUTE,
                            ty: wgpu::BindingType::Buffer {
                                ty: wgpu::BufferBindingType::Storage { read_only: false },
                                has_dynamic_offset: false,
                                min_binding_size: None,
                            },
                            count: None,
                        },
                    ],
                });
                let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("mathrix_df64_pl"),
                    bind_group_layouts: &[Some(&bgl)],
                    immediate_size: 0,
                });
                let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                    label: Some("mathrix_df64_pipeline"),
                    layout: Some(&layout),
                    module: &shader,
                    entry_point: Some("main"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    cache: None,
                });
                Some(CachedWgpuGemm {
                    device,
                    queue,
                    bgl,
                    pipeline,
                    max_storage_binding: limits.max_storage_buffer_binding_size,
                    max_workgroups_per_dim: limits.max_compute_workgroups_per_dimension.min(65_535),
                })
            })
        })
        .as_ref()
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
struct GemmDims {
    m: u32,
    k: u32,
    n: u32,
    _pad: u32,
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
struct GpuDf64 {
    hi: f32,
    lo: f32,
}

const DF64_GEMM_WGSL: &str = r"
struct Dims {
    m: u32,
    k: u32,
    n: u32,
    _pad: u32,
};

struct Df64 {
    hi: f32,
    lo: f32,
};

@group(0) @binding(0) var<uniform> dims: Dims;
@group(0) @binding(1) var<storage, read> mat_a: array<Df64>;
@group(0) @binding(2) var<storage, read> mat_b: array<Df64>;
@group(0) @binding(3) var<storage, read_write> mat_c: array<Df64>;

fn two_sum(a: f32, b: f32) -> Df64 {
    let s = a + b;
    let v = s - a;
    let e = (a - (s - v)) + (b - v);
    return Df64(s, e);
}

fn two_prod(a: f32, b: f32) -> Df64 {
    let p = a * b;
    let split: f32 = 4097.0;
    let ca = split * a;
    let a_hi = ca - (ca - a);
    let a_lo = a - a_hi;
    let cb = split * b;
    let b_hi = cb - (cb - b);
    let b_lo = b - b_hi;
    let err = ((a_hi * b_hi - p) + a_hi * b_lo + a_lo * b_hi) + a_lo * b_lo;
    return Df64(p, err);
}

fn df_add(x: Df64, y: Df64) -> Df64 {
    let s = two_sum(x.hi, y.hi);
    let t = two_sum(x.lo, y.lo);
    let c = s.lo + t.hi;
    let v = two_sum(s.hi, c);
    return two_sum(v.hi, v.lo + t.lo);
}

fn df_mul(x: Df64, y: Df64) -> Df64 {
    let p = two_prod(x.hi, y.hi);
    let cross = x.hi * y.lo + x.lo * y.hi;
    return two_sum(p.hi, p.lo + cross);
}

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let row = gid.y;
    let col = gid.x;
    if (row >= dims.m || col >= dims.n) {
        return;
    }
    var acc = Df64(0.0, 0.0);
    for (var p: u32 = 0u; p < dims.k; p = p + 1u) {
        let a_val = mat_a[row * dims.k + p];
        let b_val = mat_b[p * dims.n + col];
        acc = df_add(acc, df_mul(a_val, b_val));
    }
    mat_c[row * dims.n + col] = acc;
}
";

/// Attempts to dispatch `df64` GEMM on the cached `wgpu` compute pipeline with async readback.
/// Returns `None` cleanly whenever no GPU adapter/device is present or buffer/dispatch limits are exceeded.
pub(crate) fn try_wgpu_df64_gemm(
    a: &[f64],
    b: &[f64],
    m: usize,
    k: usize,
    n: usize,
) -> Option<Vec<f64>> {
    let ctx = get_or_init_wgpu()?;
    let m_u32 = u32::try_from(m).ok()?;
    let k_u32 = u32::try_from(k).ok()?;
    let n_u32 = u32::try_from(n).ok()?;

    let wg_x = n_u32.div_ceil(8);
    let wg_y = m_u32.div_ceil(8);
    if wg_x > ctx.max_workgroups_per_dim || wg_y > ctx.max_workgroups_per_dim {
        return None;
    }

    let elem_bytes = std::mem::size_of::<GpuDf64>();
    let a_bytes = (a.len().checked_mul(elem_bytes)?) as u64;
    let b_bytes = (b.len().checked_mul(elem_bytes)?) as u64;
    let out_bytes = (m.checked_mul(n)?.checked_mul(elem_bytes)?) as u64;
    if a_bytes > ctx.max_storage_binding
        || b_bytes > ctx.max_storage_binding
        || out_bytes > ctx.max_storage_binding
    {
        return None;
    }

    let a_gpu: Vec<GpuDf64> = a
        .iter()
        .copied()
        .map(|v| {
            let d = Df64::from_f64(v);
            GpuDf64 { hi: d.hi, lo: d.lo }
        })
        .collect();
    let b_gpu: Vec<GpuDf64> = b
        .iter()
        .copied()
        .map(|v| {
            let d = Df64::from_f64(v);
            GpuDf64 { hi: d.hi, lo: d.lo }
        })
        .collect();
    let dims = GemmDims {
        m: m_u32,
        k: k_u32,
        n: n_u32,
        _pad: 0,
    };

    let device = &ctx.device;
    let queue = &ctx.queue;

    let dims_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("mathrix_df64_dims"),
        size: std::mem::size_of::<GemmDims>() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    queue.write_buffer(&dims_buf, 0, bytemuck::bytes_of(&dims));

    let a_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("mathrix_df64_a"),
        size: a_bytes,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    queue.write_buffer(&a_buf, 0, bytemuck::cast_slice(&a_gpu));

    let b_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("mathrix_df64_b"),
        size: b_bytes,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    queue.write_buffer(&b_buf, 0, bytemuck::cast_slice(&b_gpu));

    let c_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("mathrix_df64_c"),
        size: out_bytes,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });

    let staging_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("mathrix_df64_readback"),
        size: out_bytes,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });

    let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("mathrix_df64_bg"),
        layout: &ctx.bgl,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: dims_buf.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: a_buf.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: b_buf.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: c_buf.as_entire_binding(),
            },
        ],
    });

    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("mathrix_df64_encoder"),
    });
    {
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("mathrix_df64_pass"),
            timestamp_writes: None,
        });
        pass.set_pipeline(&ctx.pipeline);
        pass.set_bind_group(0, &bind_group, &[]);
        pass.dispatch_workgroups(wg_x, wg_y, 1);
    }
    encoder.copy_buffer_to_buffer(&c_buf, 0, &staging_buf, 0, out_bytes);
    queue.submit(Some(encoder.finish()));

    let slice = staging_buf.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |res| {
        let _ = tx.send(res);
    });
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    rx.recv().ok()?.ok()?;

    let view = slice.get_mapped_range().ok()?;
    let pairs: &[GpuDf64] = bytemuck::cast_slice(&view);
    let result: Vec<f64> = pairs
        .iter()
        .map(|p| f64::from(p.hi) + f64::from(p.lo))
        .collect();
    drop(view);
    staging_buf.unmap();
    Some(result)
}
