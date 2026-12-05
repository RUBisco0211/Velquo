//! Native window effects live outside the GPUI content/Metal rendering view.
use anyhow::{anyhow, ensure, Result};
use gpui_kit::{App, Pixels, Size, Styled, Window};
use objc2::ClassType as _;
use objc2::MainThreadOnly as _;
use objc2_app_kit::{
    NSAutoresizingMaskOptions, NSView, NSVisualEffectBlendingMode, NSVisualEffectMaterial,
    NSVisualEffectState, NSVisualEffectView, NSWindowOrderingMode,
};
use objc2_foundation::{NSObjectProtocol as _, NSSize};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

pub fn install_sidebar_vibrancy(window: &mut Window, cx: &mut App) -> Result<()> {
    let mtm = objc2::MainThreadMarker::new()
        .ok_or_else(|| anyhow!("Vibrancy requires the main thread"))?;
    let handle = HasWindowHandle::window_handle(&*window)?;
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return Err(anyhow!("Expected an AppKit window"));
    };
    // The raw handle is GPUI's Metal-backed NSView, not a WebView/container.
    // AppKit subviews appear above that view's own Metal layer, even when added
    // with Below. Install on the parent, explicitly behind the render view.
    let render_view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
    let container = unsafe { render_view.superview() }
        .ok_or_else(|| anyhow!("Missing render-view container"))?;
    let effect =
        NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(mtm), render_view.frame());
    effect.setMaterial(NSVisualEffectMaterial::Sidebar);
    effect.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
    effect.setState(NSVisualEffectState::FollowsWindowActiveState);
    // AppKit needs a fully opaque effect view to maintain backdrop sampling.
    // Keep the blur intact; content surfaces own their separate tint opacity.
    effect.setAlphaValue(1.);
    effect.setAutoresizingMask(
        NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable,
    );
    container.addSubview_positioned_relativeTo(
        &effect,
        NSWindowOrderingMode::Below,
        Some(render_view),
    );
    if let Err(error) = validate_sidebar_vibrancy(window) {
        effect.removeFromSuperview();
        return Err(error);
    }
    gpui_kit::base::Root::update(window, cx, |root, _, cx| {
        root.style().background = Some(gpui_kit::transparent_black().into());
        cx.notify();
    });
    Ok(())
}

/// Checks the real AppKit hierarchy, including the Metal content-view boundary.
/// Used by the native smoke example, not a mock platform test.
pub fn validate_sidebar_vibrancy(window: &Window) -> Result<()> {
    let handle = HasWindowHandle::window_handle(window)?;
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return Err(anyhow!("Expected an AppKit window"));
    };
    // GPUI owns this live GPUIView. The window borrow keeps it alive here.
    let render_view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
    ensure!(
        !render_view
            .subviews()
            .iter()
            .any(|view| view.isKindOfClass(NSVisualEffectView::class())),
        "Vibrancy is a child of the Metal render view and can obscure the entire UI"
    );
    let container = unsafe { render_view.superview() }
        .ok_or_else(|| anyhow!("Missing render-view container"))?;
    let siblings = container.subviews();
    let render_index = siblings
        .iter()
        .position(|view| std::ptr::eq(&*view, render_view))
        .ok_or_else(|| anyhow!("Missing render view"))?;
    let effect_index = siblings
        .iter()
        .position(|view| view.isKindOfClass(NSVisualEffectView::class()))
        .ok_or_else(|| anyhow!("Missing sibling vibrancy view"))?;
    ensure!(
        effect_index < render_index,
        "Vibrancy must be behind the render view"
    );
    ensure!(
        (siblings.objectAtIndex(effect_index).alphaValue() - 1.).abs() < 0.001,
        "Vibrancy alpha must stay at 1; reducing it can disable native backdrop blur"
    );
    Ok(())
}

/// Restore a window that was minimized before bringing it to the front.
pub fn restore_window(window: &Window) -> Result<()> {
    let handle = HasWindowHandle::window_handle(window)?;
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return Err(anyhow!("Expected an AppKit window"));
    };
    let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
    let native = view
        .window()
        .ok_or_else(|| anyhow!("Missing native window"))?;
    if native.isMiniaturized() {
        native.deminiaturize(None);
    }
    Ok(())
}

/// Caps how far the user can drag the window open. Every page is composed for a
/// compact window, so stretching it across a display is never wanted.
pub fn limit_window_max_size(window: &Window, max: Size<Pixels>) -> Result<()> {
    let _mtm = objc2::MainThreadMarker::new()
        .ok_or_else(|| anyhow!("Window sizing requires the main thread"))?;
    let handle = HasWindowHandle::window_handle(window)?;
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return Err(anyhow!("Expected an AppKit window"));
    };
    let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
    let native = view
        .window()
        .ok_or_else(|| anyhow!("Missing native window"))?;
    native.setContentMaxSize(NSSize::new(
        f64::from(max.width.as_f32()),
        f64::from(max.height.as_f32()),
    ));
    Ok(())
}

pub fn native_window_number(window: &Window) -> Result<isize> {
    let handle = HasWindowHandle::window_handle(window)?;
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return Err(anyhow!("Expected an AppKit window"));
    };
    let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
    Ok(view
        .window()
        .ok_or_else(|| anyhow!("Missing native window"))?
        .windowNumber())
}
