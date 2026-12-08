use block2::RcBlock;
use objc2::runtime::Bool;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAppearance, NSAppearanceCustomization, NSAppearanceNameDarkAqua, NSAutoresizingMaskOptions,
    NSBezierPath, NSColor, NSImage, NSUserInterfaceItemIdentification, NSView,
    NSVisualEffectBlendingMode, NSVisualEffectMaterial, NSVisualEffectState, NSVisualEffectView,
    NSWindowOrderingMode, NSWorkspace, NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification,
};
use objc2_foundation::{ns_string, NSEdgeInsets, NSOperationQueue, NSPoint, NSRect, NSSize};
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};

use crate::POPOVER_SHADOW_INSET;

// Match the shadow inset and card radius in tray-popover.css (logical points).
const CARD_RADIUS: f64 = 32.0;

pub(crate) fn reduce_transparency() -> bool {
    NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceTransparency()
}

pub(crate) fn watch_transparency(app: &AppHandle) {
    let app = app.clone();
    let on_change = RcBlock::new(move |_| {
        if let Some(window) = app.get_webview_window("popover") {
            let _ = window.emit("tray-native-transparency", reduce_transparency());
        }
    });
    // Register once during setup. The workspace retains this observer for the app's lifetime.
    unsafe {
        NSWorkspace::sharedWorkspace()
            .notificationCenter()
            .addObserverForName_object_queue_usingBlock(
                Some(NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification),
                None,
                Some(&NSOperationQueue::mainQueue()),
                &on_change,
            );
    }
}

pub(crate) async fn set(window: WebviewWindow, enabled: bool, flush_top: bool) -> bool {
    let (send, receive) = tokio::sync::oneshot::channel();
    let target = window.clone();
    if window
        .run_on_main_thread(move || {
            let _ = send.send(update(&target, enabled, flush_top));
        })
        .is_err()
    {
        return false;
    }
    receive.await.unwrap_or(false)
}

fn update(window: &WebviewWindow, enabled: bool, flush_top: bool) -> bool {
    let Some(main_thread) = MainThreadMarker::new() else {
        return false;
    };
    let Ok(handle) = window.ns_view() else {
        return false;
    };
    // Tauri returns the live content view. Use it only while on the AppKit thread.
    let Some(content) = (unsafe { handle.cast::<NSView>().as_ref() }) else {
        return false;
    };
    let identifier = ns_string!("expanse-tray-backdrop");
    let subviews = content.subviews();
    let existing = subviews.iter().find(|view| {
        view.identifier()
            .is_some_and(|name| name.isEqualToString(identifier))
    });
    let inset = POPOVER_SHADOW_INSET;
    let top_inset = if flush_top { 0.0 } else { inset };
    let origin_inset = if content.isFlipped() { top_inset } else { inset };
    let content_bounds = content.bounds();
    let bounds = NSRect::new(
        NSPoint::new(content_bounds.origin.x + inset, content_bounds.origin.y + origin_inset),
        NSSize::new(content_bounds.size.width - 2.0 * inset, content_bounds.size.height - inset - top_inset),
    );
    if !enabled || reduce_transparency() || bounds.size.width <= 0.0 || bounds.size.height <= 0.0 {
        if let Some(view) = existing {
            view.removeFromSuperview();
        }
        return false;
    }
    if existing.is_some() {
        return true;
    }

    let view = NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(main_thread), bounds);
    let dark_aqua = NSAppearance::appearanceNamed(unsafe { NSAppearanceNameDarkAqua });
    view.setAppearance(dark_aqua.as_deref());
    view.setIdentifier(Some(identifier));
    view.setMaterial(NSVisualEffectMaterial::Popover);
    view.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
    view.setState(NSVisualEffectState::Active);
    view.setMaskImage(Some(&card_mask()));
    view.setAutoresizingMask(
        NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable,
    );
    content.addSubview_positioned_relativeTo(&view, NSWindowOrderingMode::Below, None);
    true
}

fn card_mask() -> objc2::rc::Retained<NSImage> {
    let side = CARD_RADIUS * 2.0 + 1.0;
    let draw = RcBlock::new(|rect: NSRect| {
        NSColor::whiteColor().setFill();
        NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(rect, CARD_RADIUS, CARD_RADIUS)
            .fill();
        Bool::YES
    });
    let mask = NSImage::imageWithSize_flipped_drawingHandler(NSSize::new(side, side), false, &draw);
    // Keep the corners fixed when the center stretches to a different card size.
    mask.setCapInsets(NSEdgeInsets {
        top: CARD_RADIUS,
        left: CARD_RADIUS,
        bottom: CARD_RADIUS,
        right: CARD_RADIUS,
    });
    mask
}
