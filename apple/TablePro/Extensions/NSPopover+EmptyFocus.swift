//
//  NSPopover+EmptyFocus.swift
//  TablePro
//

import AppKit

internal extension NSPopover {
    /// Leaves the keyboard focus of `window` empty when the popover closes. For a window where nothing had the focus
    /// before the popover was shown: showing it already moves the focus, so ask first.
    ///
    /// A closing popover gives the focus back to what had it. When nothing did, AppKit takes the window's next key
    /// view, which can be a toolbar's search field: that then opens to its full width and pushes other items into the
    /// overflow menu. It happens inside the close, before a click that closed the popover is delivered, so a click in
    /// the window keeps the focus it is about to set.
    @MainActor
    func leavesFocusEmpty(in window: NSWindow) -> any NSObjectProtocol {
        NotificationCenter.default.addObserver(
            forName: NSPopover.willCloseNotification,
            object: self,
            queue: .main
        ) { [weak window] _ in
            MainActor.assumeIsolated {
                guard !Self.isClick(NSApp.currentEvent, in: window) else { return }
                DispatchQueue.main.async { _ = window?.makeFirstResponder(nil) }
            }
        }
    }

    @MainActor
    private static func isClick(_ event: NSEvent?, in window: NSWindow?) -> Bool {
        guard let event, let window, event.window === window else { return false }
        return [.leftMouseDown, .rightMouseDown, .otherMouseDown].contains(event.type)
    }
}
