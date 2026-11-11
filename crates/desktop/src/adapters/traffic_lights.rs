//! Keep titlebar positioning in AppKit's resize delivery, before the next paint.
//! Sending a window::run task for every iced Resized event lets the system and
//! product positions alternate during live resize.

use block2::RcBlock;
use objc2::rc::{Retained, Weak};
use objc2::runtime::ProtocolObject;
use objc2_app_kit::{
    NSView, NSWindow, NSWindowDidEnterFullScreenNotification,
    NSWindowDidExitFullScreenNotification, NSWindowDidResizeNotification,
    NSWindowWillCloseNotification,
};
use objc2_foundation::{NSNotificationCenter, NSObjectProtocol, NSOperationQueue};
use std::{cell::RefCell, collections::HashMap};

struct Observers(Vec<Retained<ProtocolObject<dyn NSObjectProtocol>>>);

impl Drop for Observers {
    fn drop(&mut self) {
        let center = NSNotificationCenter::defaultCenter();
        for token in &self.0 {
            // SAFETY: these are the tokens returned by this notification center.
            unsafe { center.removeObserver((**token).as_ref()) };
        }
    }
}

thread_local! {
    static OBSERVERS: RefCell<HashMap<usize, Observers>> = RefCell::new(HashMap::new());
}

// Adapt the live, borrowed content view to the shared chrome positioning API.
struct ViewHandle<'a>(&'a NSView);

impl iced::window::raw_window_handle::HasWindowHandle for ViewHandle<'_> {
    fn window_handle(
        &self,
    ) -> Result<
        iced::window::raw_window_handle::WindowHandle<'_>,
        iced::window::raw_window_handle::HandleError,
    > {
        use iced::window::raw_window_handle::{AppKitWindowHandle, RawWindowHandle, WindowHandle};
        let view = std::ptr::NonNull::from(self.0).cast();
        // SAFETY: the handle is borrowed from a live NSView on the AppKit thread.
        Ok(unsafe {
            WindowHandle::borrow_raw(RawWindowHandle::AppKit(AppKitWindowHandle::new(view)))
        })
    }
}

fn center(content: &NSView) {
    bytehost_chrome::platform_macos::center_traffic_lights(
        &ViewHandle(content),
        byteui::theme::geometry::top_bar_height(),
    );
}

pub(crate) fn install(window: &dyn iced::window::Window) {
    use iced::window::raw_window_handle::RawWindowHandle;
    assert!(objc2::MainThreadMarker::new().is_some());
    let Ok(handle) = window.window_handle() else {
        return;
    };
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return;
    };
    // SAFETY: window::run lends the window's live content view on the main thread.
    let content = unsafe { &*(handle.ns_view.as_ptr() as *const NSView) };
    let Some(window) = content.window() else {
        return;
    };
    install_for_window(&window, content);
}

pub(crate) fn install_for_window(window: &NSWindow, content: &NSView) {
    assert!(objc2::MainThreadMarker::new().is_some());
    let key = std::ptr::from_ref(window) as usize;
    OBSERVERS.with(|observers| {
        let mut observers = observers.borrow_mut();
        if observers.contains_key(&key) {
            return;
        }
        let center = NSNotificationCenter::defaultCenter();
        let fullscreen_content = Weak::new(content);
        let content = Weak::new(content);
        let resize = RcBlock::new(move |_| {
            if let Some(content) = content.load() {
                self::center(&content);
            }
        });
        let close = RcBlock::new(move |_| {
            OBSERVERS.with(|observers| {
                observers.borrow_mut().remove(&key);
            });
        });
        let fullscreen = RcBlock::new(move |_| {
            // The shared fullscreen guard reparents the buttons at this same
            // notification boundary. Align after all observers have finished,
            // regardless of their delivery order. Ordinary resize stays inline.
            let Some(content) = fullscreen_content.load() else {
                return;
            };
            let content = Weak::from_retained(&content);
            let align = RcBlock::new(move || {
                if let Some(content) = content.load()
                    && content.window().is_some()
                {
                    self::center(&content);
                }
            });
            // SAFETY: the operation accesses AppKit only on its main queue.
            unsafe { NSOperationQueue::mainQueue().addOperationWithBlock(&align) };
        });
        // SAFETY: AppKit posts window notifications on the main thread. A nil
        // queue runs inline on that posting thread, without another event-loop hop.
        let resize = unsafe {
            center.addObserverForName_object_queue_usingBlock(
                Some(NSWindowDidResizeNotification),
                Some(window),
                None,
                &resize,
            )
        };
        let close = unsafe {
            center.addObserverForName_object_queue_usingBlock(
                Some(NSWindowWillCloseNotification),
                Some(window),
                None,
                &close,
            )
        };
        let mut tokens = vec![resize, close];
        for name in unsafe {
            [
                NSWindowDidEnterFullScreenNotification,
                NSWindowDidExitFullScreenNotification,
            ]
        } {
            tokens.push(unsafe {
                center.addObserverForName_object_queue_usingBlock(
                    Some(name),
                    Some(window),
                    None,
                    &fullscreen,
                )
            });
        }
        observers.insert(key, Observers(tokens));
    });
    center(content);
}
