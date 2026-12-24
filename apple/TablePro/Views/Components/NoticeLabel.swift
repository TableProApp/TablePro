//
//  NoticeLabel.swift
//  TablePro
//

import AppKit
import SwiftUI

internal enum NoticeSeverity: Equatable, Sendable {
    case warning
    case error
    case success
    case info

    // Error and warning differ by shape, not only hue: nothing is told by color alone.
    internal var symbolName: String {
        switch self {
        case .warning: "exclamationmark.triangle.fill"
        case .error: "xmark.octagon.fill"
        case .success: "checkmark.circle.fill"
        case .info: "info.circle"
        }
    }

    internal var tint: Color {
        switch self {
        case .warning: .orange
        case .error: .red
        case .success: .green
        case .info: .secondary
        }
    }

    // The same hues for a mark AppKit draws.
    internal var nsTint: NSColor {
        switch self {
        case .warning: .systemOrange
        case .error: .systemRed
        case .success: .systemGreen
        case .info: .secondaryLabelColor
        }
    }
}

// A status line in a form, a sheet or a popover: the hue goes on the symbol only and the words stay
// secondary, so a warning never turns into colored text.
internal struct NoticeLabel: View {
    let text: String
    var severity: NoticeSeverity = .warning

    init(_ text: String, severity: NoticeSeverity = .warning) {
        self.text = text
        self.severity = severity
    }

    var body: some View {
        Label {
            Text(verbatim: text)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
        } icon: {
            Image(systemName: severity.symbolName)
                .foregroundStyle(severity.tint)
                .accessibilityHidden(true)
        }
    }
}

#Preview {
    VStack(alignment: .leading, spacing: 8) {
        NoticeLabel("Passwords do not match.", severity: .error)
        NoticeLabel("The server certificate is not verified.")
        NoticeLabel("Connection successful", severity: .success)
    }
    .padding()
}
