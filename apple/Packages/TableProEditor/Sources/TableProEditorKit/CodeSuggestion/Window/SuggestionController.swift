//
//  SuggestionController.swift
//  TableProTextEngine
//
//  Created by Abe Malla on 6/18/24.
//

import AppKit
import Carbon.HIToolbox
import SwiftUI
import TableProTextEngine

public final class SuggestionController: NSWindowController {
    static var shared = SuggestionController()

    // MARK: - Properties

    /// Whether the suggestion window is visible
    var isVisible: Bool {
        window?.isVisible ?? false || popover?.isShown ?? false
    }

    var model = SuggestionViewModel()

    // MARK: - Private Properties

    /// Maximum number of visible rows (8.5)
    static let maxVisibleRows: CGFloat = 8.5
    /// Padding at top and bottom of the window
    static let windowPadding: CGFloat = 5

    /// Tracks when the window is placed above the cursor
    var isWindowAboveCursor = false

    /// Anchor for the current completion session. Re-applied by ``applyPlacement(windowSize:)``
    /// on every resize so the panel re-derives its position from the cursor instead of drifting
    /// from its previous frame as the list grows.
    var placementAnchor: SuggestionPlacementAnchor?

    var popover: NSPopover?

    /// Holds the observer for the window resign notifications
    private var windowResignObserver: NSObjectProtocol?
    /// Closes autocomplete when first responder changes away from the active text view
    private var firstResponderKVO: NSKeyValueObservation?
    private var mouseEventMonitor: Any?
    /// Whether `willCloseNotification` already drove the teardown for the close in progress, so
    /// the explicit call behind it runs only when AppKit posted nothing.
    private var didCleanUpForThisClose = false
    // Lays out only the preview below the list, the one part whose height the items do not give.
    let previewSizer = NSHostingView(rootView: AnyView(EmptyView()))
    var previewHeights: [SuggestionPreviewSizeKey: CGFloat] = [:]

    // MARK: - Initialization

    public init() {
        let window = Self.makeWindow()
        super.init(window: window)

        let contentView = SuggestionContentView(model: model)
        let hostingView = NSHostingView(rootView: contentView)
        window.contentView = hostingView

        model.onApply = { [weak self] in self?.close() }
        model.onBackgroundTap = { [weak self] in self?.close() }
        model.onRequestClose = { [weak self] in self?.close() }

        NotificationCenter.default.addObserver(
            self,
            selector: #selector(handleWindowWillClose(_:)),
            name: NSWindow.willCloseNotification,
            object: window
        )

        // In the turn the items or the selection change, so a panel ordered front next is already its final size.
        model.onContentChange = { [weak self] in
            self?.updateWindowSizeFromContent()
        }

        if window.isVisible {
            window.close()
        }
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    // MARK: - Show Completions

    func showCompletions(
        textView: TextViewController,
        delegate: CodeSuggestionDelegate,
        cursorPosition: CursorPosition,
        isManualTrigger: Bool = false,
        asPopover: Bool = false
    ) {
        delegate.completionRequestDidBegin(textView: textView)
        model.showCompletions(
            textView: textView,
            delegate: delegate,
            cursorPosition: cursorPosition,
            isManualTrigger: isManualTrigger
        ) { parentWindow, cursorRect in
            if asPopover {
                self.popover?.close()
                self.popover = nil

                let windowPosition = parentWindow.convertFromScreen(cursorRect)
                let textViewPosition = textView.textView.convert(windowPosition, from: nil)
                let popover = NSPopover()
                popover.behavior = .transient

                let controller = NSHostingController(rootView: SuggestionContentView(model: self.model))
                popover.contentViewController = controller
                popover.show(relativeTo: textViewPosition, of: textView.textView, preferredEdge: .maxY)
                self.popover = popover
            } else {
                // Placed before it is ordered front, so its first frame on screen is where it stays.
                let editorFrame = textView.view.window.map { window in
                    window.convertToScreen(textView.view.convert(textView.view.bounds, to: nil))
                }
                self.constrainWindowToScreenEdges(
                    cursorRect: cursorRect,
                    font: textView.font,
                    editorFrame: editorFrame
                )
                self.showWindow(attachedTo: parentWindow)
            }
        }
    }

    /// Opens the window as a child of another window. The panel is ordered front without ever
    /// being made key or main: `orderFront(_:)` is documented not to change either status, and
    /// `NSWindowController.showWindow(_:)` is deliberately avoided because its default
    /// implementation routes through `makeKeyAndOrderFront(_:)`.
    public func showWindow(attachedTo parentWindow: NSWindow) {
        guard let window = window else { return }
        if let currentParent = window.parent, currentParent !== parentWindow {
            currentParent.removeChildWindow(window)
        }
        parentWindow.addChildWindow(window, ordered: .above)

        if let existingObserver = windowResignObserver {
            NotificationCenter.default.removeObserver(existingObserver)
        }
        windowResignObserver = NotificationCenter.default.addObserver(
            forName: NSWindow.didResignKeyNotification,
            object: parentWindow,
            queue: .main
        ) { [weak self] _ in
            self?.close()
        }

        // Close when first responder changes away from the active text view
        firstResponderKVO?.invalidate()
        firstResponderKVO = parentWindow.observe(\.firstResponder, options: [.new]) { [weak self] window, _ in
            DispatchQueue.main.async { [weak self] in
                guard let self else { return }
                guard let textView = self.model.activeTextView else {
                    self.close()
                    return
                }
                if textView.view.window == nil {
                    self.close()
                } else if textView.view.window === window,
                          let firstResponder = window.firstResponder as? NSView,
                          !firstResponder.isDescendant(of: textView.view) {
                    self.close()
                }
            }
        }

        setupEventMonitors()
        window.orderFront(nil)
    }

    /// Close the window and end the session.
    ///
    /// AppKit posts `NSWindow.willCloseNotification` at most once per shown episode: measured, a
    /// `close()` on a panel that was never ordered front again posts nothing, so a cleanup that
    /// only runs from the notification leaves the model claiming a session with no window behind
    /// it. Cleanup therefore runs here too, and ``performCleanup()`` is idempotent so the
    /// notification arriving first costs nothing.
    override public func close() {
        if popover != nil {
            popover?.close()
            popover = nil
        }
        didCleanUpForThisClose = false
        super.close()
        if !didCleanUpForThisClose {
            performCleanup()
        }
    }

    @objc private func handleWindowWillClose(_ notification: Notification) {
        guard (notification.object as AnyObject?) === window else { return }
        performCleanup()
    }

    /// Runs the controller's own teardown before ``SuggestionViewModel/willClose()``, because that
    /// ends the session through the public `completionWindowDidClose()` callback and a conformer
    /// is free to start a new one from it. Tearing down afterwards would take the replacement's
    /// monitors and parent attachment with it.
    private func performCleanup() {
        didCleanUpForThisClose = true
        removeEventMonitors()

        if let window, let parent = window.parent {
            parent.removeChildWindow(window)
        }

        if let observer = windowResignObserver {
            NotificationCenter.default.removeObserver(observer)
            windowResignObserver = nil
        }

        firstResponderKVO?.invalidate()
        firstResponderKVO = nil
        placementAnchor = nil

        model.willClose()
    }

    // MARK: - Cursors Updated

    func cursorsUpdated(
        textView: TextViewController,
        delegate: CodeSuggestionDelegate,
        position: CursorPosition,
        presentIfNot: Bool = false,
        asPopover: Bool = false
    ) {
        if !asPopover && popover != nil {
            close()
        }

        model.cursorsUpdated(
            textView: textView,
            delegate: delegate,
            position: position,
            presentIfNot: presentIfNot
        ) {
            close()

            if presentIfNot {
                self.showCompletions(
                    textView: textView,
                    delegate: delegate,
                    cursorPosition: position,
                    asPopover: asPopover
                )
            }
        }
    }

    // MARK: - Edits From Elsewhere

    func textWillShift(_ shift: PositionShift, in textView: TextViewController) {
        guard model.activeTextView === textView, !model.textWillShift(shift) else { return }
        close()
    }

    // An edit above the word can move its line on screen.
    func textDidShift(in textView: TextViewController) {
        guard model.activeTextView === textView, model.isPresented, popover == nil,
              let caret = textView.textView.selectionManager.textSelections.first?.range.location,
              let rect = textView.textView.layoutManager.rectForOffset(caret),
              let parent = textView.view.window else { return }
        constrainWindowToScreenEdges(
            cursorRect: parent.convertToScreen(textView.textView.convert(rect, to: nil)),
            font: textView.font,
            editorFrame: parent.convertToScreen(textView.view.convert(textView.view.bounds, to: nil))
        )
    }

    // MARK: - Keyboard Event Monitoring

    private func setupEventMonitors() {
        removeEventMonitors()
        mouseEventMonitor = NSEvent.addLocalMonitorForEvents(
            matching: [.leftMouseDown, .rightMouseDown, .otherMouseDown]
        ) { [weak self] event in
            guard let self else { return event }
            if let panel = self.window, event.window === panel {
                if event.type != .leftMouseDown {
                    self.close()
                }
                return event
            }
            self.close()
            return event
        }
    }

    /// Called by ``TextViewController/dispatchKeyDown(_:)`` while this panel is showing for that
    /// controller. It must not install a monitor of its own: this is a singleton, so one would be
    /// app-wide, and `NSWindow.close()` on an already-closed window posts no `willCloseNotification`
    /// to run ``performCleanup()`` and take it back down.
    internal func handleKeyDown(_ event: NSEvent) -> NSEvent? {
        guard let activeTextView = model.activeTextView, activeTextView.view.window != nil else {
            close()
            return event
        }

        guard !activeTextView.textView.hasMarkedText() else { return event }

        /// A chord carrying a real modifier is never this panel's. This runs from a local key
        /// monitor, which AppKit consults **before** the main menu, so claiming one takes that
        /// menu command away app-wide for as long as the panel is open: switching on the key code
        /// alone made Command+Return apply a completion instead of running the query, with no
        /// feedback and no way to tell from the outside. Caps Lock, Function and the numeric-pad
        /// flag are not modifiers here, because a plain arrow key carries the last two.
        guard event.modifierFlags
            .intersection(.deviceIndependentFlagsMask)
            .subtracting([.capsLock, .function, .numericPad])
            .isEmpty
        else { return event }

        switch Int(event.keyCode) {
        case kVK_Escape:
            close()
            return nil
        case kVK_DownArrow:
            model.moveDown()
            return nil
        case kVK_UpArrow:
            model.moveUp()
            return nil
        case kVK_Return, kVK_Tab:
            if let item = model.selectedItem {
                model.applySelectedItem(item: item)
            }
            return nil
        default:
            return event
        }
    }

    private func removeEventMonitors() {
        if let monitor = mouseEventMonitor {
            NSEvent.removeMonitor(monitor)
            mouseEventMonitor = nil
        }
    }
}
