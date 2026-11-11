//! Native main-thread regression probe. Run on a macOS GUI session with:
//! cargo run -p digger-desktop --example traffic_lights_probe
//! No daemon or user settings are opened or changed.
//! Pass --without-guard for a negative control (must fail the position assertion).

#[cfg(target_os = "macos")]
#[allow(dead_code)]
#[path = "../src/adapters/traffic_lights.rs"]
mod traffic_lights;

#[cfg(target_os = "macos")]
fn main() {
    use objc2::{MainThreadMarker, MainThreadOnly};
    use objc2_app_kit::{
        NSApplication, NSBackingStoreType, NSWindow, NSWindowButton, NSWindowStyleMask,
    };
    use objc2_foundation::{NSPoint, NSRect, NSSize};

    let mtm = MainThreadMarker::new().expect("main thread");
    let _app = NSApplication::sharedApplication(mtm);
    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            NSRect::new(NSPoint::new(100., 100.), NSSize::new(900., 600.)),
            NSWindowStyleMask::Titled
                | NSWindowStyleMask::Closable
                | NSWindowStyleMask::Miniaturizable
                | NSWindowStyleMask::Resizable
                | NSWindowStyleMask::FullSizeContentView,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    unsafe { window.setReleasedWhenClosed(false) };
    window.setTitlebarAppearsTransparent(true);
    let content = window.contentView().expect("content view");
    if !std::env::args().any(|arg| arg == "--without-guard") {
        traffic_lights::install_for_window(&window, &content);
        traffic_lights::install_for_window(&window, &content);
    }
    let buttons = [
        NSWindowButton::CloseButton,
        NSWindowButton::MiniaturizeButton,
        NSWindowButton::ZoomButton,
    ];
    for i in 0..120 {
        // Disturb the frame first: only a synchronous notification callback can
        // correct it before setFrame returns (no iced or AppKit event loop runs).
        for kind in buttons {
            let button = window.standardWindowButton(kind).unwrap();
            let mut origin = button.frame().origin;
            origin.y += 5.;
            button.setFrameOrigin(origin);
        }
        let width = 901. + (i % 17) as f64 * 3.;
        let height = 601. + (i % 23) as f64 * 5.;
        window.setFrame_display(
            NSRect::new(NSPoint::new(100., 100.), NSSize::new(width, height)),
            false,
        );
        for kind in buttons {
            let button = window.standardWindowButton(kind).unwrap();
            let parent = unsafe { button.superview() }.unwrap();
            let rect = content.convertRect_fromView(button.frame(), Some(&parent));
            let top = if content.isFlipped() {
                rect.origin.y - content.bounds().origin.y
            } else {
                content.bounds().origin.y + content.bounds().size.height
                    - rect.origin.y
                    - rect.size.height
            };
            let expected =
                (byteui::theme::geometry::top_bar_height() as f64 - rect.size.height) / 2.;
            assert!(
                (top - expected).abs() < 0.01,
                "resize {i}: top {top}, expected {expected}"
            );
        }
    }
    window.close();
    println!("PASS: 120 native resizes; all three buttons centered before returning");
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("traffic_lights_probe requires macOS");
}
