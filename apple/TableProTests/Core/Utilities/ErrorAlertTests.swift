//
//  ErrorAlertTests.swift
//  TableProTests
//

import AppKit
@testable import TablePro
import TableProUIModels
import Testing

@MainActor
private final class ActionRecorder {
    var performed: [RecoveryAction] = []
}

@MainActor
struct ErrorAlertTests {
    private static let escape = "\u{1B}"
    private static let returnKey = "\r"

    // The notice kept only the first fix, so a TLS failure offered Edit Connection and no Try Again.
    @Test("A pane's error notice offers every fix, then the details")
    func noticeOffersEveryFix() {
        let presentation = ErrorPresentation(
            title: "Could Not Load Value",
            message: "SSL handshake failed.",
            details: "SSL error 1",
            actions: [.editConnection, .retry]
        )
        let actions = ErrorPresentationActions(presentation) { _ in }
        #expect(actions.all.map { $0.title } == [
            RecoveryAction.editConnection.title, RecoveryAction.retry.title, String(localized: "Show Details"),
        ])
    }

    @Test("An error with nothing to do shows OK alone, on Return")
    func plainErrorShowsOK() {
        let alert = ErrorAlert(ErrorPresentation(title: "Could Not Save", message: "Disk full."))

        #expect(alert.alert.buttons.map { $0.title } == [String(localized: "OK")])
        #expect(alert.alert.buttons[0].keyEquivalent == Self.returnKey)
        #expect(alert.alert.messageText == "Could Not Save")
        #expect(alert.alert.informativeText == "Disk full.")
        #expect(alert.detailsButton == nil)
    }

    @Test("The fix takes Return, Try Again follows, and Cancel takes Escape")
    func recoveryButtonsInOrder() {
        let presentation = ErrorPresentation(
            title: "Sign-In Failed",
            message: "password authentication failed",
            actions: [.editConnection]
        ).offeringRetry()
        let alert = ErrorAlert(presentation)
        let buttons = alert.alert.buttons

        #expect(buttons.map { $0.title } == [
            String(localized: "Edit Connection…"), String(localized: "Try Again"), String(localized: "Cancel"),
        ])
        #expect(buttons[0].keyEquivalent == Self.returnKey)
        #expect(buttons[2].keyEquivalent == Self.escape)
        #expect(buttons.filter { $0.keyEquivalent == Self.returnKey }.count == 1)
    }

    @Test("Each button's response names its action, and Cancel and OK name none")
    func responsesMapToActions() {
        let presentation = ErrorPresentation(title: "T", message: "M", actions: [.editConnection, .retry])
        let alert = ErrorAlert(presentation)

        #expect(alert.action(for: .alertFirstButtonReturn) == .editConnection)
        #expect(alert.action(for: .alertSecondButtonReturn) == .retry)
        #expect(alert.action(for: .alertThirdButtonReturn) == nil)
        #expect(alert.action(for: .abort) == nil)
    }

    @Test("Show Details opens the raw codes in place, without ending the alert, and closes them again")
    func showDetailsTogglesInPlace() throws {
        let presentation = ErrorPresentation(title: "T", message: "M", details: "SQLSTATE: 42P01", actions: [.retry])
        let alert = ErrorAlert(presentation)
        let button = try #require(alert.detailsButton)
        alert.alert.layout()
        let closedHeight = alert.alert.window.frame.height

        #expect(button.keyEquivalent.isEmpty)
        #expect(button.target === alert)
        #expect(!alert.showsDetails)

        button.performClick(nil)
        let details = try #require(alert.alert.accessoryView)
        #expect(alert.showsDetails)
        #expect(button.title == String(localized: "Hide Details"))
        #expect(alert.alert.window.frame.height > closedHeight)
        #expect(details.window === alert.alert.window)

        button.performClick(nil)
        #expect(!alert.showsDetails)
        #expect(details.superview == nil)
        #expect(button.title == String(localized: "Show Details"))
    }

    @Test("An alert opened from a pane's Show Details starts with them shown")
    func revealedDetails() throws {
        let presentation = ErrorPresentation(title: "T", message: "M", details: "code 7")
        let alert = ErrorAlert(presentation, revealsDetails: true)

        #expect(alert.showsDetails)
        #expect(try #require(alert.detailsButton).title == String(localized: "Hide Details"))
    }

    @Test("A failure pane puts the fix first and Show Details last")
    func failurePaneActions() {
        let presentation = ErrorPresentation(
            title: "Couldn't Load Table Info",
            message: "permission denied",
            details: "SQLSTATE: 42501",
            actions: [.editConnection, .retry]
        )
        let content = StatePaneContent(PaneState.failed(presentation) { _ in })

        #expect(content.kind == .failed)
        #expect(content.title == "Couldn't Load Table Info")
        #expect(content.message == "permission denied")
        #expect(content.primary?.title == String(localized: "Edit Connection…"))
        #expect(content.secondary.map { $0.title } == [String(localized: "Try Again"), String(localized: "Show Details")])
    }

    @Test("A failure pane's buttons perform their own action")
    func failurePanePerforms() {
        let recorder = ActionRecorder()
        let presentation = ErrorPresentation(title: "T", message: "M", actions: [.retry])
        let content = StatePaneContent(PaneState.failed(presentation) { recorder.performed.append($0) })

        content.primary?.perform()

        #expect(recorder.performed == [.retry])
        #expect(content.secondary.isEmpty)
    }
}
