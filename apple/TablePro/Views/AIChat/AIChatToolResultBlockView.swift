//
//  AIChatToolResultBlockView.swift
//  TablePro
//

import SwiftUI

// A system disclosure like the call card's, its state a symbol and a word rather than a green or red tint.
struct AIChatToolResultBlockView: View {
    let block: ToolResultBlock

    @State private var isExpanded: Bool = false

    internal static let contentFont = Font.system(.caption, design: .monospaced)

    var body: some View {
        DisclosureGroup(isExpanded: $isExpanded) {
            CodeWell(displayContent, font: Self.contentFont)
                .padding(.top, 4)
        } label: {
            Label(headerLabel, systemImage: block.isError ? "exclamationmark.triangle" : "checkmark.circle")
                .font(.callout)
        }
        .padding(.horizontal, 8)
    }

    private var headerLabel: String {
        block.isError
            ? String(localized: "Error")
            : String(localized: "Result")
    }

    private var displayContent: String {
        guard let data = block.content.data(using: .utf8),
              let parsed = try? JSONSerialization.jsonObject(
                with: data,
                options: [.fragmentsAllowed]
              ),
              let prettyData = try? JSONSerialization.data(
                withJSONObject: parsed,
                options: [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes]
              ),
              let pretty = String(data: prettyData, encoding: .utf8) else {
            return block.content
        }
        return pretty
    }
}
