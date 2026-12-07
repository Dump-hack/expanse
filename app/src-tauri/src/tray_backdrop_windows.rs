use image::imageops::{fast_blur, resize, FilterType};
use image::DynamicImage;
use winreg::{enums::HKEY_CURRENT_USER, RegKey};

use crate::{platform, PopoverPosition, POPOVER_SHADOW_INSET};

#[derive(serde::Serialize)]
pub(crate) struct Snapshot {
    image: String,
    height: f64,
}

pub(crate) fn reduce_transparency() -> bool {
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize")
        .and_then(|key| key.get_value::<u32, _>("EnableTransparency"))
        .is_ok_and(|value| value == 0)
}

pub(crate) fn capture(placement: &PopoverPosition) -> Option<Snapshot> {
    // Capture the maximum card area once while the popup is hidden. Keeping the
    // image aligned to the tray edge avoids recapturing the popup as it resizes.
    let (tauri::Position::Physical(origin), tauri::Size::Physical(size)) = placement.window_frame(
        placement.layout.max_width,
        placement.layout.max_height,
        false,
    ) else {
        return None;
    };
    let scale = placement.scale;
    let inset = (POPOVER_SHADOW_INSET * scale).round() as u32;
    let width = size.width.checked_sub(2 * inset)?;
    let height = size.height.checked_sub(2 * inset)?;
    if width == 0 || height == 0 {
        return None;
    }
    let left = origin.x + inset as i32;
    let top = origin.y + inset as i32;
    let monitor =
        xcap::Monitor::from_point(left + width as i32 / 2, top + height as i32 / 2).ok()?;
    let x = u32::try_from(left - monitor.x().ok()?).ok()?;
    let y = u32::try_from(top - monitor.y().ok()?).ok()?;
    let region = monitor.capture_region(x, y, width, height).ok()?;

    // Downsample before blurring so that the result is inexpensive and only the
    // softened pixels are sent to the webview. Nothing is written to disk.
    let rgb = DynamicImage::ImageRgba8(region).into_rgb8();
    let sample_scale = 0.25 / scale;
    let width_small = (f64::from(width) * sample_scale).round().max(1.0) as u32;
    let height_small = (f64::from(height) * sample_scale).round().max(1.0) as u32;
    let sampled = resize(&rgb, width_small, height_small, FilterType::Triangle);
    let blurred = fast_blur(&sampled, 11.0);
    Some(Snapshot {
        image: platform::rgb_to_data_url(&blurred)?,
        height: f64::from(height) / scale,
    })
}
