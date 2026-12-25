//! The graphics chips of this PC, for picking what runs a local model.

use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1};

/// PCI (vendor, device) numbers of every graphics chip Windows uses now.
pub fn chips() -> Vec<(u32, u32)> {
    // SAFETY: plain DXGI calls; the factory lives until the end of the function.
    unsafe {
        let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else {
            return Vec::new();
        };
        (0..)
            .map_while(|i| factory.EnumAdapters1(i).ok())
            .filter_map(|chip| chip.GetDesc1().ok())
            .map(|about| (about.VendorId, about.DeviceId))
            .collect()
    }
}
