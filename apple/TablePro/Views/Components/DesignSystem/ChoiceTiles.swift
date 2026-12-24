//
//  ChoiceTiles.swift
//  TablePro
//

import SwiftUI

struct ChoiceTile<Value: Hashable>: Identifiable {
    let value: Value
    let symbol: String
    let title: String
    let detail: String
    var identifier: String?

    var id: Value { value }
}

// A choice between a few options as a stack of large toggle buttons (design.md, Controls), read by VoiceOver as one
// group of selectable buttons.
struct ChoiceTiles<Value: Hashable>: View {
    let label: String
    let tiles: [ChoiceTile<Value>]
    @Binding var selection: Value

    var body: some View {
        VStack(spacing: 8) {
            ForEach(tiles) { tile in
                ChoiceTileButton(
                    symbol: tile.symbol,
                    title: tile.title,
                    detail: tile.detail,
                    isSelected: selection == tile.value
                ) {
                    selection = tile.value
                }
                .accessibilityLabel(tile.title)
                .accessibilityHint(tile.detail)
                .accessibilityAddTraits(selection == tile.value ? .isSelected : [])
                .accessibilityIdentifier(tile.identifier ?? "")
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel(label)
    }
}

// One tile: a system toggle button that only turns on, as a radio button does, with the detail in the label color so
// it stays legible on the selected fill.
struct ChoiceTileButton: View {
    let symbol: String
    let title: String
    let detail: String
    let isSelected: Bool
    let select: () -> Void

    var body: some View {
        Toggle(isOn: Binding(
            get: { isSelected },
            set: { isOn in
                guard isOn else { return }
                select()
            }
        )) {
            Label {
                // A button label stays on one line unless told otherwise, which cut a longer detail short.
                VStack(alignment: .leading, spacing: 2) {
                    Text(verbatim: title)
                        .lineLimit(nil)
                    Text(verbatim: detail)
                        .font(.subheadline)
                        .lineLimit(nil)
                        .multilineTextAlignment(.leading)
                        .fixedSize(horizontal: false, vertical: true)
                }
            } icon: {
                // Symbols differ in width, and the titles of a stack of tiles start at one edge.
                Image(systemName: symbol)
                    .frame(width: 20)
            }
            // The system button trims its side margins once its label would rather be wider than it is, so a tile with a
            // wrapped detail started 7 pt before its neighbors. A small ideal width keeps the margins equal.
            .frame(minWidth: 0, idealWidth: 200, maxWidth: .infinity, alignment: .leading)
        }
        .toggleStyle(.button)
        .buttonBorderShape(.roundedRectangle)
        .flexibleButtonSizing()
    }
}

private struct ChoiceTilesPreview: View {
    @State private var selection = 0

    var body: some View {
        ChoiceTiles(
            label: "Next Value",
            tiles: [
                ChoiceTile(value: 0, symbol: "arrow.up.to.line", title: "After the Highest Value", detail: "Continues after the largest id in orders."),
                ChoiceTile(value: 1, symbol: "number", title: "A Specific Value", detail: "Starts from the number you type."),
            ],
            selection: $selection
        )
        .padding()
        .frame(width: 420)
    }
}

#Preview("Choice tiles") {
    ChoiceTilesPreview()
}
