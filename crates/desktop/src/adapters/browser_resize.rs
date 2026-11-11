//! Apply browser geometry in the same native resize notification as AppKit's
//! child autoresizing. The regular iced task also reads the current native size.
use super::browser_native::Desired;
use bytehost_core::LogicalRect;
use bytehost_desktop::web_child::{WebPool, WebTabSpec};
use iced::window::{self, raw_window_handle::*};
use objc2::{
    rc::{Retained, Weak},
    runtime::ProtocolObject,
};
use objc2_app_kit::{NSView, NSWindowDidResizeNotification, NSWindowWillCloseNotification};
use objc2_foundation::{NSNotificationCenter, NSObjectProtocol};
use std::{cell::RefCell, collections::HashMap, rc::Rc, sync::Arc};

struct Snapshot {
    pool: Arc<WebPool>,
    generation: u64,
    tabs: Vec<WebTabSpec>,
    desired: Desired,
}

impl Snapshot {
    fn apply(&self, content: &NSView) -> Result<(), String> {
        let bounds = content.bounds();
        let rect = match &self.desired.resize_layout {
            Some(layout) => layout.rect(bounds.size.width as f32, bounds.size.height as f32),
            None => Some(self.desired.rect),
        };
        let mut tabs = self.tabs.clone();
        if rect.is_none_or(|rect| rect.width <= 1. || rect.height <= 1.) {
            for tab in &mut tabs {
                tab.visible = false;
            }
        }
        self.pool.apply(
            &ViewHandle(content),
            self.generation,
            &tabs,
            rect.unwrap_or(LogicalRect {
                x: 0.,
                y: 0.,
                width: 1.,
                height: 1.,
            }),
            f64::from(byteui::theme::icon_size::scale()),
        )
    }
}

struct Guard {
    snapshot: Rc<RefCell<Snapshot>>,
    tokens: Vec<Retained<ProtocolObject<dyn NSObjectProtocol>>>,
}

impl Drop for Guard {
    fn drop(&mut self) {
        let center = NSNotificationCenter::defaultCenter();
        for token in &self.tokens {
            // SAFETY: tokens were returned by this center on the main thread.
            unsafe { center.removeObserver((**token).as_ref()) };
        }
    }
}

thread_local! {
    static GUARDS: RefCell<HashMap<usize, Guard>> = RefCell::new(HashMap::new());
}

fn content(window: &dyn window::Window) -> Option<&NSView> {
    assert!(objc2::MainThreadMarker::new().is_some());
    let handle = window.window_handle().ok()?;
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return None;
    };
    // SAFETY: borrowed from the live window during window::run on its main thread.
    Some(unsafe { &*(handle.ns_view.as_ptr() as *const NSView) })
}

pub(super) fn remove(window: &dyn window::Window) {
    if let Some(window) = content(window).and_then(NSView::window) {
        GUARDS.with(|guards| {
            guards
                .borrow_mut()
                .remove(&(std::ptr::from_ref(&*window) as usize));
        });
    }
}

pub(super) fn apply(
    window: &dyn window::Window,
    pool: Arc<WebPool>,
    generation: u64,
    tabs: Vec<WebTabSpec>,
    desired: Desired,
) -> Result<(), String> {
    let content = content(window).ok_or("browser content view unavailable")?;
    let snapshot = Snapshot {
        pool,
        generation,
        tabs,
        desired,
    };
    snapshot.apply(content)?;
    let window = content
        .window()
        .ok_or("browser native window unavailable")?;
    let key = std::ptr::from_ref(&*window) as usize;
    GUARDS.with(|guards| {
        let mut guards = guards.borrow_mut();
        if let Some(guard) = guards.get_mut(&key) {
            *guard.snapshot.borrow_mut() = snapshot;
            return;
        }
        let snapshot = Rc::new(RefCell::new(snapshot));
        let current = Rc::clone(&snapshot);
        let content = Weak::new(content);
        let resize = block2::RcBlock::new(move |_| {
            if let Some(content) = content.load()
                && let Err(error) = current.borrow().apply(&content)
            {
                eprintln!("digger: browser native resize failed: {error}"); // cli-output
            }
        });
        let close = block2::RcBlock::new(move |_| {
            GUARDS.with(|guards| {
                guards.borrow_mut().remove(&key);
            });
        });
        let center = NSNotificationCenter::defaultCenter();
        // SAFETY: AppKit window notifications are posted on the main thread.
        // No queue means the resize is applied inline, before returning to AppKit.
        let tokens = unsafe {
            vec![
                center.addObserverForName_object_queue_usingBlock(
                    Some(NSWindowDidResizeNotification),
                    Some(&window),
                    None,
                    &resize,
                ),
                center.addObserverForName_object_queue_usingBlock(
                    Some(NSWindowWillCloseNotification),
                    Some(&window),
                    None,
                    &close,
                ),
            ]
        };
        guards.insert(key, Guard { snapshot, tokens });
    });
    Ok(())
}

struct ViewHandle<'a>(&'a NSView);
impl HasWindowHandle for ViewHandle<'_> {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        // SAFETY: the NSView is retained for this native callback's duration.
        Ok(unsafe {
            WindowHandle::borrow_raw(RawWindowHandle::AppKit(AppKitWindowHandle::new(
                std::ptr::NonNull::from(self.0).cast(),
            )))
        })
    }
}
impl HasDisplayHandle for ViewHandle<'_> {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        // SAFETY: AppKit's display handle has no borrowed pointers.
        Ok(unsafe {
            DisplayHandle::borrow_raw(RawDisplayHandle::AppKit(AppKitDisplayHandle::new()))
        })
    }
}
