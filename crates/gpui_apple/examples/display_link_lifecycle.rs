//! Run with `cargo run -p gpui_apple --example display_link_lifecycle` on macOS 14+.
//! This needs a logged-in graphical session and the real main run loop; normal
//! Rust unit tests run on worker threads and cannot exercise this lifecycle.
//! It checks frame delivery, not the absence of every possible QuartzCore race.

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("This example requires macOS 14 or later and a graphical session.");
    std::process::exit(1);
}

#[cfg(target_os = "macos")]
fn main() {
    macos::run();
}

#[cfg(target_os = "macos")]
mod macos {
    use gpui_apple::display_link::{DisplayLink, DisplayLinkFrames};
    use objc2::{MainThreadMarker, MainThreadOnly, class};
    use objc2_app_kit::{NSApplication, NSBackingStoreType, NSView, NSWindow, NSWindowStyleMask};
    use objc2_foundation::{NSDate, NSPoint, NSRect, NSRunLoop, NSSize, NSString};
    use std::{
        cell::Cell,
        rc::Rc,
        time::{Duration, Instant},
    };

    fn pump_run_loop(duration: Duration) {
        NSRunLoop::mainRunLoop().runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(
            duration.as_secs_f64(),
        ));
    }

    fn wait_for_frame(callbacks: &Cell<usize>, previous: usize) {
        let deadline = Instant::now() + Duration::from_secs(3);
        while callbacks.get() == previous && Instant::now() < deadline {
            pump_run_loop(Duration::from_millis(5));
        }
        assert!(
            callbacks.get() > previous,
            "visible source stopped delivering frames"
        );
    }

    pub fn run() {
        let marker = MainThreadMarker::new().expect("example runs on the main thread");
        assert!(
            DisplayLink::supports_source(class!(NSView)),
            "macOS 14+ required"
        );
        NSApplication::sharedApplication(marker).finishLaunching();
        // The Rust retained handle owns the window even after close, so AppKit
        // must not consume an additional retain when the window closes.
        let window = unsafe {
            let window = NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(marker),
                NSRect::new(NSPoint::new(80.0, 80.0), NSSize::new(320.0, 160.0)),
                NSWindowStyleMask::Titled | NSWindowStyleMask::Resizable,
                NSBackingStoreType::Buffered,
                false,
            );
            window.setReleasedWhenClosed(false);
            window
        };
        window.setTitle(&NSString::from_str("Display-link lifecycle check"));
        let view = NSView::new(marker);
        window.setContentView(Some(&view));
        window.orderFront(None);

        let frames = Rc::new(DisplayLinkFrames::default());
        let callbacks = Rc::new(Cell::new(0));
        let start = || {
            let frames_weak = Rc::downgrade(&frames);
            let callbacks = callbacks.clone();
            // `view` is a live NSView, which vends CADisplayLink on macOS 14+.
            unsafe {
                frames.start_for_source(&view, marker, move || {
                    callbacks.set(callbacks.get() + 1);
                    if let Some(frames) = frames_weak.upgrade() {
                        frames.begin_frame();
                        frames.end_frame();
                    }
                });
            }
        };

        start();
        wait_for_frame(&callbacks, 0);
        assert_eq!(frames.debug_state().paused, Some(true));
        let idle_callbacks = callbacks.get();
        pump_run_loop(Duration::from_millis(100));
        assert_eq!(callbacks.get(), idle_callbacks, "idle source did not pause");
        println!("PASS: visible source delivers frames and pauses while idle");

        frames.wake();
        assert_eq!(frames.debug_state().paused, Some(false));
        frames.stop();
        assert_eq!(frames.debug_state().paused, Some(true));
        frames.wake();
        pump_run_loop(Duration::from_millis(100));
        assert_eq!(
            callbacks.get(),
            idle_callbacks,
            "wake resumed an inactive source"
        );
        println!("PASS: wake leaves an inactive source paused");

        for cycle in 0..200 {
            let previous = callbacks.get();
            start();
            wait_for_frame(&callbacks, previous);
            frames.stop();
            window.setContentSize(NSSize::new(320.0 + f64::from(cycle % 2), 160.0));
        }
        println!("PASS: 200 stop/start/resize cycles continue delivering frames");

        start();
        assert_eq!(frames.debug_state().paused, Some(false));
        frames.invalidate();
        let previous = callbacks.get();
        frames.wake();
        pump_run_loop(Duration::from_millis(100));
        assert!(!frames.debug_state().attached);
        assert_eq!(
            callbacks.get(),
            previous,
            "invalidated source delivered a frame"
        );
        println!("PASS: invalidated source cannot be woken");
        window.close();
    }
}
