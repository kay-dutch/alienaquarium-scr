//! The GPU: adapter choice, device, error and device-loss handling.
//! From drivey-scr (portions copyright (c) 2026 kay-dutch, MIT here).

use anyhow::{Context, Result, anyhow};

/// PCI vendor id of Intel.
const INTEL: u32 = 0x8086;

/// How strongly an adapter is preferred: lower is better.  First the
/// kind of GPU the power preference asks for, then the graphics API:
/// Vulkan (or Metal), then DirectX 12, then GL, except on Intel, where
/// DirectX 12 comes first.  wgpu 30's Vulkan backend crashes Intel's
/// older Vulkan drivers (UHD 620/630) while opening the device
/// (wgpu#9845, a native crash no handler sees; fixed upstream, not in
/// 30.0.2) and turns a one-second present stall into a lost device
/// (wgpu#9029).  NVIDIA and AMD keep Vulkan.
fn adapter_rank(
    kind: wgpu::DeviceType,
    backend: wgpu::Backend,
    vendor: u32,
    power: wgpu::PowerPreference,
) -> (u8, u8) {
    use wgpu::{Backend, DeviceType};
    let kind = match (power, kind) {
        (wgpu::PowerPreference::HighPerformance, DeviceType::DiscreteGpu) => 0,
        (wgpu::PowerPreference::HighPerformance, DeviceType::IntegratedGpu) => 1,
        (_, DeviceType::IntegratedGpu) => 0,
        (_, DeviceType::DiscreteGpu) => 1,
        (_, DeviceType::VirtualGpu) => 2,
        (_, DeviceType::Other) => 3,
        (_, DeviceType::Cpu) => 4,
    };
    let api = match (vendor == INTEL, backend) {
        (true, Backend::Dx12) => 0,
        (true, Backend::Vulkan) => 1,
        (false, Backend::Vulkan | Backend::Metal) => 0,
        (false, Backend::Dx12) => 1,
        (_, Backend::Gl) => 2,
        _ => 3,
    };
    (kind, api)
}

/// A wgpu instance with every backend; `WGPU_BACKEND=dx12|vulkan|gl`
/// (and wgpu's other variables) narrow it.
pub fn instance() -> wgpu::Instance {
    wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env())
}

/// The GPU: adapter, device, queue.  (Surfaces keep their instance alive
/// on their own.)
#[derive(Debug)]
pub struct Gpu {
    /// The chosen adapter.
    pub adapter: wgpu::Adapter,
    /// The device.
    pub device: wgpu::Device,
    /// Its queue.
    pub queue: wgpu::Queue,
    /// Whether to time every render pass on the GPU and log the averages
    /// (`FLUODDITY_GPU_TIMING=1`, where the adapter can; for finding the
    /// costly passes). On Apple GPUs passes overlap and each one's time
    /// takes in the others': there `--bench` (time per whole frame) is
    /// the measure to trust.
    pub timing: bool,
    /// Set when the driver reports the device lost (a driver reset, a
    /// GPU switch on a hybrid laptop); everything on it is gone then.
    lost: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl Gpu {
    /// Pick an adapter (compatible with `surface` when given) and open a
    /// device.
    ///
    /// The power-saving GPU by default (`WGPU_POWER_PREF=high` asks for
    /// the other one; `WGPU_BACKEND=dx12|vulkan|gl` picks the API).
    /// Every adapter found is logged with its driver, and GPU errors that
    /// nothing caught are logged instead of panicking, which is wgpu's
    /// default and would end the screen saver.
    /// Adapters on the backends in `exclude` are skipped (one that
    /// refused a window's surface, say).
    pub fn new(
        instance: &wgpu::Instance,
        surface: Option<&wgpu::Surface<'_>>,
        exclude: wgpu::Backends,
    ) -> Result<Gpu> {
        let power_preference =
            wgpu::PowerPreference::from_env().unwrap_or(wgpu::PowerPreference::LowPower);
        let mut adapters = pollster::block_on(instance.enumerate_adapters(wgpu::Backends::all()));
        for adapter in &adapters {
            let info = adapter.get_info();
            tracing::info!(
                name = %info.name,
                backend = ?info.backend,
                kind = ?info.device_type,
                driver = %info.driver,
                driver_info = %info.driver_info,
                "adapter found"
            );
        }
        // Our own choice rather than wgpu's `request_adapter`, which takes
        // the first backend it enumerated (Vulkan) for every vendor.
        adapters.retain(|a| {
            !exclude.contains(wgpu::Backends::from(a.get_info().backend))
                && surface.is_none_or(|s| a.is_surface_supported(s))
        });
        adapters.sort_by_key(|a| {
            let info = a.get_info();
            adapter_rank(
                info.device_type,
                info.backend,
                info.vendor,
                power_preference,
            )
        });
        let adapter = adapters.into_iter().next().context("no graphics adapter")?;
        let info = adapter.get_info();
        tracing::info!(
            name = %info.name,
            backend = ?info.backend,
            kind = ?info.device_type,
            driver = %info.driver,
            driver_info = %info.driver_info,
            ?power_preference,
            "adapter"
        );
        let timing = std::env::var_os("FLUODDITY_GPU_TIMING").is_some();
        let timing = timing && {
            let can = adapter.features().contains(wgpu::Features::TIMESTAMP_QUERY);
            tracing::info!(can, "GPU timing asked for");
            can
        };
        // The canvas pass drains the splat buffer from a fragment shader and
        // the sprites read the entities from a vertex shader: Metal, Vulkan
        // and DirectX 12 can, GL may not.
        let needed =
            wgpu::DownlevelFlags::FRAGMENT_WRITABLE_STORAGE | wgpu::DownlevelFlags::VERTEX_STORAGE;
        if !adapter.get_downlevel_capabilities().flags.contains(needed) {
            return Err(anyhow!(
                "{} cannot write storage from a fragment shader",
                info.name
            ));
        }
        // The entity buffer is bound whole: as large as the adapter allows,
        // as Fluoddity-Web's `gpu/device.ts` asks.
        let supported = adapter.limits();
        let required_limits = wgpu::Limits {
            max_storage_buffer_binding_size: supported.max_storage_buffer_binding_size,
            max_buffer_size: supported.max_buffer_size,
            ..wgpu::Limits::default()
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("fluoddity"),
            required_features: if timing {
                wgpu::Features::TIMESTAMP_QUERY
            } else {
                wgpu::Features::empty()
            },
            required_limits,
            ..Default::default()
        }))
        .context("opening the graphics device")?;
        if timing {
            crate::timing::enable(&device, &queue);
        }

        let errors = std::sync::atomic::AtomicU64::new(0);
        device.on_uncaptured_error(std::sync::Arc::new(move |error: wgpu::Error| {
            // The first few in full, then a reminder now and then: the same
            // error tends to repeat every frame.
            let n = errors.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            if n < 10 || n.is_multiple_of(1000) {
                tracing::error!(count = n + 1, %error, "GPU error");
            }
        }));
        let lost = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = std::sync::Arc::clone(&lost);
        device.set_device_lost_callback(move |reason, message| {
            if reason != wgpu::DeviceLostReason::Destroyed {
                tracing::error!(?reason, message, "GPU device lost");
            }
            flag.store(true, std::sync::atomic::Ordering::Release);
        });
        Ok(Gpu {
            adapter,
            device,
            queue,
            timing,
            lost,
        })
    }

    /// Whether the device is gone (see [`Gpu::new`]); a new [`Gpu`], and
    /// new surfaces, renderers and scenes, are needed then.
    ///
    /// Polls the device without waiting first: wgpu delivers the lost
    /// callback only from a poll, and a renderer that never waits on the
    /// GPU would otherwise never hear of it.
    pub fn is_lost(&self) -> bool {
        let _ = self.device.poll(wgpu::PollType::Poll);
        self.lost.load(std::sync::atomic::Ordering::Acquire)
    }

    /// A headless GPU for dumps.
    pub fn headless() -> Result<Gpu> {
        Gpu::new(&instance(), None, wgpu::Backends::empty())
    }

    /// The graphics API in use.
    pub fn backend(&self) -> wgpu::Backend {
        self.adapter.get_info().backend
    }

    /// Configure `surface`, returning the error instead of leaving it to
    /// the uncaptured-error handler: an unconfigured surface makes wgpu
    /// panic on the next frame, so the caller must know.
    pub fn configure_surface(
        &self,
        surface: &wgpu::Surface<'_>,
        config: &wgpu::SurfaceConfiguration,
    ) -> Result<()> {
        let scope = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        surface.configure(&self.device, config);
        match pollster::block_on(scope.pop()) {
            None => Ok(()),
            Some(error) => Err(anyhow!("configuring the surface: {error}")),
        }
    }
}

#[cfg(test)]
mod rank_tests {
    use super::*;
    use wgpu::{Backend, DeviceType, PowerPreference};

    const NVIDIA: u32 = 0x10de;

    /// The best of `adapters` (kind, backend, vendor) under `power`.
    fn best(
        adapters: &[(DeviceType, Backend, u32)],
        power: PowerPreference,
    ) -> (DeviceType, Backend, u32) {
        *adapters
            .iter()
            .min_by_key(|(k, b, v)| adapter_rank(*k, *b, *v, power))
            .unwrap()
    }

    #[test]
    fn vulkan_except_on_intel() {
        // A desktop with one NVIDIA card: Vulkan.
        let desktop = [
            (DeviceType::DiscreteGpu, Backend::Vulkan, NVIDIA),
            (DeviceType::DiscreteGpu, Backend::Dx12, NVIDIA),
            (DeviceType::Cpu, Backend::Dx12, 0x1414),
        ];
        assert_eq!(best(&desktop, PowerPreference::LowPower).1, Backend::Vulkan);
        // A hybrid laptop: the Intel chip, on DirectX 12.
        let laptop = [
            (DeviceType::DiscreteGpu, Backend::Vulkan, NVIDIA),
            (DeviceType::IntegratedGpu, Backend::Vulkan, INTEL),
            (DeviceType::IntegratedGpu, Backend::Dx12, INTEL),
            (DeviceType::DiscreteGpu, Backend::Dx12, NVIDIA),
        ];
        assert_eq!(
            best(&laptop, PowerPreference::LowPower),
            (DeviceType::IntegratedGpu, Backend::Dx12, INTEL)
        );
        // Asking for the fast one: the NVIDIA card, on Vulkan.
        assert_eq!(
            best(&laptop, PowerPreference::HighPerformance),
            (DeviceType::DiscreteGpu, Backend::Vulkan, NVIDIA)
        );
        // Intel with no DirectX 12: Vulkan, not the software renderer.
        let old = [
            (DeviceType::IntegratedGpu, Backend::Vulkan, INTEL),
            (DeviceType::Cpu, Backend::Dx12, 0x1414),
        ];
        assert_eq!(best(&old, PowerPreference::LowPower).1, Backend::Vulkan);
    }
}
