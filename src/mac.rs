//! Finds the menu bar icon, which tray-icon only reports in unscaled pixels.
use gpui::{Bounds, Pixels, point, px, size};
use objc2::{msg_send, runtime::AnyObject};
use tray_icon::TrayIcon;

/// Where the menu bar icon is, in GPUI's screen coordinates.
pub fn tray_bounds(tray: &TrayIcon) -> Option<Bounds<Pixels>> {
    let rect = tray.rect()?;
    let item = tray.ns_status_item()?;
    // SAFETY: AppKit getters on a live status item, on the main thread.
    let scale: f64 = unsafe {
        let button: *mut AnyObject = msg_send![&*item, button];
        let window: *mut AnyObject = msg_send![button, window];
        msg_send![window, backingScaleFactor]
    };
    let points = |value: f64| px((value / scale.max(1.)) as f32);
    Some(Bounds::new(
        point(points(rect.position.x), points(rect.position.y)),
        size(points(rect.size.width.into()), points(rect.size.height.into())),
    ))
}
