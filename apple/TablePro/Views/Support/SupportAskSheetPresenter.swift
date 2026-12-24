//
//  SupportAskSheetPresenter.swift
//  TablePro
//

import AppKit
import TableProFFI

@MainActor
internal protocol SupportAskPresenting: AnyObject {
    var isPresenting: Bool { get }

    /// Attaches the ask to `parent`. Returns false, and calls nothing, when it cannot. `offersSignIn`
    /// adds Sign In, for someone signed out who may have bought a license already.
    func present(
        usageDays: Int,
        offersSignIn: Bool,
        on parent: NSWindow,
        answer: @escaping (SupportAskAnswerTag) -> Void
    ) -> Bool

    /// Ends the ask with no answer, for someone the account now says has paid.
    func withdraw()
}

/// Runs the license ask as an alert sheet on the window in use: the HIG sends a choice between a
/// few buttons to an alert, and a sheet keeps it with the work it interrupts.
///
/// Every way the sheet can go reports exactly one answer: a button, Escape, which is Not Now, or
/// the window closing under it, which counts as Not Now too. AppKit never calls a sheet's handler
/// when its parent closes, so the presenter ends it when the parent says it will close.
@MainActor
internal final class SupportAskSheetPresenter: SupportAskPresenting {
    private var alert: NSAlert?
    private weak var parentWindow: NSWindow?
    private var report: ((SupportAskAnswerTag) -> Void)?
    private var parentCloseObserver: NSObjectProtocol?

    internal init() {}

    internal var isPresenting: Bool {
        alert != nil
    }

    internal func present(
        usageDays: Int,
        offersSignIn: Bool,
        on parent: NSWindow,
        answer: @escaping (SupportAskAnswerTag) -> Void
    ) -> Bool {
        guard alert == nil, parent.attachedSheet == nil else { return false }

        let alert = Self.makeAlert(usageDays: usageDays, offersSignIn: offersSignIn)
        self.alert = alert
        parentWindow = parent
        report = answer
        parentCloseObserver = NotificationCenter.default.addObserver(
            forName: NSWindow.willCloseNotification,
            object: parent,
            queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated { self?.parentWillClose() }
        }
        alert.beginSheetModal(for: parent) { [weak self, weak alert] response in
            guard let alert else { return }
            self?.finish(alert, with: Self.answer(for: response, offersSignIn: offersSignIn))
        }
        return true
    }

    // Return buys and Escape is Not Now, added last so it ends the stack (HIG Alerts: Cancel at the bottom of a stack);
    // Sign In takes neither key, so closing the sheet never signs in.
    internal static func makeAlert(usageDays: Int, offersSignIn: Bool) -> NSAlert {
        var paragraphs = [
            String(
                localized: """
                TablePro is free for everyone, at work too, and nothing free today will become paid. \
                It has no investors and sells no data, so licenses pay for every new release.
                """
            ),
            String(localized: "If TablePro saves you time, please buy a license.")
        ]
        if offersSignIn {
            paragraphs.append(String(localized: "Already bought one? Sign in to stop these requests."))
        }
        var choices = [AlertChoice(LicensePurchase.title, isDefault: true)]
        var identifiers = ["support-ask-buy"]
        if offersSignIn {
            choices.append(AlertChoice(String(localized: "Sign In")))
            identifiers.append("support-ask-sign-in")
        }
        identifiers.append("support-ask-not-now")
        let alert = AlertHelper.makeAlert(AlertContent(
            title: String(format: String(localized: "You've used TablePro on %lld different days."), usageDays),
            message: paragraphs.joined(separator: "\n\n"),
            kind: .choice(choices, cancel: String(localized: "Not Now")),
            style: .informational
        ))
        for (button, identifier) in zip(alert.buttons, identifiers) {
            button.setAccessibilityIdentifier(identifier)
        }
        return alert
    }

    /// The buttons in the order `makeAlert` adds them. Any other response, such as the cancel code
    /// a closing parent ends the sheet with, is Not Now.
    internal static func answer(for response: NSApplication.ModalResponse, offersSignIn: Bool) -> SupportAskAnswerTag {
        switch response {
        case .alertFirstButtonReturn: .buy
        case .alertSecondButtonReturn where offersSignIn: .signIn
        default: .notNow
        }
    }

    internal func withdraw() {
        guard let alert else { return }
        let parent = parentWindow
        // Cleared first, so the handler the end of the sheet runs finds no ask to answer.
        finish(alert, with: nil)
        if let parent, parent.attachedSheet === alert.window {
            parent.endSheet(alert.window, returnCode: .cancel)
        }
    }

    private func parentWillClose() {
        guard let alert else { return }
        let parent = parentWindow
        // Reported first, so the handler the end of the sheet may run finds the ask answered.
        finish(alert, with: .notNow)
        if let parent, parent.attachedSheet === alert.window {
            parent.endSheet(alert.window, returnCode: .cancel)
        }
    }

    private func finish(_ finished: NSAlert, with choice: SupportAskAnswerTag?) {
        guard alert === finished else { return }
        let reportAnswer = report

        alert = nil
        parentWindow = nil
        report = nil
        if let parentCloseObserver {
            NotificationCenter.default.removeObserver(parentCloseObserver)
        }
        parentCloseObserver = nil

        if let choice {
            reportAnswer?(choice)
        }
    }
}
