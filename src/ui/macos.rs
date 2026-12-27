//! macOS window tweaks winit doesn't expose: the overlay must cover the
//! whole display (including the menu bar and Dock areas) at a level above
//! menus, and both windows should follow the user across Spaces and into
//! full-screen apps.

use super::orb::Pane;
use objc2::rc::Retained;
use objc2::runtime::AnyClass;
use objc2::MainThreadMarker;
use objc2_app_kit::{
    NSAppearance, NSApplication, NSColor, NSEvent, NSGlassEffectView, NSScreen, NSStatusWindowLevel, NSWindowCollectionBehavior, NSWindowOrderingMode,
};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
use std::cell::{Cell, RefCell};

/// Above menus and the Dock, like a screen-saver-level layer. The overlay
/// ignores the mouse, so this never blocks input.
const OVERLAY_LEVEL: isize = 1000;

/// Apply the tweaks. Cheap; call periodically from the UI thread so it
/// also covers display changes. Returns true once the overlay was found.
/// Send the window with this title behind every other app's windows.
pub fn send_to_back(title: &str) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    for w in NSApplication::sharedApplication(mtm).windows().iter() {
        if w.title().to_string() == title && w.isVisible() {
            w.orderBack(None);
        }
    }
}

/// Height of the menu bar on the main display. Zero when it hides itself:
/// then the camera, if there is one, still takes its place.
pub fn menu_bar_height() -> Option<f32> {
    let screen = NSScreen::screens(MainThreadMarker::new()?).firstObject()?;
    let (all, free) = (screen.frame(), screen.visibleFrame());
    let bar = (all.origin.y + all.size.height) - (free.origin.y + free.size.height);
    Some(bar.max(screen.safeAreaInsets().top).max(6.0) as f32)
}

pub fn pin_windows(bar_title: &str, overlay_title: &str) -> bool {
    let Some(mtm) = MainThreadMarker::new() else {
        return false;
    };
    let app = NSApplication::sharedApplication(mtm);
    // The primary display (menu bar), where the agent's clicks and the
    // screen capture are. `mainScreen` follows the focused window and put
    // the overlay on a second monitor.
    let screen = NSScreen::screens(mtm).firstObject().or_else(|| NSScreen::mainScreen(mtm));
    let behavior = NSWindowCollectionBehavior::CanJoinAllSpaces
        | NSWindowCollectionBehavior::FullScreenAuxiliary
        | NSWindowCollectionBehavior::Stationary
        | NSWindowCollectionBehavior::IgnoresCycle;
    let mut found = false;
    for w in app.windows().iter() {
        let title = w.title().to_string();
        if title == overlay_title {
            found = true;
            w.setLevel(OVERLAY_LEVEL);
            w.setCollectionBehavior(behavior);
            w.setIgnoresMouseEvents(!TAKES_CLICKS.get());
            if let Some(s) = &screen {
                let target = s.frame();
                let current = w.frame();
                if current != target {
                    w.setFrame_display(target, true);
                }
            }
        } else if title == bar_title {
            w.setLevel(NSStatusWindowLevel);
            w.setCollectionBehavior(
                NSWindowCollectionBehavior::CanJoinAllSpaces
                    | NSWindowCollectionBehavior::FullScreenAuxiliary,
            );
        }
    }
    found
}

thread_local! {
    /// The glass under the bar's window, in the order of its panes.
    static GLASS: RefCell<Vec<Retained<NSGlassEffectView>>> = const { RefCell::new(Vec::new()) };
    /// The overlay takes the next click instead of the app below it.
    static TAKES_CLICKS: Cell<bool> = const { Cell::new(false) };
    /// This app hides the system's pointer right now.
    static HIDDEN: Cell<bool> = const { Cell::new(false) };
}

/// Show this app in light or in dark, whatever the system is set to.
pub fn set_appearance(dark: bool) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let name = if dark { "NSAppearanceNameDarkAqua" } else { "NSAppearanceNameAqua" };
    NSApplication::sharedApplication(mtm).setAppearance(NSAppearance::appearanceNamed(&NSString::from_str(name)).as_deref());
}

/// Whether the system has glass of its own (macOS 26 and later).
pub fn has_glass() -> bool {
    AnyClass::get(c"NSGlassEffectView").is_some()
}

/// Lay the system's glass under the window with this title, one piece for
/// each pane. The window's own content is painted above it.
pub fn lay_glass(title: &str, panes: &[Pane]) {
    let Some(mtm) = MainThreadMarker::new().filter(|_| has_glass()) else { return };
    let app = NSApplication::sharedApplication(mtm);
    let Some(content) = app.windows().iter().find(|w| w.title().to_string() == title).and_then(|w| w.contentView()) else { return };
    // SAFETY: the view is alive, and this is the main thread.
    let Some(frame) = (unsafe { content.superview() }) else { return };
    let at = content.frame();
    GLASS.with_borrow_mut(|all| {
        while all.len() < panes.len() {
            let view = NSGlassEffectView::new(mtm);
            frame.addSubview_positioned_relativeTo(&view, NSWindowOrderingMode::Below, Some(&content));
            all.push(view);
        }
        for (i, view) in all.iter().enumerate() {
            let Some(p) = panes.get(i).filter(|p| p.alpha > 0.01) else {
                view.setHidden(true);
                continue;
            };
            // AppKit counts from the bottom of the window.
            let (r, h) = (p.rect, at.size.height);
            let place = NSRect::new(
                NSPoint::new(at.origin.x + r.min.x as f64, at.origin.y + h - r.max.y as f64),
                NSSize::new(r.width() as f64, r.height() as f64),
            );
            if view.frame() != place {
                view.setFrame(place);
            }
            view.setCornerRadius(p.radius as f64);
            let (r, g, b) = if p.dark { (0.20, 0.36, 0.62) } else { (0.62, 0.75, 0.95) };
            let tint = (p.blue > 0.01).then(|| NSColor::colorWithSRGBRed_green_blue_alpha(r, g, b, 0.45 * p.blue as f64));
            view.setTintColor(tint.as_deref());
            view.setAlphaValue(p.alpha as f64);
            view.setHidden(false);
        }
    });
}

/// Whether a mouse button is held, wherever the pointer is.
pub fn button_down() -> bool {
    NSEvent::pressedMouseButtons() != 0
}

/// Where the user's pointer is, in screen points of the main display.
pub fn pointer() -> Option<egui::Pos2> {
    let screen = NSScreen::screens(MainThreadMarker::new()?).firstObject()?;
    let m = NSEvent::mouseLocation();
    Some(egui::pos2(m.x as f32, (screen.frame().size.height - m.y) as f32))
}

/// Let the overlay take clicks, while the pointer is on something of it
/// that can be clicked. Everywhere else they go to the app below.
pub fn take_clicks(overlay_title: &str, on: bool) {
    if TAKES_CLICKS.replace(on) == on {
        return;
    }
    let Some(mtm) = MainThreadMarker::new() else { return };
    for w in NSApplication::sharedApplication(mtm).windows().iter().filter(|w| w.title().to_string() == overlay_title) {
        w.setIgnoresMouseEvents(!on);
    }
}

/// Hide the system's pointer while it lies under the agent's own cursor,
/// so one cursor is seen and not two. `at` is where that cursor is, in
/// screen points; None shows the pointer. The moment the user moves the
/// mouse the two are apart, and the pointer is back.
pub fn cover_pointer(at: Option<egui::Pos2>) {
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGMainDisplayID() -> u32;
        fn CGDisplayHideCursor(display: u32) -> i32;
        fn CGDisplayShowCursor(display: u32) -> i32;
    }
    let covered = at.zip(pointer()).is_some_and(|(at, p)| (p.x - at.x).abs() < 2.5 && (p.y - at.y).abs() < 2.5);
    if covered == HIDDEN.get() || (covered && !may_hide_in_background()) {
        return;
    }
    // SAFETY: plain calls; every hide is followed by one show.
    unsafe {
        if covered {
            CGDisplayHideCursor(CGMainDisplayID());
        } else {
            CGDisplayShowCursor(CGMainDisplayID());
        }
    }
    HIDDEN.set(covered);
}

/// The system lets only the app in front hide the pointer, unless the app
/// says it does so from behind. There is no public call for that, so it is
/// looked up, and without it the pointer simply stays.
fn may_hide_in_background() -> bool {
    use std::ffi::{c_char, c_void};
    use std::sync::OnceLock;
    unsafe extern "C" {
        fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    }
    const DEFAULT: *mut c_void = -2isize as *mut c_void;
    static CAN: OnceLock<bool> = OnceLock::new();
    *CAN.get_or_init(|| {
        // SAFETY: both functions have had these types since they exist;
        // a missing one is null and is not called.
        unsafe {
            let connection = dlsym(DEFAULT, c"CGSMainConnectionID".as_ptr());
            let set = dlsym(DEFAULT, c"CGSSetConnectionProperty".as_ptr());
            if connection.is_null() || set.is_null() {
                return false;
            }
            let connection: extern "C" fn() -> i32 = std::mem::transmute(connection);
            let set: extern "C" fn(i32, i32, *const c_void, *const c_void) -> i32 = std::mem::transmute(set);
            #[link(name = "CoreFoundation", kind = "framework")]
            unsafe extern "C" {
                static kCFBooleanTrue: *const c_void;
            }
            let key = NSString::from_str("SetsCursorInBackground");
            let me = connection();
            set(me, me, Retained::as_ptr(&key).cast(), kCFBooleanTrue) == 0
        }
    })
}
