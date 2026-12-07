//
//  NoticeBar.swift
//  TablePro
//

import SwiftUI

struct NoticeBarContent {
    static let maximumActions = 2

    let severity: NoticeSeverity
    let message: String
    let detail: String?
    let actions: [PaneAction]

    init(severity: NoticeSeverity, message: String, detail: String? = nil, actions: [PaneAction] = []) {
        self.severity = severity
        self.message = message
        self.detail = detail.flatMap { $0.isEmpty ? nil : $0 }
        self.actions = Array(actions.prefix(Self.maximumActions))
    }

    // The hue sits on the symbol alone, so the severity is said in words for VoiceOver.
    var accessibilityLabel: String {
        let parts = [Self.severityName(severity), message, detail].compactMap { $0 }
        return parts.joined(separator: ", ")
    }

    private static func severityName(_ severity: NoticeSeverity) -> String? {
        switch severity {
        case .warning: String(localized: "Warning")
        case .error: String(localized: "Error")
        case .success: nil
        case .info: nil
        }
    }
}

// A notice over content: it sits on the content's own background, never a bar material or glass.
struct NoticeBar: View {
    private let content: NoticeBarContent
    private let onDismiss: (() -> Void)?

    init(
        severity: NoticeSeverity,
        message: String,
        detail: String? = nil,
        actions: [PaneAction] = [],
        onDismiss: (() -> Void)? = nil
    ) {
        content = NoticeBarContent(severity: severity, message: message, detail: detail, actions: actions)
        self.onDismiss = onDismiss
    }

    var body: some View {
        PaneNoticeBar(severity: content.severity, onBar: false, onDismiss: onDismiss) {
            PaneNoticeText(title: content.message, detail: content.detail)
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(content.accessibilityLabel)
        } actions: {
            ForEach(content.actions) { action in
                Button(role: action.role == .destructive ? .destructive : nil) {
                    action.perform()
                } label: {
                    Text(action.title)
                }
                .identified(by: action.identifier)
            }
        }
        .accessibilityElement(children: .contain)
    }
}
