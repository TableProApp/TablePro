//
//  ConnectionEditorHeader.swift
//  TablePro
//

import SwiftUI

// The connection's own symbol, tinted with its color only, its name, and where it goes.
struct ConnectionEditorHeader: View {
    @ObservedObject var store: ConnectionEditorStore

    @ScaledMetric(relativeTo: .title) private var symbolSide: CGFloat = 32

    var body: some View {
        HStack(spacing: 12) {
            symbol
            VStack(alignment: .leading, spacing: 2) {
                Text(verbatim: store.windowTitle)
                    .font(.title.bold())
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .accessibilityAddTraits(.isHeader)
                    .accessibilityIdentifier("connection-form-header-title")
                Text(verbatim: store.headerSubtitle)
                    .font(.title3)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .accessibilityIdentifier("connection-form-header-subtitle")
                if let lastChange = store.teamCopyLastChange {
                    Text(verbatim: lastChange)
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                }
            }
            .help([store.windowTitle, store.headerSubtitle, store.teamCopyLastChange].compactMap { $0 }.joined(separator: "\n"))
            Spacer(minLength: 0)
        }
        .padding(.horizontal, 20)
        .padding(.top, 12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("connection-form-header")
    }

    private var symbol: some View {
        let color = store.draft.appearance.color
        return LibraryGlyph.connectionImage(type: store.draft.type, iconName: store.draft.appearance.iconName)
            .renderingMode(.template)
            .resizable()
            .symbolRenderingMode(.hierarchical)
            .scaledToFit()
            .frame(width: symbolSide, height: symbolSide)
            .foregroundStyle(color.isDefault ? Color.secondary : color.color)
            .accessibilityHidden(true)
    }
}
