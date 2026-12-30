use serde_json::{json, Value};
/// Local GGML servers select CPU or Vulkan auto.
pub fn transcription_device(cpu: bool) -> Value {
    let (device, name) = if cpu { ("cpu", "CPU") } else { ("vulkan", "Vulkan") };
    json!({"device": device, "device_index": 0, "device_name": name, "compute_types": ["auto"]})
}

/// The largest dedicated video memory of the hardware adapters, rounded to whole GiB (telemetry
/// sends it only as a coarse bucket)
pub fn max_vram_gib() -> Option<u64> {
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE};
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }.ok()?;
    (0..).map_while(|i| unsafe { factory.EnumAdapters1(i) }.ok())
        .filter_map(|adapter| unsafe { adapter.GetDesc1() }.ok())
        .filter(|desc| desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0)
        .map(|desc| (desc.DedicatedVideoMemory as u64 + (1 << 29)) >> 30)
        .max()
}



#[cfg(feature = "server-ct2")]
#[path = "ct2_compute.rs"]
mod ct2;
#[cfg(feature = "server-ct2")]
pub use ct2::{best_compute_type, device_list};
