//
//  VimModeIndicatorView.swift
//  TablePro
//

import SwiftUI

// Plain text, as Vim prints its mode; the command line shows what is being typed, so it reads as primary.
struct VimModeIndicatorView: View {
    let mode: VimMode

    var body: some View {
        Text(mode.displayLabel)
            .font(.system(.caption, design: .monospaced))
            .foregroundStyle(isCommandLine ? HierarchicalShapeStyle.primary : .secondary)
            .lineLimit(1)
            .truncationMode(.head)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, 8)
            .padding(.vertical, 2)
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(String(format: String(localized: "Vim mode: %@"), mode.displayLabel))
    }

    private var isCommandLine: Bool {
        if case .commandLine = mode { return true }
        return false
    }
}
