//
//  NoticeBar.swift
//  TablePro
//

import SwiftUI

struct NoticeBarContent {
    static let maximumActions = 3

    let severity: NoticeSeverity
    let message: String
    let detail: String?
    // A second fact, on its own line so a long detail never cuts it off.
    let note: String?
    let actions: [PaneAction]

    init(
        severity: NoticeSeverity,
        message: String,
        detail: String? = nil,
        note: String? = nil,
        actions: [PaneAction] = []
    ) {
        self.severity = severity
        self.message = message
        self.detail = detail.flatMap { $0.isEmpty ? nil : $0 }
        self.note = note
        self.actions = Array(actions.prefix(Self.maximumActions))
    }

    // The hue sits on the symbol alone, so the severity is said in words for VoiceOver.
    var accessibilityLabel: String {
        let parts = [Self.severityName(severity), message, detail, note].compactMap { $0 }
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

// The one notice over content: a symbol by severity (or progress while work runs), a title over a secondary line, up to
// three text actions at the content's own control size, and a close button only where dismissing loses nothing. It sits on
// the content's own background, never a bar material or glass, and draws no divider.
struct NoticeBar: View {
    private let content: NoticeBarContent
    private let showsProgress: Bool
    private let systemImage: String?
    private let messageLineLimit: Int
    private let detailLineLimit: Int
    private let detailIdentifier: String?
    private let stacksActions: Bool
    private let onDismiss: (() -> Void)?

    init(
        severity: NoticeSeverity,
        message: String,
        detail: String? = nil,
        note: String? = nil,
        actions: [PaneAction] = [],
        showsProgress: Bool = false,
        systemImage: String? = nil,
        messageLineLimit: Int = 1,
        detailLineLimit: Int = 2,
        detailIdentifier: String? = nil,
        stacksActions: Bool = false,
        onDismiss: (() -> Void)? = nil
    ) {
        content = NoticeBarContent(severity: severity, message: message, detail: detail, note: note, actions: actions)
        self.showsProgress = showsProgress
        self.systemImage = systemImage
        self.messageLineLimit = messageLineLimit
        self.detailLineLimit = detailLineLimit
        self.detailIdentifier = detailIdentifier
        self.stacksActions = stacksActions
        self.onDismiss = onDismiss
    }

    // Two buttons fit beside the text in the narrowest pane. A third one would squeeze it to a few letters a line there,
    // so the buttons go under it. A caller whose title and button are both long in a sidebar asks for that itself.
    var body: some View {
        Group {
            if stacksActions {
                stacked
            } else if content.actions.count > 2 {
                ViewThatFits(in: .horizontal) {
                    row(textMinimumWidth: Self.textMinimumWidth)
                    stacked
                }
            } else {
                row(textMinimumWidth: nil)
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .accessibilityElement(children: .contain)
    }

    private static let textMinimumWidth: CGFloat = 200

    private func row(textMinimumWidth: CGFloat?) -> some View {
        HStack(alignment: .center, spacing: 10) {
            lead
                .frame(minWidth: textMinimumWidth, idealWidth: textMinimumWidth, maxWidth: .infinity, alignment: .leading)
            buttons
            dismissButton
        }
    }

    private var stacked: some View {
        VStack(alignment: .trailing, spacing: 8) {
            HStack(alignment: .top, spacing: 10) {
                lead
                dismissButton
            }
            HStack(spacing: 10) {
                buttons
            }
        }
    }

    private var lead: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            symbol
            text
                .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    private var buttons: some View {
        ForEach(content.actions) { action in
            Button(role: action.role == .destructive ? .destructive : nil) {
                action.perform()
            } label: {
                Text(action.title)
            }
            .identified(by: action.identifier)
        }
    }

    @ViewBuilder
    private var dismissButton: some View {
        if let onDismiss {
            Button(String(localized: "Dismiss"), systemImage: "xmark", action: onDismiss)
                .labelStyle(.iconControl)
                .buttonStyle(.borderless)
                .help(String(localized: "Dismiss"))
        }
    }

    @ViewBuilder
    private var symbol: some View {
        if showsProgress {
            ProgressView()
                .controlSize(.small)
                .accessibilityHidden(true)
        } else {
            Image(systemName: systemImage ?? content.severity.symbolName)
                .symbolRenderingMode(.hierarchical)
                .foregroundStyle(content.severity.tint)
                .accessibilityHidden(true)
        }
    }

    private var text: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(content.message)
                .font(.body.weight(.semibold))
                .lineLimit(messageLineLimit)
                .truncationMode(.middle)
                .fixedSize(horizontal: false, vertical: true)
            if let detail = content.detail {
                Text(detail)
                    .foregroundStyle(.secondary)
                    .lineLimit(detailLineLimit)
                    .truncationMode(.tail)
                    .fixedSize(horizontal: false, vertical: true)
                    .textSelection(.enabled)
                    .help(detail)
                    .identified(by: detailIdentifier)
            }
            if let note = content.note {
                Text(note)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .accessibilityElement(children: detailIdentifier == nil ? .ignore : .contain)
        .accessibilityLabel(content.accessibilityLabel)
    }
}

// Copies a notice's text. The pasteboard change is the feedback; VoiceOver hears it said.
struct NoticeCopyAction {
    static func make(_ title: String, text: String, identifier: String? = nil) -> PaneAction {
        PaneAction(title, identifier: identifier) {
            ClipboardService.shared.writeText(text)
            AccessibilityAnnouncement.post(String(localized: "Copied to clipboard"))
        }
    }
}

#Preview {
    VStack(spacing: 0) {
        NoticeBar(
            severity: .warning,
            message: "Connected with a warning",
            detail: "ORA-28002: the password will expire within 7 days",
            actions: [NoticeCopyAction.make("Copy Warning", text: "ORA-28002")],
            onDismiss: {}
        )
        NoticeBar(severity: .error, message: "Syntax Error", detail: "near \"Album\": syntax error", onDismiss: {})
        NoticeBar(severity: .info, message: "Reconnecting to “Shop”", detail: "Attempt 2 of 10", showsProgress: true)
        Spacer()
    }
    .frame(width: 640, height: 260)
}
