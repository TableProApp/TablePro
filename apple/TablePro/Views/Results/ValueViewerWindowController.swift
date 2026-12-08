//
//  ValueViewerWindowController.swift
//  TablePro
//

import AppKit
import Combine
import SwiftUI
import TableProTheme

// The detached window a popped-out cell value opens in. Subclasses supply the content and the window's identity; the
// bookkeeping that keeps a detached window alive lives here once.
@MainActor
internal class ValueViewerWindowController {
    private static var activeWindows: [ObjectIdentifier: ValueViewerWindowController] = [:]
    static let defaultSize = NSSize(width: 640, height: 500)
    static let minSize = NSSize(width: 400, height: 300)
    private static let styleMask: NSWindow.StyleMask = [.titled, .closable, .resizable, .miniaturizable]

    private var window: NSWindow?
    private var windowBackdrop: ThemeWindowBackdrop?
    private var closeObserver: NSObjectProtocol?
    private var editDelegate: ValueEditWindowDelegate?
    private var editObserver: AnyCancellable?

    // Closes without staging: whoever opened it decided the edit has nowhere to go.
    func close() {
        window?.close()
    }

    func present<Content: View>(
        identifier: String,
        title: String,
        autosaveName: NSWindow.FrameAutosaveName,
        size: NSSize = defaultSize,
        session: ValueEditSession? = nil,
        @ViewBuilder content: (@escaping () -> Void) -> Content
    ) {
        let window = Self.makeWindow(identifier: identifier, title: title, size: size, content: content)

        self.window = window
        windowBackdrop = ThemeWindowBackdrop(window: window)
        if let session {
            observe(session, in: window)
        }

        let key = ObjectIdentifier(self)
        ValueViewerWindowController.activeWindows[key] = self

        closeObserver = NotificationCenter.default.addObserver(
            forName: NSWindow.willCloseNotification,
            object: window,
            queue: .main
        ) { [weak self] _ in
            Task { @MainActor in
                ValueViewerWindowController.activeWindows.removeValue(forKey: key)
                self?.closeObserver.map { NotificationCenter.default.removeObserver($0) }
                self?.closeObserver = nil
                self?.window = nil
                self?.windowBackdrop = nil
                self?.editObserver = nil
                self?.editDelegate = nil
            }
        }

        window.applyAutosaveName(autosaveName)
        window.makeKeyAndOrderFront(nil)
    }

    // The window's delegate decides the close and answers File > Save; the title bar says Edited, as a document
    // window's does, until the edit is staged.
    private func observe(_ session: ValueEditSession, in window: NSWindow) {
        let delegate = ValueEditWindowDelegate(session: session, window: window)
        editDelegate = delegate
        window.delegate = delegate
        editObserver = Publishers.CombineLatest3(session.$draft, session.$staged, session.$isRowGone)
            .receive(on: DispatchQueue.main)
            .sink { [weak window, weak session] _ in
                guard let window, let session else { return }
                window.isDocumentEdited = session.isEdited
                window.subtitle = session.isEdited ? String(localized: "Edited") : ""
            }
    }

    // The hosting view rewrites the window's size limits from its content on every constraint pass, so the floor lives in the content.
    static func makeWindow<Content: View>(
        identifier: String,
        title: String,
        size: NSSize = defaultSize,
        @ViewBuilder content: (@escaping () -> Void) -> Content
    ) -> NSWindow {
        let window = ContentWindow(
            contentRect: NSRect(origin: .zero, size: size),
            styleMask: styleMask,
            backing: .buffered,
            defer: false
        )
        window.identifier = NSUserInterfaceItemIdentifier(identifier)
        window.keepsKeyViewLoopCurrent()
        window.title = title
        window.isReleasedWhenClosed = false
        window.minSize = minSize
        window.collectionBehavior = [.fullScreenPrimary]

        let contentFloor = NSWindow.contentRect(
            forFrameRect: NSRect(origin: .zero, size: minSize),
            styleMask: styleMask
        ).size
        window.contentView = NSHostingView(
            rootView: content { [weak window] in window?.close() }
                .frame(minWidth: contentFloor.width, minHeight: contentFloor.height)
        )
        return window
    }
}

// Closing stages the edit, File > Save (Command-S) stages it and keeps the window open. It is in the responder chain as
// the window's delegate, so the menu item finds it without the main window's.
@MainActor
final class ValueEditWindowDelegate: NSObject, NSWindowDelegate, NSMenuItemValidation {
    private let session: ValueEditSession
    private weak var window: NSWindow?

    init(session: ValueEditSession, window: NSWindow) {
        self.session = session
        self.window = window
    }

    func windowShouldClose(_ sender: NSWindow) -> Bool {
        guard session.isEdited else { return true }
        if session.isRowGone {
            confirmClosingWithoutTheEdit(sender)
            return false
        }
        if session.holdsInvalidJSON {
            confirmInvalidJSON(in: sender, closing: true)
            return false
        }
        return stage()
    }

    func windowDidFailToEnterFullScreen(_ window: NSWindow) {
        (window as? ContentWindow)?.fullScreenEntryDidFail()
    }

    @objc func saveDocument(_ sender: Any?) {
        guard let window, session.isEdited, session.canCommit else { return }
        if session.holdsInvalidJSON {
            confirmInvalidJSON(in: window, closing: false)
            return
        }
        _ = stage()
    }

    func validateMenuItem(_ menuItem: NSMenuItem) -> Bool {
        guard menuItem.action == #selector(saveDocument(_:)) else { return true }
        return session.isEdited && session.canCommit
    }

    private func stage() -> Bool {
        // A refused value was already beeped at by whoever refused it.
        switch session.commit() {
        case .staged:
            return true
        case .refused:
            return false
        case .rowGone:
            NSSound.beep()
            return false
        }
    }

    private func confirmInvalidJSON(in window: NSWindow, closing: Bool) {
        let alert = NSAlert()
        alert.messageText = String(localized: "Invalid JSON")
        alert.informativeText = String(localized: "The text is not valid JSON. Keep it as the value anyway?")
        alert.alertStyle = .warning
        alert.addButton(withTitle: String(localized: "Keep Anyway"))
        if closing {
            alert.addButton(withTitle: String(localized: "Discard Changes"))
        }
        AlertHelper.addCancelButton(to: alert, title: String(localized: "Cancel"))
        alert.beginSheetModal(for: window) { [weak self, weak window] response in
            guard let self, let window else { return }
            switch response {
            case .alertFirstButtonReturn:
                if self.stage(), closing {
                    window.close()
                }
            case .alertSecondButtonReturn where closing:
                self.session.cancel()
                window.close()
            default:
                break
            }
        }
    }

    private func confirmClosingWithoutTheEdit(_ window: NSWindow) {
        let alert = NSAlert()
        alert.messageText = String(localized: "Close Without Keeping the Edit?")
        alert.informativeText = String(localized: "The row is no longer on the page, so the edit has nowhere to go. Copy Value puts the text on the clipboard.")
        alert.alertStyle = .warning
        AlertHelper.addConfirmAndCancel(
            to: alert,
            confirmButton: String(localized: "Close"),
            cancelButton: String(localized: "Cancel")
        )
        alert.beginSheetModal(for: window) { [weak window] response in
            guard response == .alertFirstButtonReturn else { return }
            window?.close()
        }
    }
}
