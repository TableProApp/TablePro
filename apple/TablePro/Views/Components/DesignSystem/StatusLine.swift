//
//  StatusLine.swift
//  TablePro
//

import SwiftUI

struct StatusLineContent: Equatable {
    let title: String
    let since: ContinuousClock.Instant?

    func text(at now: ContinuousClock.Instant = .now) -> String {
        guard let since else { return title }
        return String(
            format: String(localized: "%1$@, %2$@ s", comment: "Work in progress and its elapsed seconds, as in Running, 1.2 s"),
            title,
            ToolbarActivity.elapsedText(since: since, now: now)
        )
    }
}

// Work in flight: a system progress indicator and the words for it, never a bare spinner.
struct StatusLine: View {
    struct Cancel {
        let title: String
        var help: String?
        var isEnabled = true
        var identifier: String?
        let perform: @MainActor () -> Void
    }

    private let content: StatusLineContent
    private let cancel: Cancel?
    private let identifier: String?

    init(_ title: String, since: ContinuousClock.Instant? = nil, identifier: String? = nil, cancel: Cancel? = nil) {
        content = StatusLineContent(title: title, since: since)
        self.identifier = identifier
        self.cancel = cancel
    }

    var body: some View {
        HStack(spacing: 4) {
            if content.since == nil {
                line(content.text())
            } else {
                TimelineView(.periodic(from: .now, by: 0.1)) { _ in
                    line(content.text())
                }
            }
            if let cancel {
                Button(cancel.title, systemImage: "stop.circle.fill") {
                    cancel.perform()
                }
                .labelStyle(.iconControl)
                .foregroundStyle(.secondary)
                .buttonStyle(.plain)
                .disabled(!cancel.isEnabled)
                .help(cancel.help ?? cancel.title)
                .identified(by: cancel.identifier)
            }
        }
        .controlSize(.small)
    }

    private func line(_ text: String) -> some View {
        HStack(spacing: 4) {
            ProgressView()
                .controlSize(.small)
            Text(text)
                .font(.caption.monospacedDigit())
                .foregroundStyle(.secondary)
                .lineLimit(1)
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(text)
        .identified(by: identifier)
    }
}
