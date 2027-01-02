//
//  LiveQueryBar.swift
//  TablePro
//

import SwiftUI
import TableProFFI

// Under the editor of a vault's query that can be edited together.
internal struct LiveQueryBar: View {
    let session: LiveQuerySession?
    let isJoining: Bool
    let nameOf: @MainActor (String) -> String
    let onJoin: @MainActor () -> Void
    let onLeave: @MainActor () -> Void
    let onGoTo: @MainActor (LivePersonInfo) -> Void

    var body: some View {
        HStack(spacing: 8) {
            if let session {
                LiveQueryStatus(session: session, nameOf: nameOf, onGoTo: onGoTo)
                Spacer(minLength: 8)
                Button(String(localized: "Leave"), action: onLeave)
                    .help(String(localized: "Stop editing together. Your text stays in this tab."))
                    .accessibilityIdentifier("live-query-leave")
            } else if isJoining {
                ProgressView()
                    .accessibilityHidden(true)
                Text("Joining…")
                    .foregroundStyle(.secondary)
                Spacer(minLength: 0)
            } else {
                Spacer(minLength: 0)
                Button(String(localized: "Edit Together"), action: onJoin)
                    .help(String(localized: "Share what you type here with everyone who edits this query too"))
                    .accessibilityIdentifier("live-query-join")
            }
        }
        .controlSize(.small)
        .padding(.horizontal, 12)
        .padding(.vertical, 4)
        .accessibilityElement(children: .contain)
        .accessibilityLabel(String(localized: "Edit Together"))
    }
}

private struct LiveQueryStatus: View {
    @ObservedObject var session: LiveQuerySession
    let nameOf: @MainActor (String) -> String
    let onGoTo: @MainActor (LivePersonInfo) -> Void

    private var people: [LivePersonInfo] { LivePeople.once(session.state.people) }

    var body: some View {
        let status = LiveQueryText.status(session.state.phase, people: people.map { nameOf($0.account) })
        if case .stopped = session.state.phase, !session.reading.hasJoined {
            // The notice above the text says that it never began.
            EmptyView()
        } else if session.state.phase == .together, !people.isEmpty {
            Menu(status) {
                ForEach(people, id: \.account) { person in
                    Button(String(format: String(localized: "Go to Cursor of %@"), nameOf(person.account))) { onGoTo(person) }
                        .disabled(person.selections.isEmpty)
                }
            }
            .menuStyle(.borderlessButton)
            .fixedSize()
            .accessibilityIdentifier("live-query-people")
        } else {
            Text(verbatim: status)
                .foregroundStyle(.secondary)
                .lineLimit(1)
                .truncationMode(.tail)
                .help(status)
                .accessibilityIdentifier("live-query-status")
        }
    }
}

internal enum LivePeople {
    // Somebody with the query open on two devices is one person.
    static func once(_ people: [LivePersonInfo]) -> [LivePersonInfo] {
        var seen: Set<String> = []
        return people.filter { seen.insert($0.account).inserted }
    }
}

internal struct LiveQueryNotice: View {
    let text: LiveNoticeText
    let actions: [PaneAction]
    let onDismiss: (() -> Void)?

    var body: some View {
        NoticeBar(
            severity: text.severity,
            message: text.title,
            detail: text.detail,
            actions: actions,
            detailLineLimit: 3,
            onDismiss: onDismiss
        )
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("live-query-notice")
    }
}
