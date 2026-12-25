//
//  AIChatComposerImageChip.swift
//  TablePro
//

import SwiftUI

// A thumbnail with the remove button Messages puts on an attachment; Remove is also in its context menu, on the Delete
// key and in its VoiceOver actions.
struct AIChatComposerImageChip: View {
    let input: ChatImageInput
    let onRemove: () -> Void

    private static let chipSize: CGFloat = 56

    var body: some View {
        ChatImageThumbnailView(input: input)
            .frame(width: Self.chipSize, height: Self.chipSize)
            .clipShape(RoundedRectangle(cornerRadius: 6, style: .continuous))
            .focusable()
            .onDeleteCommand(perform: onRemove)
            .help(String(localized: "Attached image"))
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(String(localized: "Attached image"))
            .accessibilityAction(named: String(localized: "Remove")) { onRemove() }
            .overlay(alignment: .topTrailing) { removeButton }
            .contextMenu {
                Button(String(localized: "Remove"), role: .destructive, action: onRemove)
            }
    }

    // White on a dark disc, so it shows on a light and on a dark picture. A control is at least 20 pt.
    private var removeButton: some View {
        Button(action: onRemove) {
            Image(systemName: "xmark.circle.fill")
                .symbolRenderingMode(.palette)
                .foregroundStyle(.white, .black.opacity(0.6))
                .frame(width: 20, height: 20)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help(String(localized: "Remove"))
        .accessibilityLabel(String(localized: "Remove"))
    }
}
