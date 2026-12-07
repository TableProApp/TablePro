import Foundation
import Testing

import TableProUIModels

struct ErrorPresentationTests {
    @Test("The first action is the primary one and the rest follow in order")
    func primaryThenSecondary() {
        let presentation = ErrorPresentation(
            title: "Can't Connect",
            message: "Connection refused.",
            actions: [.openPluginSettings(pluginId: "com.example"), .retry]
        )
        #expect(presentation.primaryAction == .openPluginSettings(pluginId: "com.example"))
        #expect(presentation.secondaryActions == [.retry])
    }

    @Test("An action listed twice shows once")
    func duplicateActionsCollapse() {
        let presentation = ErrorPresentation(title: "T", message: "M", actions: [.retry, .editConnection, .retry])
        #expect(presentation.actions == [.retry, .editConnection])
    }

    @Test("Try Again follows the error's own fix, and is the only action when there is none")
    func retryFollowsTheFix() {
        let fixable = ErrorPresentation(title: "T", message: "M", actions: [.editConnection]).offeringRetry()
        #expect(fixable.actions == [.editConnection, .retry])

        let plain = ErrorPresentation(title: "T", message: "M").offeringRetry()
        #expect(plain.actions == [.retry])
        #expect(plain.offeringRetry().actions == [.retry])
    }

    @Test("Details that repeat the message or are blank are not offered")
    func repeatedDetailsAreDropped() {
        #expect(!ErrorPresentation(title: "T", message: "Refused.", details: "Refused.").offersDetails)
        #expect(!ErrorPresentation(title: "T", message: "Refused.", details: " \n").offersDetails)
        #expect(ErrorPresentation(title: "T", message: "Refused.", details: "SQLSTATE 08001").offersDetails)
    }

    @Test("A suggestion that repeats the message is dropped")
    func repeatedSuggestionIsDropped() {
        let presentation = ErrorPresentation(title: "T", message: "Check the host.", recoverySuggestion: "Check the host.")
        #expect(presentation.recoverySuggestion == nil)
    }

    @Test("A new title keeps everything else")
    func retitleKeepsTheRest() {
        let original = ErrorPresentation(
            title: "Old",
            message: "M",
            recoverySuggestion: "S",
            details: "D",
            actions: [.showInFinder(URL(fileURLWithPath: "/tmp"))]
        )
        let retitled = original.retitled("New")
        #expect(retitled.title == "New")
        #expect(retitled.message == original.message)
        #expect(retitled.recoverySuggestion == original.recoverySuggestion)
        #expect(retitled.details == original.details)
        #expect(retitled.actions == original.actions)
    }
}
