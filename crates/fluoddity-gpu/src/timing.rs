//! GPU time per pass, for finding the costly ones (`FLUODDITY_GPU_TIMING=1`
//! with `--bench`). One timer for the process, made by [`Gpu`] when asked
//! for and the adapter can: every pass asks it for its timestamp writes
//! by name ([`compute`], [`render`]; nothing when timing is off), the
//! frame's encoder resolves them ([`resolve`]), and after the submit
//! [`collect`] waits for them (a stall: measuring only) and adds them up
//! by name, logging the means every [`EVERY`] frames.
//!
//! On Apple GPUs passes overlap, and each one's time takes in the others':
//! there the frame's total is the number to trust, the split a hint.
//!
//! [`Gpu`]: crate::gpu::Gpu

use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};

/// The most passes timed in a frame; later ones go untimed.
pub const MAX_PASSES: u32 = 256;
/// Frames between logged means.
pub const EVERY: u32 = 120;

static TIMER: OnceLock<Timer> = OnceLock::new();

struct Timer {
    set: wgpu::QuerySet,
    resolved: wgpu::Buffer,
    read: wgpu::Buffer,
    /// Nanoseconds a timestamp tick.
    period: f32,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    /// This frame's passes, in query order.
    labels: Vec<&'static str>,
    /// Passes resolved into `read` by the last [`resolve`].
    resolved: u32,
    /// Milliseconds summed per name, and how many passes of it.
    sums: BTreeMap<&'static str, (f64, u32)>,
    /// Frame totals summed, and frames.
    total: f64,
    frames: u32,
}

/// Make the timer on `device` (once; [`crate::gpu::Gpu`] does it when
/// timing is asked for and the device has `TIMESTAMP_QUERY`).
pub(crate) fn enable(device: &wgpu::Device, queue: &wgpu::Queue) {
    let bytes = u64::from(MAX_PASSES) * 2 * 8;
    let buffer = |label, usage| {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: bytes,
            usage,
            mapped_at_creation: false,
        })
    };
    let _ = TIMER.set(Timer {
        set: device.create_query_set(&wgpu::QuerySetDescriptor {
            label: Some("pass times"),
            ty: wgpu::QueryType::Timestamp,
            count: MAX_PASSES * 2,
        }),
        resolved: buffer(
            "pass times resolved",
            wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
        ),
        read: buffer(
            "pass times read",
            wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        ),
        period: queue.get_timestamp_period(),
        state: Mutex::new(State::default()),
    });
}

/// Whether passes are being timed.
pub fn enabled() -> bool {
    TIMER.get().is_some()
}

/// The next pair of query slots for a pass called `label`, if timing.
fn slot(label: &'static str) -> Option<(&'static wgpu::QuerySet, u32)> {
    let timer = TIMER.get()?;
    let mut state = timer.state.lock().ok()?;
    let n = state.labels.len() as u32;
    if n >= MAX_PASSES {
        return None;
    }
    state.labels.push(label);
    Some((&timer.set, n * 2))
}

/// Timestamp writes for a compute pass called `label` (None when off).
pub fn compute(label: &'static str) -> Option<wgpu::ComputePassTimestampWrites<'static>> {
    slot(label).map(|(set, i)| wgpu::ComputePassTimestampWrites {
        query_set: set,
        beginning_of_pass_write_index: Some(i),
        end_of_pass_write_index: Some(i + 1),
    })
}

/// Timestamp writes for a render pass called `label` (None when off).
pub fn render(label: &'static str) -> Option<wgpu::RenderPassTimestampWrites<'static>> {
    slot(label).map(|(set, i)| wgpu::RenderPassTimestampWrites {
        query_set: set,
        beginning_of_pass_write_index: Some(i),
        end_of_pass_write_index: Some(i + 1),
    })
}

/// End the frame on `encoder`: resolve its passes' timestamps for
/// [`collect`]. Nothing when off.
pub fn resolve(encoder: &mut wgpu::CommandEncoder) {
    let Some(timer) = TIMER.get() else { return };
    let Ok(mut state) = timer.state.lock() else {
        return;
    };
    let n = state.labels.len() as u32;
    state.resolved = n;
    if n == 0 {
        return;
    }
    encoder.resolve_query_set(&timer.set, 0..n * 2, &timer.resolved, 0);
    encoder.copy_buffer_to_buffer(&timer.resolved, 0, &timer.read, 0, u64::from(n) * 16);
}

/// After the frame's submit: wait for its timestamps, add them up, and log
/// the means every [`EVERY`] frames. Nothing when off.
pub fn collect(device: &wgpu::Device) {
    let Some(timer) = TIMER.get() else { return };
    let Ok(mut state) = timer.state.lock() else {
        return;
    };
    let n = state.resolved;
    let labels = std::mem::take(&mut state.labels);
    if n == 0 {
        return;
    }
    let slice = timer.read.slice(..u64::from(n) * 16);
    slice.map_async(wgpu::MapMode::Read, |_| {});
    if device.poll(wgpu::PollType::wait_indefinitely()).is_err() {
        return;
    }
    let ticks: Vec<u64> = match slice.get_mapped_range() {
        Ok(data) => data
            .as_chunks::<8>()
            .0
            .iter()
            .map(|b| u64::from_le_bytes(*b))
            .collect(),
        Err(_) => return,
    };
    timer.read.unmap();
    let ms_per_tick = f64::from(timer.period) / 1.0e6;
    let mut total = 0.0;
    for (k, label) in labels.iter().take(n as usize).enumerate() {
        let (a, b) = (ticks[2 * k], ticks[2 * k + 1]);
        let ms = b.saturating_sub(a) as f64 * ms_per_tick;
        total += ms;
        let e = state.sums.entry(label).or_insert((0.0, 0));
        e.0 += ms;
        e.1 += 1;
    }
    state.total += total;
    state.frames += 1;
    if state.frames == EVERY {
        let frames = f64::from(state.frames);
        let mut parts: Vec<(&str, f64, f64)> = state
            .sums
            .iter()
            .map(|(k, (ms, count))| (*k, ms / frames, f64::from(*count) / frames))
            .collect();
        parts.sort_by(|a, b| b.1.total_cmp(&a.1));
        let split = parts
            .iter()
            .map(|(k, ms, per)| format!("{k} {ms:.3} ms ({per:.0}x)"))
            .collect::<Vec<_>>()
            .join(", ");
        tracing::info!(
            frames = state.frames,
            total_ms = format_args!("{:.3}", state.total / frames),
            passes = %split,
            "GPU time per frame"
        );
        state.sums.clear();
        state.total = 0.0;
        state.frames = 0;
    }
}
