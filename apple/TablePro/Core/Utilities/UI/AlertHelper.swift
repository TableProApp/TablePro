//
//  AlertHelper.swift
//  TablePro
//

import AppKit
import SwiftUI
import TableProPluginKit
import TableProUIModels

@MainActor
final class AlertHelper {
    // The one builder: the kind sets every button's key, so Return and Escape answer the same way in every alert.
    static func makeAlert(_ content: AlertContent) -> NSAlert {
        let alert = NSAlert()
        alert.messageText = content.title
        alert.informativeText = content.message
        alert.alertStyle = content.style
        for spec in content.kind.buttons {
            let button = alert.addButton(withTitle: spec.title)
            // Set now, as `hasDestructiveAction` waits for layout; NSAlert finds Cancel by its English title otherwise.
            button.keyEquivalent = spec.keyEquivalent
            button.keyEquivalentModifierMask = spec.modifiers
            button.hasDestructiveAction = spec.isDestructive
        }
        if let suppression = content.suppression {
            alert.showsSuppressionButton = true
            alert.suppressionButton?.title = suppression
            alert.suppressionButton?.state = .off
        }
        if let accessory = content.accessory {
            alert.accessoryView = accessory
        }
        return alert
    }

    static func ask(_ content: AlertContent, in window: NSWindow?) async -> AlertResult {
        let alert = makeAlert(content)
        let response = await response(to: alert, in: window)
        return result(of: alert, kind: content.kind, response: response)
    }

    static func result(of alert: NSAlert, kind: AlertKind, response: NSApplication.ModalResponse) -> AlertResult {
        AlertResult(
            role: kind.role(for: response),
            suppressed: alert.showsSuppressionButton && alert.suppressionButton?.state == .on,
            withdrawn: response == .abort
        )
    }

    // `NSAlert` finds Cancel by its title, which a translation breaks, so the binding is explicit.
    @discardableResult
    static func addCancelButton(to alert: NSAlert, title: String) -> NSButton {
        let cancel = alert.addButton(withTitle: title)
        cancel.keyEquivalent = "\u{1B}"
        return cancel
    }

    // Untrusted or long text an answer is given against: selectable, scrolling, invisible characters shown. Sized from
    // the alert's own width, so the accessory never widens it; an overlay scroller would hide that more is below.
    static func revealedTextAccessory(_ text: String, for alert: NSAlert, visibleLines: Int = 6) -> NSScrollView {
        let width = accessoryWidth(for: alert)
        let height = revealedTextHeight(text, width: width, visibleLines: visibleLines)
        return textScrollView(RevealedText(text).plainText, width: width, height: height)
    }

    // The height a `textScrollView` takes to show `text` revealed, up to `visibleLines`; past that it scrolls.
    static func revealedTextHeight(_ text: String, width: CGFloat, visibleLines: Int) -> CGFloat {
        let font = NSFont.monospacedSystemFont(ofSize: NSFont.smallSystemFontSize, weight: .regular)
        let lineHeight = NSLayoutManager().defaultLineHeight(for: font)
        let used = usedHeight(of: RevealedText(text).plainText, font: font, width: width)
        return min(used, lineHeight * CGFloat(visibleLines)) + 8
    }

    // A hand-built text view in a scroll view lays out no text until told to grow and track its width.
    static func textScrollView(
        _ text: String,
        width: CGFloat,
        height: CGFloat,
        font: NSFont = .monospacedSystemFont(ofSize: NSFont.smallSystemFontSize, weight: .regular)
    ) -> NSScrollView {
        let scroll = NSScrollView(frame: NSRect(x: 0, y: 0, width: width, height: height))
        scroll.hasVerticalScroller = true
        scroll.scrollerStyle = .legacy
        scroll.autohidesScrollers = true
        scroll.borderType = .bezelBorder

        let textView = NSTextView(frame: NSRect(origin: .zero, size: scroll.contentSize))
        textView.isEditable = false
        textView.isSelectable = true
        textView.drawsBackground = false
        textView.font = font
        textView.autoresizingMask = [.width]
        textView.isVerticallyResizable = true
        textView.isHorizontallyResizable = false
        textView.maxSize = NSSize(width: CGFloat.greatestFiniteMagnitude, height: CGFloat.greatestFiniteMagnitude)
        textView.textContainer?.widthTracksTextView = true
        textView.textContainer?.containerSize = NSSize(width: scroll.contentSize.width, height: .greatestFiniteMagnitude)
        textView.string = text
        scroll.documentView = textView
        return scroll
    }

    // Checkboxes, each with an optional secondary line under it, laid out in the alert's own text width.
    static func optionsAccessory(_ options: [(checkbox: NSButton, detail: String?)], for alert: NSAlert) -> NSView {
        let width = accessoryWidth(for: alert)
        var rows: [NSView] = []
        for option in options {
            rows.append(option.checkbox)
            guard let detail = option.detail else { continue }
            let label = NSTextField(wrappingLabelWithString: detail)
            label.font = .systemFont(ofSize: NSFont.smallSystemFontSize)
            label.textColor = .secondaryLabelColor
            // Under the checkbox's title, not its box.
            let indent = option.checkbox.cell?.imageRect(forBounds: option.checkbox.bounds).maxX ?? 0
            label.preferredMaxLayoutWidth = width - indent
            let indented = NSStackView(views: [label])
            indented.edgeInsets = NSEdgeInsets(top: 0, left: indent, bottom: 0, right: 0)
            rows.append(indented)
        }
        let stack = NSStackView(views: rows)
        stack.orientation = .vertical
        stack.alignment = .leading
        stack.spacing = 6
        stack.translatesAutoresizingMaskIntoConstraints = false
        for row in rows {
            row.widthAnchor.constraint(equalToConstant: width).isActive = true
        }
        stack.layoutSubtreeIfNeeded()
        stack.frame = NSRect(origin: .zero, size: stack.fittingSize)
        return stack
    }

    // The width the alert lays its text out in, read from its own layout rather than a constant.
    static func accessoryWidth(for alert: NSAlert) -> CGFloat {
        let saved = alert.accessoryView
        alert.accessoryView = nil
        alert.layout()
        let content = alert.window.contentView?.bounds.width ?? alert.window.frame.width
        alert.accessoryView = saved
        return max(content - 2 * alertTextInset, 120)
    }

    // Measured on macOS 26 and 27: an alert insets its message and accessory this far from either edge.
    private static let alertTextInset: CGFloat = 20

    private static func usedHeight(of text: String, font: NSFont, width: CGFloat) -> CGFloat {
        let storage = NSTextStorage(string: text, attributes: [.font: font])
        let manager = NSLayoutManager()
        let container = NSTextContainer(size: NSSize(width: width - 10, height: .greatestFiniteMagnitude))
        manager.addTextContainer(container)
        storage.addLayoutManager(manager)
        manager.ensureLayout(for: container)
        return ceil(manager.usedRect(for: container).height)
    }

    // Never a floating panel: the Quick Switcher closes when it loses focus and takes the sheet with it.
    static func resolveWindow(_ window: NSWindow?) -> NSWindow? {
        if let window { return window }
        if let candidate = [NSApp.keyWindow, NSApp.mainWindow].compactMap({ $0 }).first(where: isContentWindow) {
            return candidate
        }
        return NSApp.windows.first { $0.isVisible && isContentWindow($0) }
    }

    // An unanswered decision is never the parent of the next one, or a second alert opens on the consent window.
    static func isContentWindow(_ window: NSWindow) -> Bool {
        !(window is NSPanel) && !(window is ModalDecisionWindow) && window.styleMask.contains(.titled)
    }

    // The one presentation path: a sheet on the working window, application-modal only when none qualifies.
    static func present(
        _ alert: NSAlert,
        in window: NSWindow?,
        completion: @escaping @MainActor (NSApplication.ModalResponse) -> Void = { _ in }
    ) {
        let attention = AppActivationPolicyController.shared.requestAttention()
        guard let parent = resolveWindow(window) else {
            let response = alert.runModal()
            AppActivationPolicyController.shared.endAttentionRequest(attention)
            AppActivationPolicyController.shared.reevaluate()
            completion(response)
            return
        }
        alert.beginSheetModal(for: parent) { response in
            AppActivationPolicyController.shared.endAttentionRequest(attention)
            completion(response)
        }
    }

    static func response(to alert: NSAlert, in window: NSWindow?) async -> NSApplication.ModalResponse {
        await withCheckedContinuation { continuation in
            present(alert, in: window) { continuation.resume(returning: $0) }
        }
    }

    // Ends an alert whose question no longer stands. Its completion still runs, with a response no button gives.
    static func withdraw(_ alert: NSAlert) {
        if let parent = alert.window.sheetParent {
            parent.endSheet(alert.window, returnCode: .abort)
        } else if NSApp.modalWindow === alert.window {
            NSApp.stopModal(withCode: .abort)
        }
    }

    // MARK: - The kinds

    // A command the person chose: the verb takes Return and stays plain (HIG Alerts, the Empty Trash rule).
    static func confirm(
        title: String,
        message: String = "",
        confirmButton: String,
        window: NSWindow? = nil
    ) async -> Bool {
        await ask(AlertContent(title: title, message: message, kind: .command(confirmButton)), in: window).answer == 0
    }

    // A loss the person did not choose and Save cannot prevent: the verb is red and Return does nothing.
    static func confirmLoss(
        title: String,
        message: String = "",
        confirmButton: String,
        window: NSWindow? = nil
    ) async -> Bool {
        await ask(AlertContent(title: title, message: message, kind: .loss(confirmButton)), in: window).answer == 0
    }

    // Outcomes to pick from. Nil is Cancel. `detail` is text the answer is given against, shown whole and revealed.
    static func choose(
        title: String,
        message: String = "",
        detail: String? = nil,
        choices: [AlertChoice],
        window: NSWindow? = nil
    ) async -> Int? {
        let content = AlertContent(title: title, message: message, kind: .choice(choices))
        let alert = makeAlert(content)
        if let detail {
            alert.accessoryView = revealedTextAccessory(detail, for: alert)
        }
        let response = await response(to: alert, in: window)
        return result(of: alert, kind: content.kind, response: response).answer
    }

    // Shown only to acknowledge; a failure goes through `showError` instead.
    static func showInfoSheet(
        title: String,
        message: String,
        window: NSWindow?
    ) {
        present(infoAlert(title: title, message: message), in: window)
    }

    static func infoAlert(title: String, message: String) -> NSAlert {
        makeAlert(AlertContent(title: title, message: message, kind: .acknowledge(), style: .informational))
    }

    // MARK: - Approvals

    // A request from outside the app (MCP) is awaited, never run modally: `NSApp.runModal` nested an event loop inside the
    // routing job. On a content window it is a critical sheet, so it never queues behind another; with none, an app-modal
    // level window over other apps.
    static func presentRequest(_ alert: NSAlert) async -> NSApplication.ModalResponse {
        let gate = ModalDecisionGate<NSApplication.ModalResponse>(cancellationOutcome: .success(.abort))
        let attention = AppActivationPolicyController.shared.requestAttention()
        let responder = DetachedAlertResponder(gate: gate)
        for (index, button) in alert.buttons.enumerated() {
            button.tag = NSApplication.ModalResponse.alertFirstButtonReturn.rawValue + index
            button.target = responder
            button.action = #selector(DetachedAlertResponder.answer(_:))
        }
        alert.layout()
        let window = alert.window
        let parent = resolveWindow(nil)
        gate.onResolve = { [weak window, weak parent] in
            AppActivationPolicyController.shared.endAttentionRequest(attention)
            guard let window else { return }
            if let parent, window.sheetParent === parent {
                parent.endSheet(window)
            }
            window.orderOut(nil)
            AppActivationPolicyController.shared.reevaluate(excluding: window)
        }
        // A sheet that ends any other way, or a parent window that closes under it, withdraws the request as a refusal.
        var parentClosing: (any NSObjectProtocol)?
        if let parent {
            parentClosing = NotificationCenter.default.addObserver(
                forName: NSWindow.willCloseNotification,
                object: parent,
                queue: .main
            ) { [weak gate] _ in
                MainActor.assumeIsolated { gate?.cancel() }
            }
            parent.beginCriticalSheet(window) { [weak gate] _ in gate?.cancel() }
        } else {
            window.level = .modalPanel
            window.center()
            window.makeKeyAndOrderFront(nil)
        }
        let response = (try? await gate.value()) ?? .abort
        if let parentClosing {
            NotificationCenter.default.removeObserver(parentClosing)
        }
        withExtendedLifetime(responder) {}
        return response
    }

    static func runQueryLinkApproval(connectionName: String, sql: String, databaseType: DatabaseType) async -> Bool {
        let gate = ModalDecisionGate<Bool>.confirmation()
        let opens = try? await runHostedDecision(
            title: String(localized: "Open a Query from a Link?"),
            fittingWidth: QueryLinkApprovalView.width,
            gate: gate,
            window: nil,
            rootView: QueryLinkApprovalView(
                connectionName: connectionName,
                sql: sql,
                databaseType: databaseType,
                onDecide: { gate.deliver(.success($0)) }
            )
        )
        return opens ?? false
    }

    // Pairing is a security decision, so the attached case is a critical sheet that never queues behind another.
    static func runPairingApproval(request: PairingRequest) async throws -> PairingApproval {
        let codeExpiresAt = Date.now.addingTimeInterval(PairingExchangeStore.exchangeWindow)
        let gate = ModalDecisionGate<PairingApproval>.pairing()
        return try await runHostedDecision(
            title: String(localized: "Approve Integration"),
            fittingWidth: 520,
            gate: gate,
            window: nil,
            rootView: PairingApprovalSheet(
                request: request,
                codeExpiresAt: codeExpiresAt,
                allowsHiddenConnectionListing: AppSettingsManager.shared.mcp.allowsHiddenConnectionListing,
                onComplete: { result in gate.deliver(result) }
            )
        )
    }

    // `informativeText` cannot scroll or select, and a request over MCP may reach a Mac with no window, so this has its own.
    static func runStatementConfirmation(
        title: String,
        subtitle: String,
        warning: String?,
        statements: [String],
        databaseType: DatabaseType,
        confirmTitle: String,
        isDestructive: Bool,
        window: NSWindow?
    ) async -> Bool {
        let gate = ModalDecisionGate<Bool>.confirmation()
        let presented = Binding<Bool>(
            get: { true },
            set: { isPresented in
                guard !isPresented else { return }
                gate.deliver(.success(false))
            }
        )
        let sheet = SQLReviewSheet(
            isPresented: presented,
            statements: statements,
            databaseType: databaseType,
            title: title,
            subtitle: subtitle,
            showsStatementsVerbatim: true,
            warning: warning,
            primaryAction: SQLReviewSheet.PrimaryAction(
                title: confirmTitle,
                isDestructive: isDestructive,
                takesDefaultAction: false,
                work: .immediate { gate.deliver(.success(true)) }
            ),
            fillsHeight: false
        )
        guard !Task.isCancelled else { return false }
        // A caller that gives up takes the review down as a no, the way Escape would.
        let confirmed = await withTaskCancellationHandler {
            try? await runHostedDecision(
                title: title,
                fittingWidth: SQLReviewSheet.width,
                gate: gate,
                window: window,
                rootView: sheet
            )
        } onCancel: {
            Task { @MainActor in gate.cancel() }
        }
        return confirmed ?? false
    }

    // Both arms await the gate: `NSApp.runModal` nested an event loop in the routing job. `sizingOptions = []` stays (#1872), so the size is measured here.
    static func runHostedDecision<Value: Sendable>(
        title: String,
        fittingWidth: CGFloat,
        gate: ModalDecisionGate<Value>,
        window: NSWindow?,
        rootView: some View
    ) async throws -> Value {
        // Resolved first: the decision lands on the parent's screen and the detached case passes no window.
        let parent = resolveWindow(window)
        let styleMask: NSWindow.StyleMask = [.titled, .closable]
        let budget = ModalDecisionWindowSizing.contentBudget(
            within: ModalDecisionWindowSizing.availableSize(for: parent),
            styleMask: styleMask
        )

        let host = NSHostingController(rootView: rootView)
        host.sizingOptions = []
        let fitted = host.sizeThatFits(in: ModalDecisionWindowSizing.proposal(width: fittingWidth, within: budget))
        host.view.frame = NSRect(
            origin: .zero,
            size: ModalDecisionWindowSizing.contentSize(fitting: fitted, within: budget)
        )

        let sheetWindow = decisionWindow(hosting: host, title: title, styleMask: styleMask, gate: gate)
        let attention = AppActivationPolicyController.shared.requestAttention()

        guard let parent else {
            gate.onResolve = { [weak sheetWindow] in
                AppActivationPolicyController.shared.endAttentionRequest(attention)
                guard let sheetWindow else { return }
                sheetWindow.close()
                AppActivationPolicyController.shared.reevaluate(excluding: sheetWindow)
            }
            // The app-modal alert level: over other apps, with the keyboard left where it is.
            sheetWindow.level = .modalPanel
            sheetWindow.center()
            sheetWindow.makeKeyAndOrderFront(nil)
            return try await gate.value()
        }

        gate.onResolve = { [weak sheetWindow] in
            AppActivationPolicyController.shared.endAttentionRequest(attention)
            guard let sheetWindow else { return }
            parent.endSheet(sheetWindow)
            sheetWindow.close()
        }
        parent.beginCriticalSheet(sheetWindow, completionHandler: nil)
        return try await gate.value()
    }

    static func decisionWindow<Value: Sendable>(
        hosting host: NSViewController,
        title: String,
        styleMask: NSWindow.StyleMask,
        gate: ModalDecisionGate<Value>
    ) -> ModalDecisionWindow {
        host.title = title
        let window = ModalDecisionWindow(contentViewController: host)
        window.styleMask = styleMask
        window.isReleasedWhenClosed = false
        // The HIG gives Escape to Cancel on every alert and sheet.
        window.onCancel = { [weak gate] in gate?.cancel() }

        let delegate = ModalDecisionWindowDelegate { [weak gate] in gate?.cancel() }
        gate.windowDelegate = delegate
        window.delegate = delegate
        return window
    }

    // MARK: - Save Changes Confirmation

    enum SaveConfirmationResult {
        case save, dontSave, cancel
    }

    static func confirmSaveChanges(
        title: String = String(localized: "Do you want to save changes?"),
        message: String,
        window: NSWindow? = nil
    ) async -> SaveConfirmationResult {
        let content = AlertContent(title: title, message: message, kind: .unsaved(canSave: true))
        switch await ask(content, in: window).answer {
        case 0: return .save
        case 1: return .dontSave
        default: return .cancel
        }
    }

    // MARK: - Ending a Transaction

    enum TransactionEndAnswer: Equatable, Sendable {
        case commit, rollBack, cancel
    }

    // A choice between outcomes: Commit keeps Return, Roll Back loses the work. Without Commit, a loss alert.
    static func transactionEndKind(_ prompt: TransactionEndPrompt) -> AlertKind {
        guard prompt.offersCommit else { return .loss(prompt.confirmButton) }
        return .choice([
            AlertChoice(String(localized: "Commit"), isDefault: true),
            AlertChoice(String(localized: "Roll Back"), isDestructive: true)
        ])
    }

    static func makeTransactionEndAlert(_ prompt: TransactionEndPrompt) -> NSAlert {
        makeAlert(AlertContent(title: prompt.title, message: prompt.message, kind: transactionEndKind(prompt)))
    }

    static func transactionEndAnswer(to response: NSApplication.ModalResponse, offersCommit: Bool) -> TransactionEndAnswer {
        let kind: AlertKind = offersCommit
            ? .choice([AlertChoice("", isDefault: true), AlertChoice("", isDestructive: true)])
            : .loss("")
        switch kind.role(for: response) {
        case .answer(0): return offersCommit ? .commit : .rollBack
        case .answer(1): return .rollBack
        default: return .cancel
        }
    }

    // On the window's frontmost sheet: work still running can hold a progress sheet there.
    static func answerTransactionEnd(_ prompt: TransactionEndPrompt, window: NSWindow?) async -> TransactionEndAnswer {
        let parent = resolveWindow(window).map(AlertOperationConfirming.frontmostSheet(of:))
        let clicked = await response(to: makeTransactionEndAlert(prompt), in: parent)
        return transactionEndAnswer(to: clicked, offersCommit: prompt.offersCommit)
    }

    // Quit and relaunch need the answer before they return.
    static func answerTransactionEndModally(_ prompt: TransactionEndPrompt) -> TransactionEndAnswer {
        transactionEndAnswer(to: makeTransactionEndAlert(prompt).runModal(), offersCommit: prompt.offersCommit)
    }

    // MARK: - Failures

    // Every failure goes through `ErrorPresentation`, so the fix is a button and the codes sit under Show Details.
    static func showError(
        _ presentation: ErrorPresentation,
        window: NSWindow? = nil,
        revealsDetails: Bool = false,
        perform: @escaping @MainActor (RecoveryAction) -> Void = { _ in }
    ) {
        let errorAlert = ErrorAlert(presentation, revealsDetails: revealsDetails)
        present(errorAlert.alert, in: window) { response in
            guard let action = errorAlert.action(for: response) else { return }
            perform(action)
        }
    }

    // A thrown error worded by its type; a cancel shows nothing. `retry` adds Try Again and runs it.
    static func showError(
        _ error: Error,
        title: String,
        window: NSWindow? = nil,
        connection: DatabaseConnection? = nil,
        losesData: Bool = false,
        retry: (@MainActor () -> Void)? = nil
    ) {
        guard var presentation = ErrorPresentationMapper.presentation(
            for: error,
            title: title,
            canEditConnection: connection != nil
        ) else { return }
        if retry != nil { presentation = presentation.offeringRetry() }
        if losesData { presentation = presentation.losingData() }
        showError(presentation, window: window) { action in
            RecoveryActionPerformer.perform(action, connection: connection, retry: retry)
        }
    }

    // A failure known only by its words, with no error value to map.
    static func showError(
        title: String,
        message: String,
        window: NSWindow? = nil,
        losesData: Bool = false
    ) {
        let presentation = ErrorPresentation(title: title, message: message)
        showError(losesData ? presentation.losingData() : presentation, window: window)
    }

    nonisolated static func errorInformativeText(message: String, recoverySuggestion: String?) -> String {
        let text = [message, recoverySuggestion]
            .compactMap { $0 }
            .filter { !$0.isEmpty }
            .joined(separator: "\n\n")
        return RevealedText(text).plainText
    }
}

// The target of a detached alert's buttons: their stock action ends a modal session the alert is not running.
@MainActor
private final class DetachedAlertResponder: NSObject {
    private let gate: ModalDecisionGate<NSApplication.ModalResponse>

    init(gate: ModalDecisionGate<NSApplication.ModalResponse>) {
        self.gate = gate
    }

    @objc func answer(_ sender: NSButton) {
        gate.deliver(.success(NSApplication.ModalResponse(rawValue: sender.tag)))
    }
}
