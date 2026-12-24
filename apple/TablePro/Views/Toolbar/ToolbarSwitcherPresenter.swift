//
//  ToolbarSwitcherPresenter.swift
//  TablePro
//

import AppKit
import SwiftUI

// Presents the switchers from the command that opens them, never from a view inside a toolbar item: a clipped or
// removed item is reachable only through its menu form, so a view-owned popover did nothing at all. A popover anchored on
// the toolbar item when there is one (AppKit moves a clipped item's anchor to the overflow indicator, measured on macOS
// 27), else the floating panel Open Quickly uses.
@MainActor
internal final class ToolbarSwitcherPresenter {
    // A second press of the same command closes its chooser; another command replaces it.
    internal enum Subject: Equatable {
        case connection
        case container(ContainerSwitchTarget?)
        // Keyed by tab, so asking to move another tab replaces the picker instead of closing it.
        case moveTab(UUID)

        internal var title: String {
            switch self {
            case .connection: String(localized: "Switch Connection")
            case .container(.schema): String(localized: "Switch Schema")
            case .container: String(localized: "Switch Database")
            case .moveTab: String(localized: "Move Tab to Connection")
            }
        }
    }

    private var presentedSubject: Subject?
    private var popover: NSPopover?
    // The coordinator's Open Quickly panel: a second one would stack on the same point, neither able to dismiss the other.
    private let panelController: QuickSwitcherPanelController
    private var closeObserver: (any NSObjectProtocol)?

    internal init(panelController: QuickSwitcherPanelController) {
        self.panelController = panelController
    }

    internal var isPresenting: Bool {
        popover?.isShown == true || panelController.isPresented
    }

    // An identifier, resolved at presentation time, because the toolbar rebuilds and a removed item is absent. Nil goes
    // straight to the panel.
    internal func present(
        from window: NSWindow?,
        anchoredTo identifier: NSToolbarItem.Identifier?,
        hiddenBy visibility: ToolbarVisibility?,
        subject: Subject,
        @ViewBuilder content: (_ dismiss: @escaping () -> Void) -> some View
    ) {
        if isPresenting {
            let wasShowing = presentedSubject
            dismiss()
            guard wasShowing != subject else { return }
        }
        presentedSubject = subject

        if let identifier, let item = Self.anchor(in: window, identifier, hiddenBy: visibility) {
            // Lets the popover's search field take focus; AppKit hands it back when the popover closes. The panel
            // is a key window of its own and leaves this window's first responder alone, since nothing restores it.
            window?.makeFirstResponder(nil)
            // `.transient`: a semitransient popover ignores clicks outside its window and stayed over another app.
            let shown = PopoverPresenter.show(
                relativeTo: item,
                in: window,
                behavior: .transient,
                content: content
            )
            popover = shown
            // AppKit closes a transient popover by itself; without this the presenter held its whole tree until the next one.
            closeObserver = NotificationCenter.default.addObserver(
                forName: NSPopover.didCloseNotification,
                object: shown,
                queue: .main
            ) { [weak self] _ in
                MainActor.assumeIsolated { self?.forgetPopover() }
            }
            return
        }

        // The panel is clear and corner-masked; its content brings the surface material.
        let dismissPanel: () -> Void = { [weak self] in self?.panelController.dismiss() }
        panelController.present(
            content(dismissPanel).quickSwitcherSurface(cornerRadius: QuickSwitcherMetrics.cornerRadius),
            over: window,
            title: subject.title
        )
    }

    internal func dismiss() {
        presentedSubject = nil
        popover?.performClose(nil)
        forgetPopover()
        panelController.dismiss()
    }

    private func forgetPopover() {
        if let closeObserver {
            NotificationCenter.default.removeObserver(closeObserver)
        }
        closeObserver = nil
        popover = nil
    }

    // Nil sends the chooser to the floating panel. AppKit's visibility readings over-report after a Customize Toolbar
    // visit (measured on macOS 27), so reachability is the app's own record and the instance comes from
    // `NSToolbar.items`, which stays correct. Top-level items only: a popover on a clipped group's subitem raised.
    internal static func anchor(
        in window: NSWindow?,
        _ identifier: NSToolbarItem.Identifier,
        hiddenBy visibility: ToolbarVisibility?
    ) -> NSToolbarItem? {
        // Anchoring a popover on a toolbar item is macOS 14.
        guard #available(macOS 14.0, *) else { return nil }
        guard let toolbar = window?.toolbar, toolbar.isVisible else { return nil }
        guard visibility?.hides(identifier) != true else { return nil }
        return toolbar.items.first { $0.itemIdentifier == identifier }
    }
}
