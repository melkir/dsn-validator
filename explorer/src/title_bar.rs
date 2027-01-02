//! A taller title bar on macOS, which leaves room around the tabs.

/// Where the buttons of the window are, if they are over its content. cpui measures them too,
/// but not after a change of toolbar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Buttons {
    /// How far from the top their middle is.
    pub middle: f32,
    /// How far from the left there is room beside them.
    pub right: f32,
}

#[cfg(target_os = "macos")]
pub use mac::fit;

#[cfg(not(target_os = "macos"))]
pub fn fit() -> Option<Buttons> {
    None
}

#[cfg(target_os = "macos")]
mod mac {
    use super::Buttons;
    use objc2::MainThreadMarker;
    use objc2_app_kit::{
        NSApplication, NSToolbar, NSWindow, NSWindowButton, NSWindowStyleMask, NSWindowToolbarStyle,
    };

    /// Give the window an empty toolbar, which lowers its buttons, and measure these. In full
    /// screen, where the system would show the toolbar as a strip over the tabs, take it away.
    pub fn fit() -> Option<Buttons> {
        let main = MainThreadMarker::new()?;
        let windows = NSApplication::sharedApplication(main).windows().to_vec();
        let mut windows = windows.iter().filter(|window| {
            let styles = window.styleMask();
            let wanted = styles.contains(NSWindowStyleMask::Titled)
                && !styles.contains(NSWindowStyleMask::FullScreen);
            match (wanted, window.toolbar()) {
                (true, None) => {
                    window.setToolbarStyle(NSWindowToolbarStyle::Unified);
                    window.setToolbar(Some(&NSToolbar::new(main)));
                    window.layoutIfNeeded();
                }
                (false, Some(_)) => window.setToolbar(None),
                (true, Some(_)) | (false, None) => {}
            }
            wanted
        });
        windows.next().and_then(|window| measure(window))
    }

    /// The system measures from the bottom of the window.
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "a window is not that large"
    )]
    fn measure(window: &NSWindow) -> Option<Buttons> {
        let place = |button| {
            let button = window.standardWindowButton(button)?;
            Some(button.convertRect_toView(button.bounds(), None))
        };
        let first = place(NSWindowButton::CloseButton)?;
        let last = place(NSWindowButton::ZoomButton)?;
        let middle = window.frame().size.height - first.origin.y - first.size.height / 2.0;
        // As much room after them as before.
        let right = last.origin.x + last.size.width + first.origin.x;
        Some(Buttons { middle: middle as f32, right: right as f32 })
    }
}
