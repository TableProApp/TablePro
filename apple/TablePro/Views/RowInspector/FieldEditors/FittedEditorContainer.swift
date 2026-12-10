//
//  FittedEditorContainer.swift
//  TablePro
//

import AppKit
import SwiftUI

// Sizes an inspector editor to its value at the width the pane gives it, up to the range's cap.
internal struct FittedEditorContainer<Content: View>: View {
    let text: String
    let font: NSFont
    let range: ClosedRange<Double>
    var expandedHeight: Double?
    @ViewBuilder let content: () -> Content

    @State private var width: CGFloat = 0

    var body: some View {
        content()
            .frame(height: expandedHeight ?? ResizableFieldMetrics.fittedHeight(
                for: text,
                font: font,
                width: width,
                range: range
            ))
            .background {
                GeometryReader { proxy in
                    Color.clear.preference(key: FittedEditorWidthKey.self, value: proxy.size.width)
                }
            }
            .onPreferenceChange(FittedEditorWidthKey.self) { width = $0 }
    }
}

private struct FittedEditorWidthKey: PreferenceKey {
    static let defaultValue: CGFloat = 0

    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) {
        value = nextValue()
    }
}
