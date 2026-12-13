//! Native WKWebView resize regression; no network navigation or daemon required.
//! cargo run -p digger-desktop --example browser_resize_probe
//! --without-resize-layout is a negative control and must fail its bounds check.
#[cfg(target_os = "macos")]
mod native {
    use bytehost_chrome::{ShellModel, ShellMsg, Side};
    use bytehost_desktop::web_child::WebTabSpec;
    use digger_desktop::{
        adapters::browser_native::{BrowserNative, Desired, Event, ResizeLayout, Sidebar},
        adapters::browser_scope::BrowserScope,
        shell,
    };
    use iced::{
        Task,
        window::{self, raw_window_handle::*},
    };
    use objc2::{MainThreadMarker, MainThreadOnly};
    use objc2_app_kit::{NSApplication, NSBackingStoreType, NSView, NSWindow, NSWindowStyleMask};
    use objc2_foundation::{NSPoint, NSRect, NSSize};

    struct Handle<'a>(&'a NSView);
    impl HasWindowHandle for Handle<'_> {
        fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
            Ok(unsafe {
                WindowHandle::borrow_raw(RawWindowHandle::AppKit(AppKitWindowHandle::new(
                    std::ptr::NonNull::from(self.0).cast(),
                )))
            })
        }
    }
    impl HasDisplayHandle for Handle<'_> {
        fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
            Ok(unsafe {
                DisplayHandle::borrow_raw(RawDisplayHandle::AppKit(AppKitDisplayHandle::new()))
            })
        }
    }

    fn drive(task: Task<Event>, handle: &dyn window::Window) -> Vec<Event> {
        use iced::futures::StreamExt;
        iced::futures::executor::block_on(async {
            let mut output = vec![];
            if let Some(mut stream) = iced_runtime::task::into_stream(task) {
                while let Some(action) = stream.next().await {
                    match action {
                        iced_runtime::Action::Window(iced_runtime::window::Action::Run(_, run)) => {
                            run(handle)
                        }
                        iced_runtime::Action::Output(Event::Failed(_, error)) => {
                            panic!("native sync: {error}")
                        }
                        iced_runtime::Action::Output(event) => output.push(event),
                        _ => panic!("unexpected probe action"),
                    }
                }
            }
            output
        })
    }

    pub fn run() {
        let mtm = MainThreadMarker::new().unwrap();
        let _app = NSApplication::sharedApplication(mtm);
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                NSRect::new(NSPoint::new(100., 100.), NSSize::new(1200., 800.)),
                NSWindowStyleMask::Titled
                    | NSWindowStyleMask::Closable
                    | NSWindowStyleMask::Resizable
                    | NSWindowStyleMask::FullSizeContentView,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        unsafe { window.setReleasedWhenClosed(false) };
        let content = window.contentView().unwrap();
        let handle = Handle(&content);
        let id = window::Id::unique();
        let mut browser = BrowserNative::new();
        let mut checks = 0;
        for side in [Side::Left, Side::Right] {
            for maximized in [false, true] {
                for sidebar in [
                    None,
                    Some(Sidebar {
                        preferred_width: 280.,
                        mirrored: false,
                    }),
                    Some(Sidebar {
                        preferred_width: 280.,
                        mirrored: true,
                    }),
                ] {
                    let panels = if side == Side::Left {
                        [shell::browser_id(), shell::agent_id()]
                    } else {
                        [shell::agent_id(), shell::browser_id()]
                    };
                    let mut model = ShellModel::new(
                        [vec![panels[0].clone()], vec![panels[1].clone()]],
                        panels,
                        500.,
                        (1200., 800.),
                    )
                    .unwrap();
                    if maximized {
                        let _ = shell::update(&mut model, ShellMsg::Maximize(side));
                    }
                    let layout = ResizeLayout {
                        shell: model,
                        panel: shell::browser_id(),
                        metrics: bytehost_chrome::metrics_from_theme(),
                        padding: iced::Padding::new(8.),
                        above: 30.,
                        sidebar,
                        corner_radius: if maximized { 0. } else { 7. },
                    };
                    let size = content.bounds().size;
                    let desired = Desired {
                        scope: Some(BrowserScope::Project(1)),
                        shown: true,
                        overlay_open: false,
                        rect: layout.rect(size.width as f32, size.height as f32).unwrap(),
                        tabs: vec![WebTabSpec {
                            id: 1,
                            url: "about:blank".into(),
                            visible: true,
                        }],
                        resize_layout: Some(layout.clone()),
                    };
                    if checks == 0 {
                        // Execute an older task after a newer one, and change
                        // native size before either task gets to run.
                        let old = browser.sync(id, desired.clone());
                        let mut newer = desired.clone();
                        newer.resize_layout.as_mut().unwrap().padding.left += 19.;
                        let expected_layout = newer.resize_layout.clone().unwrap();
                        let new = browser.sync(id, newer);
                        window.setFrame_display(
                            NSRect::new(NSPoint::new(100., 100.), NSSize::new(1000., 700.)),
                            false,
                        );
                        drive(new, &handle);
                        drive(old, &handle);
                        let expected = expected_layout.rect(1000., 700.).unwrap();
                        let actual = drive(browser.probe(id, 1), &handle)
                            .into_iter()
                            .find_map(|event| match event {
                                Event::Probed(_, _, p) => p.bounds,
                                _ => None,
                            })
                            .unwrap();
                        assert!(
                            (actual.0 - expected.x).abs() <= 1.01,
                            "stale task overwrote the latest target: {actual:?} vs {expected:?}"
                        );
                        assert!(
                            (actual.3 - expected.height).abs() <= 1.01,
                            "queued task used an old native size"
                        );
                    }
                    let mut desired = desired;
                    if std::env::args().any(|arg| arg == "--without-resize-layout") {
                        desired.resize_layout = None;
                    }
                    drive(browser.sync(id, desired), &handle);
                    for (w, h) in [
                        (1000., 700.),
                        (1500., 900.),
                        (760., 600.),
                        (1300., 640.),
                        (1200., 800.),
                    ] {
                        window.setFrame_display(
                            NSRect::new(NSPoint::new(100., 100.), NSSize::new(w, h)),
                            false,
                        );
                        // No iced resize message or queued sync is delivered here.
                        let expected = layout.rect(w as f32, h as f32).unwrap();
                        let events = drive(browser.probe(id, 1), &handle);
                        let actual = events
                            .into_iter()
                            .find_map(|event| match event {
                                Event::Probed(_, _, p) => {
                                    assert!(p.visible);
                                    p.bounds.map(|(x, y, width, height)| {
                                        bytehost_core::LogicalRect {
                                            x,
                                            y,
                                            width,
                                            height,
                                        }
                                    })
                                }
                                _ => None,
                            })
                            .unwrap();
                        for (a, e) in [
                            (actual.x, expected.x),
                            (actual.y, expected.y),
                            (actual.width, expected.width),
                            (actual.height, expected.height),
                        ] {
                            assert!(
                                (a - e).abs() <= 1.01,
                                "{side:?}, max={maximized}, sidebar={sidebar:?}, window={w}x{h}, actual={actual:?}, expected={expected:?}"
                            );
                        }
                        assert!(actual.y > byteui::theme::geometry::top_bar_height() as f64);
                        assert!(actual.y + actual.height <= h + 1.);
                        checks += 1;
                    }
                }
            }
        }
        drive(
            browser.sync(
                id,
                Desired {
                    scope: None,
                    shown: false,
                    overlay_open: false,
                    rect: bytehost_core::LogicalRect {
                        x: 0.,
                        y: 0.,
                        width: 1.,
                        height: 1.,
                    },
                    tabs: vec![],
                    resize_layout: None,
                },
            ),
            &handle,
        );
        window.close();
        println!("PASS: {checks} WKWebView resizes without delivering iced resize messages");
    }
}
#[cfg(target_os = "macos")]
fn main() {
    native::run();
}
#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("browser_resize_probe requires macOS");
}
