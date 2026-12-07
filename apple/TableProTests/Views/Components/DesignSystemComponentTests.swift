//
//  DesignSystemComponentTests.swift
//  TableProTests
//

import AppKit
import Foundation
import SwiftUI
@testable import TablePro
import Testing

@MainActor
struct StatePaneContentTests {
    @Test("An empty state carries its own words, symbol, actions and footnote")
    func emptyStateMapsItsFields() {
        let content = StatePaneContent(.empty(PaneState.Empty(
            title: "No Indexes",
            message: "This table has no indexes.",
            systemImage: "list.bullet",
            primary: PaneAction("Add Index", identifier: "add-index") {},
            secondary: [PaneAction("Learn More") {}],
            footnote: "Indexes speed up reads."
        )))
        #expect(content.kind == .empty)
        #expect(content.systemImage == "list.bullet")
        #expect(content.title == "No Indexes")
        #expect(content.message == "This table has no indexes.")
        #expect(content.primary?.title == "Add Index")
        #expect(content.secondary.map { $0.title } == ["Learn More"])
        #expect(content.actions.map { $0.id } == ["add-index", "Learn More"])
        #expect(content.footnote == "Indexes speed up reads.")
    }

    @Test("A filtered-empty state says no rows match and offers Clear Filter, then Edit Filter")
    func filteredEmptyUsesTheStandardWording() {
        let content = StatePaneContent(.filteredEmpty(subject: "orders", clear: {}, edit: {}))
        #expect(content.kind == .filteredEmpty)
        #expect(content.title == String(localized: "No Matching Rows"))
        #expect(content.message == String(format: String(localized: "No rows in %@ match the filter."), "orders"))
        #expect(content.primary?.title == String(localized: "Clear Filter"))
        #expect(content.primary?.identifier == "state-pane-clear-filter")
        #expect(content.secondary.map { $0.identifier } == ["state-pane-edit-filter"])
    }

    @Test("A filtered-empty state with nothing to edit and no subject still reads as a sentence")
    func filteredEmptyWithoutSubjectOrEdit() {
        let content = StatePaneContent(.filteredEmpty(subject: nil, clear: {}, edit: nil))
        #expect(content.message == String(localized: "No rows match the filter."))
        #expect(content.secondary.isEmpty)
        #expect(content.actions.count == 1)
    }

    @Test("A failure defaults to the warning symbol")
    func failureDefaultsItsSymbol() {
        let content = StatePaneContent(.failed(PaneState.Failure(title: "Could Not Load", message: "Timed out.")))
        #expect(content.kind == .failed)
        #expect(content.systemImage == "exclamationmark.triangle")
    }

    @Test("Loading has no symbol and offers its cancel as the only action")
    func loadingOffersCancel() {
        let content = StatePaneContent(.loading(PaneState.Loading(
            title: "Loading Rows",
            detail: nil,
            cancel: PaneAction("Stop") {}
        )))
        #expect(content.kind == .loading)
        #expect(content.systemImage == nil)
        #expect(content.actions.map { $0.title } == ["Stop"])
    }

    @Test("An unavailable state's one action is its primary")
    func unavailableMapsItsAction() {
        let content = StatePaneContent(.unavailable(PaneState.Unavailable(
            title: "No Connection",
            message: nil,
            systemImage: "bolt.horizontal",
            action: PaneAction("Reconnect") {}
        )))
        #expect(content.kind == .unavailable)
        #expect(content.primary?.title == "Reconnect")
        #expect(content.secondary.isEmpty)
    }

    @Test("VoiceOver reads the title and its cause as one label")
    func accessibilityLabelJoinsTitleAndMessage() {
        let withMessage = StatePaneContent(.failed(PaneState.Failure(title: "Could Not Load", message: "Timed out.")))
        #expect(withMessage.accessibilityLabel == "Could Not Load, Timed out.")

        let titleOnly = StatePaneContent(.unavailable(PaneState.Unavailable(
            title: "No Selection", message: "", systemImage: "square.dashed"
        )))
        #expect(titleOnly.accessibilityLabel == "No Selection")
    }

    @Test("EmptyStateView hands its fields to the pane, the footer as the footnote")
    func emptyStateViewWrapsThePane() {
        let view = EmptyStateView(
            icon: "link",
            title: "No Foreign Keys",
            description: "Nothing references another table.",
            actionTitle: "Add Foreign Key",
            action: {},
            secondaryActionTitle: "Import",
            secondaryAction: {},
            footerText: "Foreign keys keep rows consistent."
        )
        let content = StatePaneContent(view.state)
        #expect(content.kind == .empty)
        #expect(content.systemImage == "link")
        #expect(content.title == "No Foreign Keys")
        #expect(content.message == "Nothing references another table.")
        #expect(content.primary?.title == "Add Foreign Key")
        #expect(content.secondary.map { $0.title } == ["Import"])
        #expect(content.footnote == "Foreign keys keep rows consistent.")
    }

    @Test("A title with no action closure offers no button")
    func emptyStateViewDropsAnActionWithoutAClosure() {
        let content = StatePaneContent(EmptyStateView(icon: "tray", title: "Empty", actionTitle: "Add").state)
        #expect(content.actions.isEmpty)
    }
}

struct DialogFooterKeysTests {
    // HIG Alerts: a destructive action is never the default button, so Return does nothing there.
    @Test("A destructive primary takes no key; Cancel always takes Escape")
    func destructivePrimaryHasNoDefaultKey() {
        let destructive = DialogFooterKeys(primaryIsDestructive: true)
        #expect(destructive.primary == .none)
        #expect(destructive.cancel == .cancelAction)

        let plain = DialogFooterKeys(primaryIsDestructive: false)
        #expect(plain.primary == .defaultAction)
        #expect(plain.cancel == .cancelAction)
    }
}

@MainActor
struct NoticeBarContentTests {
    @Test("The severity is spoken, since its color sits on the symbol alone")
    func accessibilityLabelNamesTheSeverity() {
        let warning = NoticeBarContent(severity: .warning, message: "Safe Mode is on", detail: "Writes need approval.")
        #expect(warning.accessibilityLabel == String(localized: "Warning") + ", Safe Mode is on, Writes need approval.")

        let error = NoticeBarContent(severity: .error, message: "Lost the connection")
        #expect(error.accessibilityLabel == String(localized: "Error") + ", Lost the connection")

        let info = NoticeBarContent(severity: .info, message: "Read only")
        #expect(info.accessibilityLabel == "Read only")
    }

    @Test("An empty detail is dropped and at most two actions are kept")
    func detailAndActionsAreTrimmed() {
        let content = NoticeBarContent(
            severity: .warning,
            message: "Unsaved",
            detail: "",
            actions: [PaneAction("One") {}, PaneAction("Two") {}, PaneAction("Three") {}]
        )
        #expect(content.detail == nil)
        #expect(content.actions.map { $0.title } == ["One", "Two"])
    }
}

struct PendingChangeSummaryTests {
    private static let english = Locale(identifier: "en_US")

    @Test("The count agrees with its number and the parts follow it")
    func summaryReadsAsOneLine() {
        #expect(PendingChangeSummary(edited: 2, deleted: 1).text(locale: Self.english) == "3 changes: 2 edited, 1 deleted")
        #expect(PendingChangeSummary(added: 1, edited: 1, deleted: 1).text(locale: Self.english)
            == "3 changes: 1 added, 1 edited, 1 deleted")
    }

    @Test("A single kind of change is just the count")
    func singleKindIsTheCountAlone() {
        #expect(PendingChangeSummary(edited: 1).text(locale: Self.english) == "1 change")
        #expect(PendingChangeSummary(deleted: 4).text(locale: Self.english) == "4 changes")
        #expect(PendingChangeSummary().total == 0)
    }

    @Test("Each verb names its button")
    func verbsNameTheCommit() {
        #expect(PendingChangesVerb.save.title == String(localized: "Save"))
        #expect(PendingChangesVerb.apply.title == String(localized: "Apply"))
        #expect(PendingChangesVerb.create.title == String(localized: "Create"))
    }
}

@MainActor
struct StatusLineContentTests {
    @Test("Work with no start time reads as its title")
    func titleAlone() {
        #expect(StatusLineContent(title: "Loading…", since: nil).text() == "Loading…")
    }

    @Test("Work with a start time adds its elapsed seconds")
    func titleWithElapsedSeconds() {
        let start = ContinuousClock.now
        let text = StatusLineContent(title: "Running", since: start).text(at: start.advanced(by: .milliseconds(1_200)))
        let seconds = ToolbarActivity.elapsedText(since: start, now: start.advanced(by: .milliseconds(1_200)))
        #expect(text == String(format: String(localized: "%1$@, %2$@ s"), "Running", seconds))
        #expect(text.hasPrefix("Running, "))
    }
}

struct PageLabelTests {
    @Test("An exact total reads as the page of the count")
    func exactTotal() {
        let label = PageLabel(pagination: PaginationState(totalRowCount: 5_000, pageSize: 1_000, currentPage: 3, currentOffset: 2_000))
        #expect(label.text == "3 of 5")
        #expect(label.accessibilityValue == "Page 3 of 5")
    }

    @Test("An estimated total is marked as one")
    func estimatedTotal() {
        var pagination = PaginationState(totalRowCount: 5_000, pageSize: 1_000, currentPage: 2, currentOffset: 1_000)
        pagination.isApproximateRowCount = true
        let label = PageLabel(pagination: pagination)
        #expect(label.text == "2 of ~5")
        #expect(label.accessibilityValue == "Page 2 of 5")
    }

    @Test("No total names only the page")
    func unknownTotal() {
        let label = PageLabel(pagination: PaginationState(totalRowCount: nil, pageSize: 1_000, currentPage: 4, currentOffset: 3_000))
        #expect(label.text == "Page 4")
        #expect(label.accessibilityValue == "Page 4")
    }
}
