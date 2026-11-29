//! Fit the main window to Windows text scaling and the monitor work area.
//!
//! The main window starts at its configured size, with a minimum page size of 960 by 640
//! CSS pixels. It can then grow or maximize. Two Windows settings can reduce the available
//! page space:
//!
//! - Accessibility text scaling enlarges WebView2 content in addition to display scaling,
//!   while the window follows display scaling alone. At 160% text size, a 960px window
//!   leaves only 600 CSS pixels for the page.
//! - A small monitor at high display scaling may not fit the minimum window size.
//!
//! At startup, grow the initial window with the content scale and reduce WebView zoom if
//! necessary to fit the work area. This runs only once; changing text size requires a restart.
//!
//! Windows such as the island that position themselves using display scaling use
//! `ignore_text_scale` instead.

/// Main-window dimensions in CSS pixels, read from tauri.conf.json.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq)]
struct Design {
    width: f64,
    height: f64,
    min_height: f64,
}

/// Fitted window dimensions in physical pixels and the WebView zoom factor.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq)]
struct Fit {
    /// One if the page fits the work area, otherwise less than one.
    zoom: f64,
    width: f64,
    height: f64,
    min_height: f64,
}

/// Compute initial window dimensions from the content scale and monitor work area.
///
/// - `raster`: physical pixels per CSS pixel at WebView zoom 1 (display scale times text scale).
/// - `work_area`: monitor work-area width and height in physical pixels.
///
/// Preserve the design page width and minimum height while keeping the initial window
/// within the work area. These dimensions do not impose a maximum on later resizing.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn fit(design: Design, raster: f64, work_area: (f64, f64)) -> Fit {
    let zoom = (work_area.0 / (design.width * raster))
        .min(work_area.1 / (design.min_height * raster))
        .min(1.0);
    // Physical pixels per CSS pixel after applying the fitted zoom.
    let px = raster * zoom;
    Fit {
        zoom,
        width: design.width * px,
        height: (design.height * px).min(work_area.1),
        min_height: design.min_height * px,
    }
}

/// 缩放为 1 时，WebView2 把一个 CSS 像素画成多少物理像素（显示缩放 × 文本大小）。
/// 这是页面实际被放大的倍数，比自己去读系统设置可靠。
#[cfg(target_os = "windows")]
fn rasterization_scale(window: &tauri::WebviewWindow) -> Option<f64> {
    let (tx, rx) = std::sync::mpsc::channel();
    let sent = window.with_webview(move |pw| unsafe {
        use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Controller3;
        use windows_core::Interface;

        let mut raster = 0.0;
        let read = pw
            .controller()
            .cast::<ICoreWebView2Controller3>()
            .and_then(|c| c.RasterizationScale(&mut raster));
        let _ = tx.send(read.map(|()| raster));
    });
    match sent.map(|()| rx.recv()) {
        Ok(Ok(Ok(raster))) => Some(raster),
        other => {
            log::warn!("读不到 WebView2 的放大倍数: {other:?}");
            None
        }
    }
}

/// Before showing the main window, fit its initial size, minimum size and zoom to the
/// work area. Do not set a maximum size: later resizing and maximization must remain free.
#[cfg(target_os = "windows")]
pub fn fit_main_window(window: &tauri::WebviewWindow) {
    use tauri::{LogicalSize, Manager, PhysicalPosition};

    let Some(design) = window
        .app_handle()
        .config()
        .app
        .windows
        .iter()
        .find(|c| c.label == window.label())
        .and_then(|c| {
            Some(Design {
                width: c.width,
                height: c.height,
                min_height: c.min_height?,
            })
        })
    else {
        log::warn!("Main window has no configured minimum height; skipping window fitting");
        return;
    };

    let Some(raster) = rasterization_scale(window) else {
        return;
    };
    let (Ok(Some(monitor)), Ok(scale), Ok(outer), Ok(inner)) = (
        window.current_monitor(),
        window.scale_factor(),
        window.outer_position(),
        window.inner_position(),
    ) else {
        log::warn!("读不到主窗口所在的屏幕，跳过窗口适配");
        return;
    };
    let area = monitor.work_area();
    let f = fit(
        design,
        raster,
        (area.size.width as f64, area.size.height as f64),
    );

    // Logical sizes let tao preserve the page dimensions when moving between display scales.
    let logical = |h: f64| LogicalSize::new(f.width / scale, h / scale);
    let _ = window.set_min_size(Some(logical(f.min_height)));
    let _ = window.set_size(logical(f.height));
    let _ = window.set_zoom(f.zoom);

    // Keep the page inside the work area after growing the window. Account for the invisible
    // resize border by fitting the inner position, then translating back to the outer position.
    let fit_in = |pos: i32, start: i32, len: u32, size: f64| {
        pos.min(start + len as i32 - size.ceil() as i32).max(start)
    };
    let x = fit_in(inner.x, area.position.x, area.size.width, f.width);
    let y = fit_in(inner.y, area.position.y, area.size.height, f.height);
    if (x, y) != (inner.x, inner.y) {
        let _ = window.set_position(PhysicalPosition::new(
            outer.x + x - inner.x,
            outer.y + y - inner.y,
        ));
    }

    log::info!(
        "主窗口适配：内容放大 {raster:.3} 倍（显示缩放 {scale}），WebView 缩放 {:.3}，窗口 {:.0}×{:.0} 物理像素",
        f.zoom,
        f.width,
        f.height
    );
}

/// 其它平台：no-op（文本大小和工作区的问题只在 Windows + WebView2 上有）。
#[cfg(not(target_os = "windows"))]
pub fn fit_main_window(_window: &tauri::WebviewWindow) {}

/// 岛这种自己按显示缩放摆位置、算大小的窗口：让内容也只按显示缩放放大，不跟着「文本大小」
/// 变大。否则页面量出来的尺寸乘上显示缩放后比实际画出来的小，内容会被窗口裁掉。
#[cfg(target_os = "windows")]
pub fn ignore_text_scale(window: &tauri::WebviewWindow) {
    if let (Some(raster), Ok(scale)) = (rasterization_scale(window), window.scale_factor()) {
        let _ = window.set_zoom(scale / raster);
    }
}

#[cfg(test)]
mod tests {
    use super::{fit, Design};

    /// Main-window dimensions from tauri.conf.json.
    const MAIN: Design = Design {
        width: 960.0,
        height: 720.0,
        min_height: 640.0,
    };

    /// 页面的 CSS 尺寸：（宽, 默认高, 最小高）
    fn page(raster: f64, work_area: (f64, f64)) -> (f64, f64, f64) {
        let f = fit(MAIN, raster, work_area);
        let px = raster * f.zoom;
        // 窗口的宽和最小高度都放得进工作区
        assert!(f.width <= work_area.0 + 1e-6);
        assert!(f.min_height <= work_area.1 + 1e-6);
        assert!(f.height <= work_area.1 + 1e-6);
        (f.width / px, f.height / px, f.min_height / px)
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6
    }

    // 2560x1440 at 125% display scaling and 100% text size preserves the configured size.
    #[test]
    fn window_keeps_its_size_without_text_scaling() {
        let f = fit(MAIN, 1.25, (2560.0, 1380.0));
        assert_eq!(f.zoom, 1.0);
        assert!(close(f.width, 1200.0) && close(f.height, 900.0));
        assert!(close(f.min_height, 800.0));
    }

    // 同一块屏幕，文本大小 125%：窗口变成 1500×1125，页面仍是 960×720
    #[test]
    fn window_grows_with_text_size_and_page_keeps_the_design_size() {
        let f = fit(MAIN, 1.25 * 1.25, (2560.0, 1380.0));
        assert_eq!(f.zoom, 1.0);
        assert!(close(f.width, 1500.0) && close(f.height, 1125.0));
        let (w, h, _) = page(1.25 * 1.25, (2560.0, 1380.0));
        assert!(close(w, 960.0) && close(h, 720.0));
    }

    // 文本大小 160%：默认高度要 1440，工作区只有 1380 高，用满工作区
    #[test]
    fn default_height_is_capped_to_the_work_area() {
        let f = fit(MAIN, 2.0, (2560.0, 1380.0));
        assert_eq!(f.zoom, 1.0);
        assert!(close(f.width, 1920.0) && close(f.height, 1380.0));
        let (w, h, min_h) = page(2.0, (2560.0, 1380.0));
        assert!(close(w, 960.0) && close(h, 690.0) && close(min_h, 640.0));
    }

    // 文本大小 225%：最小高度要 1800，工作区只有 1380 高，缩小 WebView 补上
    #[test]
    fn webview_zooms_out_when_the_screen_is_too_small() {
        let f = fit(MAIN, 1.25 * 2.25, (2560.0, 1380.0));
        assert!(close(f.zoom, 1380.0 / 1800.0));
        let (w, h, min_h) = page(1.25 * 2.25, (2560.0, 1380.0));
        assert!(close(w, 960.0) && close(h, 640.0) && close(min_h, 640.0));
    }

    // 显示缩放很高的小屏幕：窗口放得下，页面仍是设计尺寸
    #[test]
    fn small_screens_at_high_display_scale_fit() {
        // 1920×1080 开 175%，文本大小 100%：工作区逻辑高度只有 569，放不下 640
        let (w, h, min_h) = page(1.75, (1920.0, 996.0));
        assert!(close(w, 960.0) && close(h, 640.0) && close(min_h, 640.0));
        // 1366×768 开 125%
        let (w, _, min_h) = page(1.25, (1366.0, 708.0));
        assert!(close(w, 960.0) && close(min_h, 640.0));
    }

    // 1080×1920 竖屏开 125%：逻辑宽度只有 864，放不下 960，按宽度缩小
    #[test]
    fn portrait_screen_is_limited_by_width() {
        let f = fit(MAIN, 1.25, (1080.0, 1860.0));
        assert!(close(f.zoom, 0.9) && close(f.width, 1080.0));
        let (w, h, _) = page(1.25, (1080.0, 1860.0));
        assert!(close(w, 960.0) && close(h, 720.0));
    }
}
