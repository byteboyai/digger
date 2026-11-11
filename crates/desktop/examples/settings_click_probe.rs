//! Native titlebar drag-guard regression for the settings button.
//! cargo run -p digger-desktop --example settings_click_probe
#[cfg(target_os = "macos")]
fn main() {
    use bytehost_desktop::HostMessage;
    use digger_desktop::product::{Msg, ProductShell, update_host};
    use iced::window::raw_window_handle::*;
    use objc2::{
        ClassType, MainThreadMarker, msg_send,
        rc::Retained,
        runtime::{Bool, ClassBuilder},
    };
    use objc2_app_kit::NSView;

    let data = tempfile::tempdir().unwrap();
    // No other threads exist yet; isolate all product state for this probe.
    unsafe {
        std::env::set_var("DIGGER_DATA_DIR", data.path());
    }
    let _mtm = MainThreadMarker::new().unwrap();
    let class = ClassBuilder::new(c"DiggerSettingsClickProbe", NSView::class())
        .unwrap()
        .register();
    let content: Retained<NSView> = unsafe { msg_send![class, new] };
    struct Handle<'a>(&'a NSView);
    impl HasWindowHandle for Handle<'_> {
        fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
            // The native view is retained throughout this probe.
            Ok(unsafe {
                WindowHandle::borrow_raw(RawWindowHandle::AppKit(AppKitWindowHandle::new(
                    std::ptr::NonNull::from(self.0).cast(),
                )))
            })
        }
    }
    bytehost_chrome::platform_macos::set_topbar_control_hovered(false);
    bytehost_chrome::platform_macos::install_topbar_drag_guard(&Handle(&content));
    let can_drag = || {
        let value: Bool = unsafe { msg_send![&*content, mouseDownCanMoveWindow] };
        value.as_bool()
    };
    let mut shell = ProductShell::new();
    assert!(can_drag(), "empty titlebar permits native dragging");
    let _ = update_host(
        &mut shell,
        HostMessage::Product(Msg::SettingsButtonHover(true)),
    );
    assert!(
        !can_drag(),
        "settings clicks must reach iced instead of starting native window dragging"
    );
    let _ = update_host(
        &mut shell,
        HostMessage::Product(Msg::Projects(
            digger_desktop::projects::Message::HoverEnter(7),
        )),
    );
    let _ = update_host(
        &mut shell,
        HostMessage::Product(Msg::Projects(
            digger_desktop::projects::Message::HoverLeave(7),
        )),
    );
    assert!(
        !can_drag(),
        "a late tab exit cannot override the hovered gear"
    );
    let _ = update_host(
        &mut shell,
        HostMessage::Product(Msg::Projects(
            digger_desktop::projects::Message::HoverEnter(7),
        )),
    );
    let _ = update_host(
        &mut shell,
        HostMessage::Product(Msg::SettingsButtonHover(false)),
    );
    assert!(
        !can_drag(),
        "leaving the gear cannot override a hovered tab"
    );
    let _ = update_host(
        &mut shell,
        HostMessage::Product(Msg::Projects(
            digger_desktop::projects::Message::HoverLeave(7),
        )),
    );
    assert!(
        can_drag(),
        "leaving all controls restores empty-titlebar dragging"
    );
    println!("PASS: settings and tab hover states correctly control native click delivery");
}
#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("settings_click_probe requires macOS");
}
