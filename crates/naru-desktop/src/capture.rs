//! The whiteboard pen's pixels (task 2984): what is under the ink.
//!
//! A web board (html, image, template, ...) is a native WKWebView that covers
//! GPUI content in its bounds (gpui-pre), so ink cannot be painted over it.
//! While the pen is on, or the board holds ink, the screen shows a **still**
//! of the web view instead ([`web_snapshot`], WebKit's own
//! `takeSnapshotWithConfiguration:`) and draws the ink over that; the still is
//! also what the flattened PNG is drawn on.
//!
//! A markdown board is drawn by GPUI itself, with the ink over it. Its
//! flatten reads the window's own pixels under the board ([`window_area_png`],
//! `CGWindowListCreateImage` of this process's window, looked up at run time:
//! the macOS SDK marks it obsolete, but it still answers for a process's own
//! window). Anything that fails here answers `None`/`Err` and the caller falls
//! back to the caption sheet the web uses for an html board.

use gpui::{Bounds, Pixels, Window};

/// A web view's still: the snapshot's TIFF (decoded off the main thread by
/// [`tiff_to_png`]) and its size in points, which is the view's.
pub struct Snap {
    pub tiff: Vec<u8>,
    pub width: f32,
    pub height: f32,
}

/// A TIFF as a PNG, with its pixel size.
pub fn tiff_to_png(tiff: &[u8]) -> Result<(Vec<u8>, u32, u32), String> {
    let image = image::load_from_memory_with_format(tiff, image::ImageFormat::Tiff)
        .map_err(|e| format!("the snapshot could not be read: {e}"))?;
    let (w, h) = (image.width(), image.height());
    let mut png = Vec::new();
    image
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .map_err(|e| format!("the snapshot could not be encoded: {e}"))?;
    Ok((png, w, h))
}

/// Asks the web view for a still of what it shows; `done` runs on the main
/// thread with the answer.
#[cfg(target_os = "macos")]
pub fn web_snapshot(web: &wry::WebView, done: impl FnOnce(Result<Snap, String>) + 'static) {
    use block2::RcBlock;
    use objc2_app_kit::NSImage;
    use objc2_foundation::NSError;
    use std::cell::RefCell;
    use wry::WebViewExtMacOS;

    let done = RefCell::new(Some(done));
    let block = RcBlock::new(move |image: *mut NSImage, error: *mut NSError| {
        let Some(done) = done.borrow_mut().take() else {
            return;
        };
        // SAFETY: WebKit hands the block a valid (possibly nil) NSImage and
        // NSError for the duration of the call.
        let answer = match unsafe { image.as_ref() } {
            Some(image) => {
                let size = image.size();
                match image.TIFFRepresentation() {
                    Some(data) => Ok(Snap {
                        tiff: data.to_vec(),
                        width: size.width as f32,
                        height: size.height as f32,
                    }),
                    None => Err("the snapshot has no pixels".to_string()),
                }
            }
            None => Err(match unsafe { error.as_ref() } {
                Some(e) => format!("the snapshot failed: {}", e.localizedDescription()),
                None => "the snapshot failed".to_string(),
            }),
        };
        done(answer);
    });
    let view = web.webview();
    // SAFETY: called on the main thread (GPUI's), where the view lives; a nil
    // configuration snapshots the view's visible bounds.
    unsafe { view.takeSnapshotWithConfiguration_completionHandler(None, &block) };
}

#[cfg(not(target_os = "macos"))]
pub fn web_snapshot(_: &wry::WebView, done: impl FnOnce(Result<Snap, String>) + 'static) {
    done(Err("no snapshot on this platform".to_string()));
}

/// The window's own pixels inside `area` (window coordinates, as GPUI lays
/// out), as a PNG at the screen's scale. `None` when the window cannot be
/// read.
#[cfg(target_os = "macos")]
pub fn window_area_png(window: &Window, area: Bounds<Pixels>) -> Option<Vec<u8>> {
    use objc2_app_kit::NSView;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::ffi::c_void;

    type CreateImage = unsafe extern "C" fn(CgRect, u32, u32, u32) -> *const c_void;
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CgRect {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
    }
    unsafe extern "C" {
        fn dlsym(handle: *mut c_void, symbol: *const std::ffi::c_char) -> *mut c_void;
        fn CGImageGetWidth(image: *const c_void) -> usize;
        fn CGImageGetHeight(image: *const c_void) -> usize;
        fn CGImageGetBytesPerRow(image: *const c_void) -> usize;
        fn CGImageGetBitsPerPixel(image: *const c_void) -> usize;
        fn CGImageGetBitmapInfo(image: *const c_void) -> u32;
        fn CGImageGetDataProvider(image: *const c_void) -> *const c_void;
        fn CGDataProviderCopyData(provider: *const c_void) -> *const c_void;
        fn CFDataGetBytePtr(data: *const c_void) -> *const u8;
        fn CFDataGetLength(data: *const c_void) -> isize;
        fn CFRelease(cf: *const c_void);
    }
    const RTLD_DEFAULT: *mut c_void = -2isize as *mut c_void;
    const INCLUDING_WINDOW: u32 = 1 << 3;
    const IGNORE_FRAMING: u32 = 1 << 0;
    const NULL_RECT: CgRect = CgRect {
        x: f64::INFINITY,
        y: f64::INFINITY,
        w: 0.0,
        h: 0.0,
    };

    let RawWindowHandle::AppKit(handle) = HasWindowHandle::window_handle(window).ok()?.as_raw()
    else {
        return None;
    };
    // SAFETY: the handle's view is the window's live content view, used on
    // the main thread inside this call only.
    let view: &NSView = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
    let ns_window = view.window()?;
    let frame = ns_window.frame();
    let content = view.frame();
    // GPUI's coordinates start at the content view's top left; the image
    // starts at the window frame's (a title bar, if any, above the content).
    let top = (frame.size.height - content.size.height).max(0.0);

    // SAFETY: a symbol lookup by name; a missing one is null.
    let create = unsafe { dlsym(RTLD_DEFAULT, c"CGWindowListCreateImage".as_ptr()) };
    if create.is_null() {
        return None;
    }
    // SAFETY: the symbol has this C signature (CGWindowListCreateImage).
    let create: CreateImage = unsafe { std::mem::transmute(create) };
    let number = ns_window.windowNumber() as u32;
    // SAFETY: a Create call: the image is ours to release (below).
    let image = unsafe { create(NULL_RECT, INCLUDING_WINDOW, number, IGNORE_FRAMING) };
    if image.is_null() {
        return None;
    }
    let read = || -> Option<Vec<u8>> {
        // SAFETY: `image` is a live CGImage; the copied data is released
        // before returning.
        unsafe {
            let (w, h) = (CGImageGetWidth(image), CGImageGetHeight(image));
            let (row, bpp) = (CGImageGetBytesPerRow(image), CGImageGetBitsPerPixel(image));
            if w == 0 || h == 0 || bpp != 32 || frame.size.width <= 0.0 {
                return None;
            }
            // kCGImageAlphaPremultipliedFirst | kCGBitmapByteOrder32Little =
            // BGRA in memory, the window server's usual answer; anything else
            // is read as RGBA.
            let info = CGImageGetBitmapInfo(image);
            let bgra = info & 0x7000 == 0x2000;
            let data = CGDataProviderCopyData(CGImageGetDataProvider(image));
            if data.is_null() {
                return None;
            }
            let len = CFDataGetLength(data) as usize;
            let bytes = std::slice::from_raw_parts(CFDataGetBytePtr(data), len);
            let scale = w as f64 / frame.size.width;
            let x0 = (f64::from(area.origin.x) * scale).round().max(0.0) as usize;
            let y0 = ((f64::from(area.origin.y) + top) * scale).round().max(0.0) as usize;
            let cw =
                ((f64::from(area.size.width) * scale).round() as usize).min(w.saturating_sub(x0));
            let ch =
                ((f64::from(area.size.height) * scale).round() as usize).min(h.saturating_sub(y0));
            let mut out = image::RgbaImage::new(cw.max(1) as u32, ch.max(1) as u32);
            for y in 0..ch {
                for x in 0..cw {
                    let at = (y0 + y) * row + (x0 + x) * 4;
                    let Some(px) = bytes.get(at..at + 4) else {
                        continue;
                    };
                    let rgba = if bgra {
                        [px[2], px[1], px[0], 255]
                    } else {
                        [px[0], px[1], px[2], 255]
                    };
                    out.put_pixel(x as u32, y as u32, image::Rgba(rgba));
                }
            }
            CFRelease(data);
            if cw == 0 || ch == 0 {
                return None;
            }
            let mut png = Vec::new();
            out.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
                .ok()?;
            Some(png)
        }
    };
    let png = read();
    // SAFETY: released once, after the last read.
    unsafe { CFRelease(image) };
    png
}

#[cfg(not(target_os = "macos"))]
pub fn window_area_png(_: &Window, _: Bounds<Pixels>) -> Option<Vec<u8>> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tiff_becomes_a_png_of_the_same_size() {
        let mut tiff = Vec::new();
        image::RgbaImage::from_pixel(3, 2, image::Rgba([10, 20, 30, 255]))
            .write_to(
                &mut std::io::Cursor::new(&mut tiff),
                image::ImageFormat::Tiff,
            )
            .unwrap();
        let (png, w, h) = tiff_to_png(&tiff).unwrap();
        assert_eq!((w, h), (3, 2));
        assert!(png.starts_with(b"\x89PNG"));
        assert!(tiff_to_png(b"not a tiff").is_err());
    }
}
