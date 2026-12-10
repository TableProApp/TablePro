//
//  PopoverEditorShell.swift
//  TablePro
//

import SwiftUI

// What a value popover says about the value it shows: the column, then its type in the server's words and, for a
// date, the zone it is edited in.
internal struct PopoverEditorHeading: Equatable {
    let title: String
    let detail: String?

    init(column: String?, detail: String? = nil) {
        title = column ?? String(localized: "Value")
        self.detail = detail.flatMap { $0.isEmpty ? nil : $0 }
    }

    // "timestamptz, UTC+07:00": the type first, as the inspector names it.
    static func detail(type: String?, zone: TimeZone? = nil) -> String? {
        let parts = [type.flatMap { $0.isEmpty ? nil : $0 }, zone.map(zoneName)].compactMap { $0 }
        return parts.isEmpty ? nil : parts.joined(separator: ", ")
    }

    static func zoneName(_ zone: TimeZone) -> String {
        let seconds = zone.secondsFromGMT()
        guard seconds != 0 else { return "UTC" }
        let sign = seconds < 0 ? "-" : "+"
        let minutes = abs(seconds) / 60
        return String(format: "UTC%@%02d:%02d", sign, minutes / 60, minutes % 60)
    }
}

// The footer an editing popover ends in. Done stages (DG-7: Save names the database write), Cancel drops the draft;
// a viewer has no footer, since closing it loses nothing.
internal struct PopoverEditorActions {
    let canDone: Bool
    let onCancel: () -> Void
    let onDone: () -> Void

    init(canDone: Bool = true, onCancel: @escaping () -> Void, onDone: @escaping () -> Void) {
        self.canDone = canDone
        self.onCancel = onCancel
        self.onDone = onDone
    }
}

// Every value popover from a cell or an inspector field: a heading, the editor, then Cancel and Done. No dividers or
// bars of its own: the popover draws the edge, and the editor's background separates it from the heading.
internal struct PopoverEditorShell<Accessory: View, Content: View>: View {
    private let heading: PopoverEditorHeading
    private let notice: String?
    private let actions: PopoverEditorActions?
    private let onOpenInWindow: (() -> Void)?
    private let accessory: Accessory
    private let content: Content

    init(
        _ heading: PopoverEditorHeading,
        notice: String? = nil,
        actions: PopoverEditorActions? = nil,
        onOpenInWindow: (() -> Void)? = nil,
        @ViewBuilder accessory: () -> Accessory,
        @ViewBuilder content: () -> Content
    ) {
        self.heading = heading
        self.notice = notice
        self.actions = actions
        self.onOpenInWindow = onOpenInWindow
        self.accessory = accessory()
        self.content = content()
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            header
            content
            if hasFooter {
                footer
            }
        }
        .padding(12)
    }

    private var hasFooter: Bool {
        actions != nil || onOpenInWindow != nil || notice != nil
    }

    private var header: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            VStack(alignment: .leading, spacing: 2) {
                Text(heading.title)
                    .font(.headline)
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .accessibilityAddTraits(.isHeader)
                    .accessibilityIdentifier("popover-editor-title")
                if let detail = heading.detail {
                    Text(detail)
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                        .accessibilityIdentifier("popover-editor-detail")
                }
            }
            Spacer(minLength: 8)
            accessory
        }
    }

    private var footer: some View {
        DialogFooter {
            if let notice {
                NoticeLabel(notice, severity: .error)
                    .font(.callout)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("popover-editor-notice")
            } else if let onOpenInWindow {
                Button(String(localized: "Open in Window")) { onOpenInWindow() }
                    .secondaryActionStyle()
                    .accessibilityIdentifier("popover-editor-open-in-window")
            }
        } actions: {
            if let actions {
                Button(String(localized: "Cancel")) { actions.onCancel() }
                    .keyboardShortcut(.cancelAction)
                    .secondaryActionStyle()
                    .accessibilityIdentifier("popover-editor-cancel")
                Button(String(localized: "Done")) { actions.onDone() }
                    .keyboardShortcut(.defaultAction)
                    .primaryActionStyle()
                    .disabled(!actions.canDone)
                    .accessibilityIdentifier("popover-editor-done")
            }
        }
    }
}

extension PopoverEditorShell where Accessory == EmptyView {
    init(
        _ heading: PopoverEditorHeading,
        notice: String? = nil,
        actions: PopoverEditorActions? = nil,
        onOpenInWindow: (() -> Void)? = nil,
        @ViewBuilder content: () -> Content
    ) {
        self.init(heading, notice: notice, actions: actions, onOpenInWindow: onOpenInWindow, accessory: { EmptyView() }, content: content)
    }
}
