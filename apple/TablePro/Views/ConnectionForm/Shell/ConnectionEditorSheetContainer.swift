//
//  ConnectionEditorSheetContainer.swift
//  TablePro
//

import AppKit

// The sheet's content: the engine, a URL, the form or a profile, one at a time, each filling the sheet, so the sheet
// keeps its size from one step to the next. Its title is the shown step's, which the sheet's title follows.
@MainActor
final class ConnectionEditorSheetContainer: NSViewController {
    private(set) var shown: NSViewController?

    override func loadView() {
        let size = ConnectionEditorSheetSize.idealContentSize(
            visibleHeight: NSScreen.main?.visibleFrame.height ?? ConnectionEditorSheetSize.ideal.height
        )
        view = NSView(frame: NSRect(origin: .zero, size: size))
        preferredContentSize = size
    }

    func show(_ child: NSViewController, title: String) {
        _ = view
        if self.title != title {
            self.title = title
        }
        guard child !== shown else { return }
        if let shown {
            shown.view.removeFromSuperview()
            shown.removeFromParent()
        }
        addChild(child)
        child.view.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(child.view)
        NSLayoutConstraint.activate([
            child.view.topAnchor.constraint(equalTo: view.topAnchor),
            child.view.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            child.view.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            child.view.bottomAnchor.constraint(equalTo: view.bottomAnchor),
        ])
        shown = child
    }
}

// The window an editor sheet hangs on: Welcome or a connection window. A request from anywhere else, or with no window
// open, goes to Welcome.
@MainActor
enum ConnectionEditorHost {
    static func resolve(_ candidates: [NSWindow?] = [NSApp.keyWindow, NSApp.mainWindow]) -> NSWindow? {
        for case var window? in candidates {
            // Asked from inside a sheet, as Duplicate or a recovery is: the sheet's window asked.
            while let parent = window.sheetParent {
                window = parent
            }
            if window.isVisible || window.isMiniaturized, canHost(identifier: window.identifier?.rawValue) {
                return window
            }
        }
        return nil
    }

    static func canHost(identifier: String?) -> Bool {
        ConnectionWindowIdentity.isWelcomeWindow(identifier) || ConnectionWindowIdentity.isConnectionWindow(identifier)
    }

    static func welcome(opening opener: WindowOpener = .shared) -> NSWindow? {
        if let open = openWelcome {
            return open
        }
        opener.openWelcome()
        return openWelcome
    }

    private static var openWelcome: NSWindow? {
        NSApp.windows.first { AppLaunchCoordinator.isWelcomeWindow($0) && ($0.isVisible || $0.isMiniaturized) }
    }
}
