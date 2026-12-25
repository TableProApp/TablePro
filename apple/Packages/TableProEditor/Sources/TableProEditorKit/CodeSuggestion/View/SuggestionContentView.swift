//
//  SuggestionContentView.swift
//  TableProEditorKit
//
//  Created by Claude on 2026-03-19.
//

import AppKit
import SwiftUI

struct SuggestionContentView: View {
    static let rowHeight: CGFloat = 26

    @ObservedObject var model: SuggestionViewModel

    var body: some View {
        VStack(spacing: 0) {
            if model.items.isEmpty {
                noCompletionsView
            } else {
                suggestionList
                if let item = model.selectedItem, Self.hasPreview(item) {
                    Divider()
                    SuggestionPreviewView(
                        item: item,
                        syntaxHighlight: model.syntaxHighlights(forIndex: model.selectedIndex),
                        font: font
                    )
                }
            }
        }
        .frame(width: Self.contentWidth(for: model.items, font: font))
        .background(SuggestionPanelBackground())
        .clipShape(RoundedRectangle(cornerRadius: 8.5))
        .contentShape(Rectangle())
        .onTapGesture {
            model.onBackgroundTap?()
        }
    }

    /// Rows live in a plain `ScrollView`/`LazyVStack`, never a `List`. `List` is backed by a
    /// focusable `NSTableView`, and AppKit's attempt to focus it when the panel appears asked
    /// the panel to become key, resigning the editor window's key status with no successor
    /// (issue #1885). Selection, arrow keys, and taps are all model-driven, so the popup's
    /// content must stay display-only chrome with no focus participation at all.
    private var suggestionList: some View {
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(spacing: 0) {
                    ForEach(model.rows) { row in
                        suggestionRow(index: row.index, item: row.item)
                    }
                }
            }
            .padding(.vertical, SuggestionController.windowPadding)
            .frame(height: Self.listHeight(for: model.items))
            // Scrolls only as far as the row needs, so a clicked row stays under the pointer for the second click.
            .onChange(of: model.selectedIndex) { newIndex in
                withAnimation(.easeInOut(duration: 0.1)) {
                    if model.rowIDs.indices.contains(newIndex) {
                        proxy.scrollTo(model.rowIDs[newIndex])
                    }
                }
            }
        }
    }

    private func suggestionRow(index: Int, item: CodeSuggestionEntry) -> some View {
        CodeSuggestionLabelView(
            suggestion: item,
            font: model.activeTextView?.font ?? .systemFont(ofSize: 12),
            isSelected: index == model.selectedIndex
        )
        .equatable()
        .lineLimit(1)
        .truncationMode(.tail)
        .frame(maxWidth: .infinity, alignment: .leading)
        .frame(height: Self.rowHeight)
        .background(
            RoundedRectangle(cornerRadius: 5)
                .fill(index == model.selectedIndex
                      ? Color(nsColor: .selectedContentBackgroundColor)
                      : Color.clear)
                .padding(.horizontal, SuggestionController.windowPadding)
        )
        .contentShape(Rectangle())
        // A count-2 tap gesture holds every single click for the double-click interval.
        .onTapGesture {
            let event = NSApp.currentEvent
            let completesDoubleClick = event?.type == .leftMouseUp && event?.clickCount == 2
                && model.selectedIndex == index
            model.selectedIndex = index
            if completesDoubleClick, let selectedItem = model.selectedItem {
                model.applySelectedItem(item: selectedItem)
            }
        }
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(index == model.selectedIndex ? [.isButton, .isSelected] : .isButton)
        .accessibilityAction {
            model.selectedIndex = index
            model.applySelectedItem(item: item)
        }
    }

    private var font: NSFont {
        model.activeTextView?.font ?? NSFont.systemFont(ofSize: 12)
    }

    // The panel's size reads these too, so the window is sized from the items without a layout pass.
    static func contentWidth(for items: [CodeSuggestionEntry], font: NSFont) -> CGFloat {
        let iconWidth = font.pointSize + 6
        let maxLabelLength = min(
            items.reduce(0) { current, item in
                let labelLen = (item.label as NSString).length
                let detailLen = ((item.detail ?? "") as NSString).length
                return max(current, labelLen + detailLen)
            } + 2,
            64
        )
        let textWidth = CGFloat(maxLabelLength) * font.charWidth
        return max(iconWidth + textWidth + CodeSuggestionLabelView.horizontalPadding * 2, 280)
    }

    static func listHeight(for items: [CodeSuggestionEntry]) -> CGFloat {
        let visibleRows = min(CGFloat(items.count), SuggestionController.maxVisibleRows)
        return rowHeight * visibleRows + SuggestionController.windowPadding * 2
    }

    static func hasPreview(_ item: CodeSuggestionEntry) -> Bool {
        item.documentation != nil || item.sourcePreview != nil || !(item.pathComponents?.isEmpty ?? true)
    }

    private var noCompletionsView: some View {
        Text("No Completions")
            .foregroundStyle(.secondary)
            .frame(maxWidth: .infinity)
            .padding(.vertical, 10)
    }
}

/// The panel's window is clear, so a SwiftUI material would have nothing behind it to blur. A visual effect view
/// blending behind the window samples the desktop and the editor the way a menu does.
struct SuggestionPanelBackground: NSViewRepresentable {
    static func makeView() -> NSVisualEffectView {
        let view = DecorativeVisualEffectView()
        view.material = .menu
        view.blendingMode = .behindWindow
        view.state = .active
        return view
    }

    func makeNSView(context: Context) -> NSVisualEffectView {
        Self.makeView()
    }

    func updateNSView(_ nsView: NSVisualEffectView, context: Context) {}
}

/// A click on the panel's background belongs to the SwiftUI tap that dismisses the panel, not to this view.
private final class DecorativeVisualEffectView: NSVisualEffectView {
    override func hitTest(_ point: NSPoint) -> NSView? { nil }
}
