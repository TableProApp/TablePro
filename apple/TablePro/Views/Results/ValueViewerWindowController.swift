//
//  ValueViewerWindowController.swift
//  TablePro
//

import AppKit
import Combine
import SwiftUI
import TableProTheme

// The detached window a popped-out cell value opens in, on `SecondaryWindowShell`. Subclasses supply the content, the
// toolbar and the window's identity; the bookkeeping that keeps a detached window alive lives here once.
@MainActor
internal class ValueViewerWindowController {
    private static var activeWindows: [ObjectIdentifier: ValueViewerWindowController] = [:]
    static let defaultSize = NSSize(width: 640, height: 500)
    static let minSize = NSSize(width: 400, height: 300)

    private(set) var window: NSWindow?
    private var windowBackdrop: ThemeWindowBackdrop?
    private var closeObserver: NSObjectProtocol?
    private var editDelegate: ValueEditWindowDelegate?
    private var editObserver: AnyCancellable?
    private var toolbar: SecondaryWindowToolbar?

    // Closes without staging: whoever opened it decided the edit has nowhere to go.
    func close() {
        window?.close()
    }

    // `ordersFront` is false only for a popover detaching into the window: AppKit shows it when the drag ends.
    @discardableResult
    func present<Content: View>(
        identifier: String,
        title: String,
        subtitle: String? = nil,
        autosaveName: NSWindow.FrameAutosaveName,
        size: NSSize = defaultSize,
        session: ValueEditSession? = nil,
        toolbar: SecondaryWindowToolbar? = nil,
        ordersFront: Bool = true,
        @ViewBuilder content: (@escaping () -> Void) -> Content
    ) -> NSWindow {
        let window = Self.makeWindow(
            identifier: identifier,
            title: title,
            subtitle: subtitle,
            size: size,
            toolbar: toolbar,
            content: content
        )

        self.window = window
        self.toolbar = toolbar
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
                self?.toolbar = nil
            }
        }

        window.applyAutosaveName(autosaveName)
        if ordersFront {
            window.makeKeyAndOrderFront(nil)
            focusEditor(in: window)
        }
        return window
    }

    func focusEditor(in window: NSWindow) {
        DispatchQueue.main.async { [weak window] in
            guard let window else { return }
            SecondaryWindowShell.focusFirstTextInput(in: window)
        }
    }

    // The window's delegate decides the close and answers File > Save; the close button's dot says the edit is not
    // staged yet, as a document window's does, while the subtitle keeps saying where the value came from.
    private func observe(_ session: ValueEditSession, in window: NSWindow) {
        let delegate = ValueEditWindowDelegate(session: session, window: window)
        editDelegate = delegate
        window.delegate = delegate
        editObserver = Publishers.CombineLatest3(session.$draft, session.$staged, session.$isRowGone)
            .receive(on: DispatchQueue.main)
            .sink { [weak window, weak session] _ in
                guard let window, let session else { return }
                window.isDocumentEdited = session.isEdited
            }
    }

    // The hosting view rewrites the window's size limits from its content on every constraint pass, so the floor lives in
    // the content. The content sits under the titlebar's safe area, so the floor leaves the titlebar out.
    static func makeWindow<Content: View>(
        identifier: String,
        title: String,
        subtitle: String? = nil,
        size: NSSize = defaultSize,
        toolbar: SecondaryWindowToolbar? = nil,
        @ViewBuilder content: (@escaping () -> Void) -> Content
    ) -> NSWindow {
        let contentFloor = NSWindow.contentRect(
            forFrameRect: NSRect(origin: .zero, size: minSize),
            styleMask: SecondaryWindowShell.styleMask.subtracting(.fullSizeContentView)
        ).size
        // The content's close reaches a window that does not exist yet when the content is built.
        let reference = WeakWindowReference()
        let host = NSHostingView(
            rootView: content { reference.window?.close() }
                .frame(minWidth: contentFloor.width, minHeight: contentFloor.height)
        )
        // The window names itself; SwiftUI's title bridging blanked the subtitle with no navigation subtitle set.
        if #available(macOS 14.0, *) {
            host.sceneBridgingOptions = []
        }
        let made = SecondaryWindowShell.makeWindow(
            identifier: identifier,
            title: title,
            subtitle: subtitle,
            size: size,
            minSize: minSize,
            toolbar: toolbar,
            contentView: host
        )
        reference.window = made
        return made
    }
}

@MainActor
private final class WeakWindowReference {
    weak var window: NSWindow?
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
        let content = InvalidJSONAlert.content(closing: closing)
        let alert = AlertHelper.makeAlert(content)
        alert.beginSheetModal(for: window) { [weak self, weak window] response in
            guard let self, let window else { return }
            let result = AlertHelper.result(of: alert, kind: content.kind, response: response)
            switch InvalidJSONAlert.answer(to: result) {
            case .keepAsText:
                if self.stage(), closing {
                    window.close()
                }
            case .discard:
                self.session.cancel()
                window.close()
            case .cancel:
                break
            }
        }
    }

    private func confirmClosingWithoutTheEdit(_ window: NSWindow) {
        let alert = AlertHelper.makeAlert(AlertContent(
            title: String(localized: "Close Without Keeping the Edit?"),
            message: String(localized: "The row is no longer on the page, so the edit has nowhere to go. Copy Value puts the text on the clipboard."),
            kind: .loss(String(localized: "Close"))
        ))
        alert.beginSheetModal(for: window) { [weak window] response in
            guard response == .alertFirstButtonReturn else { return }
            window?.close()
        }
    }
}
