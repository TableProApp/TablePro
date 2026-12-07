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
    // One key equivalent per button: Return comes off confirm and Escape stays on Cancel; set now, as `hasDestructiveAction` waits for layout.
    static func addConfirmAndCancel(
        to alert: NSAlert,
        confirmButton: String,
        cancelButton: String
    ) {
        let confirm = alert.addButton(withTitle: confirmButton)
        confirm.hasDestructiveAction = true
        confirm.keyEquivalent = ""
        addCancelButton(to: alert, title: cancelButton)
    }

    // `NSAlert` finds Cancel by its title, which a translation breaks, so the binding is explicit.
    @discardableResult
    static func addCancelButton(to alert: NSAlert, title: String) -> NSButton {
        let cancel = alert.addButton(withTitle: title)
        cancel.keyEquivalent = "\u{1B}"
        return cancel
    }

    // A hand-built text view in a scroll view lays out no text until told to grow and track its width.
    static func scrollingTextAccessory(_ text: String) -> NSScrollView {
        let scroll = NSScrollView(frame: NSRect(x: 0, y: 0, width: 380, height: 140))
        scroll.hasVerticalScroller = true
        scroll.borderType = .bezelBorder

        let textView = NSTextView(frame: NSRect(origin: .zero, size: scroll.contentSize))
        textView.isEditable = false
        textView.drawsBackground = false
        textView.font = .monospacedSystemFont(ofSize: NSFont.smallSystemFontSize, weight: .regular)
        textView.autoresizingMask = [.width]
        textView.isVerticallyResizable = true
        textView.isHorizontallyResizable = false
        textView.maxSize = NSSize(width: CGFloat.greatestFiniteMagnitude, height: CGFloat.greatestFiniteMagnitude)
        textView.textContainer?.widthTracksTextView = true
        textView.textContainer?.containerSize = NSSize(
            width: scroll.contentSize.width,
            height: CGFloat.greatestFiniteMagnitude
        )
        textView.string = text

        scroll.documentView = textView
        return scroll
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

    // MARK: - Confirmations

    // Confirm keeps Return here: `confirmDestructive` takes it off for destroying, which is wrong for a step already asked for.
    static func confirm(
        title: String,
        message: String,
        confirmButton: String,
        cancelButton: String = String(localized: "Cancel"),
        window: NSWindow? = nil
    ) async -> Bool {
        let alert = NSAlert()
        alert.messageText = title
        alert.informativeText = message
        alert.alertStyle = .informational
        alert.addButton(withTitle: confirmButton)
        Self.addCancelButton(to: alert, title: cancelButton)
        return await response(to: alert, in: window) == .alertFirstButtonReturn
    }

    // MARK: - Destructive Confirmations

    static func confirmDestructive(
        title: String,
        message: String,
        confirmButton: String = String(localized: "OK"),
        cancelButton: String = String(localized: "Cancel"),
        window: NSWindow? = nil
    ) async -> Bool {
        let alert = NSAlert()
        alert.messageText = title
        alert.informativeText = message
        alert.alertStyle = .warning
        Self.addConfirmAndCancel(to: alert, confirmButton: confirmButton, cancelButton: cancelButton)
        return await response(to: alert, in: window) == .alertFirstButtonReturn
    }

    // MARK: - Critical Confirmations

    static func confirmCritical(
        title: String,
        message: String,
        confirmButton: String = String(localized: "Execute"),
        cancelButton: String = String(localized: "Cancel"),
        window: NSWindow? = nil
    ) async -> Bool {
        let alert = NSAlert()
        alert.messageText = title
        alert.informativeText = message
        alert.alertStyle = .critical
        Self.addConfirmAndCancel(to: alert, confirmButton: confirmButton, cancelButton: cancelButton)
        return await response(to: alert, in: window) == .alertFirstButtonReturn
    }

    // MARK: - Cross-Process Approval

    // No alert can bind both keys to Deny, so the decision window takes Escape and the view gives Deny Return.
    static func runCrossProcessApproval(
        title: String,
        message: String,
        confirm: String,
        cancel: String
    ) async -> Bool {
        let gate = ModalDecisionGate<Bool>.confirmation()
        let allowed = try? await runHostedDecision(
            title: title,
            fittingWidth: CrossProcessApprovalView.width,
            gate: gate,
            window: nil,
            rootView: CrossProcessApprovalView(
                title: title,
                message: message,
                allowTitle: confirm,
                denyTitle: cancel,
                onDecide: { gate.deliver(.success($0)) }
            )
        )
        return allowed ?? false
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
            )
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
    private static func runHostedDecision<Value: Sendable>(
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
        message: String,
        window: NSWindow? = nil
    ) async -> SaveConfirmationResult {
        let alert = NSAlert()
        alert.messageText = String(localized: "Do you want to save changes?")
        alert.informativeText = message
        alert.alertStyle = .warning

        // `NSDocument`'s order: Save, Cancel, then Don't Save on Cmd+D.
        alert.addButton(withTitle: String(localized: "Save"))
        alert.addButton(withTitle: String(localized: "Cancel"))
        let dontSaveButton = alert.addButton(withTitle: String(localized: "Don't Save"))
        dontSaveButton.hasDestructiveAction = true
        dontSaveButton.keyEquivalent = "d"
        dontSaveButton.keyEquivalentModifierMask = .command

        switch await response(to: alert, in: window) {
        case .alertFirstButtonReturn: return .save
        case .alertThirdButtonReturn: return .dontSave
        default: return .cancel
        }
    }

    // MARK: - Ending a Transaction

    enum TransactionEndAnswer: Equatable, Sendable {
        case commit, rollBack, cancel
    }

    // The Save alert's order: Commit keeps Return, Cancel takes Escape, Roll Back takes no key. Without Commit, the roll-back alert.
    static func makeTransactionEndAlert(_ prompt: TransactionEndPrompt) -> NSAlert {
        let alert = NSAlert()
        alert.messageText = prompt.title
        alert.informativeText = prompt.message
        alert.alertStyle = .warning
        guard prompt.offersCommit else {
            addConfirmAndCancel(to: alert, confirmButton: prompt.confirmButton, cancelButton: String(localized: "Cancel"))
            return alert
        }
        let commit = alert.addButton(withTitle: String(localized: "Commit"))
        commit.keyEquivalent = "\r"
        addCancelButton(to: alert, title: String(localized: "Cancel"))
        let rollBack = alert.addButton(withTitle: String(localized: "Roll Back"))
        rollBack.hasDestructiveAction = true
        rollBack.keyEquivalent = ""
        return alert
    }

    static func transactionEndAnswer(to response: NSApplication.ModalResponse, offersCommit: Bool) -> TransactionEndAnswer {
        switch response {
        case .alertFirstButtonReturn:
            return offersCommit ? .commit : .rollBack
        case .alertThirdButtonReturn where offersCommit:
            return .rollBack
        default:
            return .cancel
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

    // MARK: - Three-Way Confirmations

    // `detail` is the text the answer is given against, so it goes whole into a scrolling box that reveals invisible
    // characters; `informativeText` does neither. An overlay scroller would hide that more is below.
    static func confirmThreeWay(
        title: String,
        message: String,
        detail: String? = nil,
        first: String,
        second: String,
        third: String,
        window: NSWindow? = nil
    ) async -> Int {
        let alert = NSAlert()
        alert.messageText = title
        alert.informativeText = message
        if let detail {
            let box = scrollingTextAccessory(RevealedText(detail).plainText)
            box.scrollerStyle = .legacy
            box.autohidesScrollers = true
            alert.accessoryView = box
        }
        alert.alertStyle = .warning
        alert.addButton(withTitle: first)
        alert.addButton(withTitle: second)
        alert.addButton(withTitle: third)

        switch await response(to: alert, in: window) {
        case .alertFirstButtonReturn: return 0
        case .alertSecondButtonReturn: return 1
        case .alertThirdButtonReturn: return 2
        default: return 2
        }
    }

    // MARK: - Error / Info Sheets

    static func showErrorSheet(
        title: String,
        message: String,
        recoverySuggestion: String? = nil,
        window: NSWindow?
    ) {
        present(errorAlert(title: title, message: message, recoverySuggestion: recoverySuggestion), in: window)
    }

    static func showErrorSheet(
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

    static func errorAlert(title: String, message: String, recoverySuggestion: String? = nil) -> NSAlert {
        let alert = NSAlert()
        alert.messageText = title
        alert.informativeText = errorInformativeText(message: message, recoverySuggestion: recoverySuggestion)
        alert.alertStyle = .critical
        alert.addButton(withTitle: String(localized: "OK"))
        return alert
    }

    static func showRecoverableErrorSheet(
        title: String,
        message: String,
        recoverySuggestion: String?,
        recoveryTitle: String,
        window: NSWindow?,
        onRecover: @escaping @MainActor () -> Void
    ) {
        let alert = NSAlert()
        alert.messageText = title
        alert.informativeText = errorInformativeText(message: message, recoverySuggestion: recoverySuggestion)
        alert.alertStyle = .warning
        alert.addButton(withTitle: recoveryTitle)
        addCancelButton(to: alert, title: String(localized: "Cancel"))
        present(alert, in: window) { response in
            guard response == .alertFirstButtonReturn else { return }
            onRecover()
        }
    }

    nonisolated static func errorInformativeText(message: String, recoverySuggestion: String?) -> String {
        let text = [message, recoverySuggestion]
            .compactMap { $0 }
            .filter { !$0.isEmpty }
            .joined(separator: "\n\n")
        return RevealedText(text).plainText
    }

    static func showInfoSheet(
        title: String,
        message: String,
        window: NSWindow?
    ) {
        present(infoAlert(title: title, message: message), in: window)
    }

    static func infoAlert(title: String, message: String) -> NSAlert {
        let alert = NSAlert()
        alert.messageText = title
        alert.informativeText = message
        alert.alertStyle = .informational
        alert.addButton(withTitle: String(localized: "OK"))
        return alert
    }
}
