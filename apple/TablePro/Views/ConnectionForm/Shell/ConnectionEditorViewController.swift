//
//  ConnectionEditorViewController.swift
//  TablePro
//

import AppKit
import Combine
import SwiftUI

// The form step of the editor sheet: header, pane tabs, the shown pane and the footer. It ends through
// `store.finishAction`, which the sheet answers by ending: after a save, a connect, a delete, or a Cancel the close guard
// let through. The sheet calls `teardown()` once it is gone.
@MainActor
final class ConnectionEditorViewController: NSViewController {
    let store: ConnectionEditorStore
    let tabBar: ConnectionEditorPaneTabBar
    let detail: ConnectionEditorDetailViewController
    // Stacked over the pane: as a nested split item's accessory AppKit backs it with the hard edge, a lighter band in
    // dark mode.
    private let tabStrip: NSView
    private(set) var header: NSHostingView<ConnectionEditorHeader>?
    private(set) var footer: NSHostingController<ConnectionEditorFooter>?
    private var footerHeight: NSLayoutConstraint?
    private let onBack: (() -> Void)?
    // A close question answered by staying, so whatever waited on the editor closing is dropped.
    var onCloseDeclined: (() -> Void)?
    private var storeObservation: AnyCancellable?
    private var keyMonitor: Any?

    // `onBack` returns a new connection to the engine step.
    init(store: ConnectionEditorStore, onBack: (() -> Void)? = nil) {
        self.store = store
        self.onBack = onBack
        let relay = EditorRelay()
        let tabBar = ConnectionEditorPaneTabBar()
        let detail = ConnectionEditorDetailViewController(store: store, onCloseMissingRecord: { relay.editor?.requestClose() })
        self.tabBar = tabBar
        self.detail = detail
        tabStrip = Self.tabStrip(holding: tabBar.control)
        super.init(nibName: nil, bundle: nil)
        relay.editor = self
        // Before the sheet exists, so its title is never blank.
        title = store.windowTitle
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("ConnectionEditorViewController does not support NSCoder init")
    }

    override func loadView() {
        let actions = ConnectionEditorActions(
            test: { [weak self] in self?.runTest() },
            save: { [weak self] in self?.save() },
            commit: { [weak self] in self?.commit() },
            cancel: { [weak self] in self?.requestClose() },
            back: onBack,
            copyURL: { [weak self] in self?.copyURL() },
            duplicate: { [weak self] in self?.duplicate() },
            export: { [weak self] in self?.export() },
            delete: { [weak self] in self?.confirmDelete() }
        )

        let header = NSHostingView(rootView: ConnectionEditorHeader(store: store))
        let footerController = NSHostingController(rootView: ConnectionEditorFooter(store: store, actions: actions))
        // Measured for the editor's width: a hosting view's intrinsic height is the one-line ideal and cut a wrapped status.
        footerController.sizingOptions = []
        addChild(footerController)
        let footer = footerController.view
        self.header = header
        self.footer = footerController
        // Header and footer take their content's height, and their width never pins the editor's.
        header.sizingOptions = [.intrinsicContentSize]
        for bar in [header, footer] as [NSView] {
            bar.setContentHuggingPriority(.required, for: .vertical)
            bar.setContentCompressionResistancePriority(.required, for: .vertical)
            bar.setContentHuggingPriority(.defaultLow, for: .horizontal)
            bar.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        }
        let footerHeight = footer.heightAnchor.constraint(equalToConstant: 0)
        self.footerHeight = footerHeight
        addChild(detail)
        let pane = detail.view
        pane.setContentHuggingPriority(.defaultLow, for: .vertical)
        pane.setContentCompressionResistancePriority(.defaultLow, for: .vertical)

        // The footer sits under the pane, never over it, so the last row is never hidden behind the buttons.
        let stack = NSStackView(views: [header, tabStrip, pane, footer])
        stack.orientation = .vertical
        stack.alignment = .centerX
        // The pane takes the height the header, tabs and footer leave.
        stack.distribution = .fill
        stack.spacing = 0
        stack.detachesHiddenViews = true
        stack.setCustomSpacing(12, after: header)
        stack.translatesAutoresizingMaskIntoConstraints = false

        let root = NSView(frame: NSRect(origin: .zero, size: ConnectionEditorSheetSize.ideal))
        root.addSubview(stack)
        NSLayoutConstraint.activate([
            stack.topAnchor.constraint(equalTo: root.topAnchor),
            stack.leadingAnchor.constraint(equalTo: root.leadingAnchor),
            stack.trailingAnchor.constraint(equalTo: root.trailingAnchor),
            stack.bottomAnchor.constraint(equalTo: root.bottomAnchor),
            header.widthAnchor.constraint(equalTo: stack.widthAnchor),
            tabStrip.widthAnchor.constraint(equalTo: stack.widthAnchor),
            pane.widthAnchor.constraint(equalTo: stack.widthAnchor),
            footer.widthAnchor.constraint(equalTo: stack.widthAnchor),
            footerHeight,
        ])
        view = root
        fitFooterHeight()
    }

    override func viewDidLayout() {
        super.viewDidLayout()
        fitFooterHeight()
    }

    private func fitFooterHeight() {
        guard let footer, let footerHeight, view.bounds.width > 0 else { return }
        let fitted = footer.sizeThatFits(in: NSSize(width: view.bounds.width, height: .greatestFiniteMagnitude))
        let height = fitted.height.rounded(.up)
        guard footerHeight.constant != height else { return }
        footerHeight.constant = height
    }

    private static func tabStrip(holding control: NSSegmentedControl) -> NSView {
        let strip = NSView()
        control.translatesAutoresizingMaskIntoConstraints = false
        control.setContentHuggingPriority(.required, for: .vertical)
        control.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        strip.addSubview(control)
        NSLayoutConstraint.activate([
            control.topAnchor.constraint(equalTo: strip.topAnchor),
            // The pane clips its rows at its top edge, so they never scroll up against the tabs.
            strip.bottomAnchor.constraint(equalToSystemSpacingBelow: control.bottomAnchor, multiplier: 1),
            control.centerXAnchor.constraint(equalTo: strip.centerXAnchor),
            control.leadingAnchor.constraint(greaterThanOrEqualTo: strip.leadingAnchor, constant: 20),
        ])
        return strip
    }

    override func viewDidLoad() {
        super.viewDidLoad()
        tabBar.onSelectPane = { [weak self] pane in
            guard let self else { return }
            store.select(pane)
            sync()
        }
        storeObservation = store.onMainActorChange { [weak self] in
            self?.sync()
        }
        sync()
    }

    override func viewDidAppear() {
        super.viewDidAppear()
        guard keyMonitor == nil else { return }
        keyMonitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self] nsEvent in
            nonisolated(unsafe) let event = nsEvent
            let consumed = MainActor.assumeIsolated { self?.consumesKeyDown(event) ?? false }
            return consumed ? nil : nsEvent
        }
    }

    override func viewDidDisappear() {
        super.viewDidDisappear()
        removeKeyMonitor()
    }

    // The one place store state reaches the tabs and the shown pane.
    func sync() {
        guard isViewLoaded else { return }
        if title != store.windowTitle {
            title = store.windowTitle
        }
        let isRecordMissing = store.isRecordMissing
        header?.isHidden = isRecordMissing
        tabStrip.isHidden = isRecordMissing
        tabBar.show(ConnectionEditorPaneTab.tabs(for: store), selecting: isRecordMissing ? nil : store.selectedPane)
        detail.show(isRecordMissing ? .recordMissing : .pane(store.selectedPane))
        // Measured in the next layout pass: SwiftUI has not drawn this change yet, and measured now it reads the old status.
        view.needsLayout = true
    }

    // Reaps what a running test staged; the editor is done after this.
    func teardown() {
        removeKeyMonitor()
        storeObservation = nil
        store.teardown()
    }

    private func removeKeyMonitor() {
        if let keyMonitor {
            NSEvent.removeMonitor(keyMonitor)
        }
        keyMonitor = nil
    }

    // MARK: - Commands

    // The sheet, also while the engine step stands in for this form: the close question and the delete confirmation
    // still have a window to ask on.
    private var sheetWindow: NSWindow? {
        view.window ?? store.window
    }

    // Commits a field still being edited, so a half-typed value is what Save, Test or the close check see.
    func endEditing() -> Bool {
        guard let window = view.window else { return true }
        return window.makeFirstResponder(nil)
    }

    func runTest() {
        guard endEditing() else { return }
        if store.isTesting {
            store.cancelTest()
        } else {
            store.test()
        }
    }

    // Never connects, as Cmd+S; a field that blocks it takes the keyboard instead.
    func save() {
        guard endEditing() else { return }
        store.save(connect: false)
    }

    // Connect for a new connection, Save for an edited one; success ends the editor.
    func commit() {
        guard endEditing() else { return }
        store.commit()
    }

    func copyURL() {
        _ = endEditing()
        ClipboardService.shared.writeText(store.connectionURLForCopy())
    }

    func duplicate() {
        _ = endEditing()
        store.duplicateSavedConnection()
    }

    func export() {
        _ = endEditing()
        store.requestExport()
    }

    func confirmDelete() {
        guard store.canDelete else { return }
        Task { [weak self] in
            guard let self else { return }
            let confirmation = await store.deleteConfirmation()
            let confirmed = await AlertHelper.confirmDestructive(
                title: confirmation.title,
                message: confirmation.message,
                confirmButton: String(localized: "Delete"),
                window: sheetWindow
            )
            guard confirmed else { return }
            store.delete()
        }
    }

    // MARK: - Closing

    var closeVerdict: ConnectionEditorCloseGuard.Verdict {
        ConnectionEditorCloseGuard.verdict(
            hasUnsavedChanges: store.hasUnsavedChanges,
            isRecordMissing: store.isRecordMissing,
            connectionName: store.windowTitle,
            blockingIssue: store.canSave ? nil : store.firstBlockingIssue?.message
        )
    }

    // Cancel, Escape, Cmd+W and Close on a missing record all ask this before the sheet ends.
    func requestClose() {
        guard sheetWindow?.attachedSheet == nil, endEditing() else { return }
        switch closeVerdict {
        case .close:
            store.cancel()
        case .askToSave(let prompt):
            askToSave(prompt)
        }
    }

    func resolveClose(_ choice: ConnectionEditorCloseGuard.Choice) {
        switch choice {
        case .save:
            // Never connects, as Cmd+S: the person asked to save and close. A failed save stays and says why.
            save()
            if !store.isClosing, !store.isPublishingTeamCopy {
                onCloseDeclined?()
            }
        case .dontSave:
            store.cancel()
        case .cancel:
            onCloseDeclined?()
            revealWhatBlocksSave()
        }
    }

    // Staying after the alert said Save is blocked means fixing it, so the editor goes to the issue.
    func revealWhatBlocksSave() {
        guard !store.canSave, let issue = store.firstBlockingIssue else { return }
        store.reveal(issue)
    }

    private func askToSave(_ prompt: ConnectionEditorSavePrompt) {
        guard let window = sheetWindow, window.attachedSheet == nil else { return }
        AlertHelper.present(ConnectionEditorCloseGuard.makeAlert(prompt), in: window) { [weak self] response in
            self?.resolveClose(ConnectionEditorCloseGuard.choice(for: response, canSave: prompt.canSave))
        }
    }

    // Cancel answers Escape before a text view sees it, so a field's edit ends here first. With nothing changed the
    // same press goes on to Cancel; a code editor and text an input method is composing keep it.
    func consumesKeyDown(_ event: NSEvent) -> Bool {
        guard let window = view.window, ConnectionEditorEscape.endsEditing(event, in: window) else { return false }
        let editor = window.firstResponder as? NSTextView
        let keepsThePress = editor?.isFieldEditor != true || editor?.hasMarkedText() == true
        guard endEditing() else { return true }
        return keepsThePress || store.hasUnsavedChanges
    }

    // File > Save, Cmd+S: saves without connecting, also for a new connection.
    @objc func saveDocument(_ sender: Any?) {
        save()
    }
}

extension ConnectionEditorViewController: NSMenuItemValidation {
    func validateMenuItem(_ menuItem: NSMenuItem) -> Bool {
        switch menuItem.action {
        case #selector(saveDocument(_:)):
            return store.canCommit && sheetWindow?.attachedSheet == nil
        default:
            return true
        }
    }
}

// The missing record's Close is built before the controller exists, so it reaches the controller through this.
@MainActor
private final class EditorRelay {
    weak var editor: ConnectionEditorViewController?
}
