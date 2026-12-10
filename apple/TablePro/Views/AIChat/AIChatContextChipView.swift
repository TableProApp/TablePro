//
//  AIChatContextChipView.swift
//  TablePro
//

import AppKit
import SwiftUI

// Attached context as tokens, as Mail shows addresses (HIG Token fields): each token names an item and its menu removes
// it. Typed text never becomes a token; only the @ list, the attach menu and a walkthrough step add one.
struct AIChatContextTokens: NSViewRepresentable {
    let items: [ContextItem]
    var onRemove: ((ContextItem) -> Void)?

    func makeNSView(context: Context) -> ContextTokenField {
        let field = ContextTokenField()
        field.delegate = context.coordinator
        field.isEditable = onRemove != nil
        field.isSelectable = onRemove != nil
        field.setAccessibilityLabel(String(localized: "Attached context"))
        context.coordinator.field = field
        context.coordinator.show(items)
        return field
    }

    func updateNSView(_ field: ContextTokenField, context: Context) {
        context.coordinator.onRemove = onRemove
        context.coordinator.show(items)
    }

    func makeCoordinator() -> Coordinator {
        Coordinator(onRemove: onRemove)
    }

    final class Coordinator: NSObject, NSTokenFieldDelegate {
        weak var field: ContextTokenField?
        var onRemove: ((ContextItem) -> Void)?
        private var shown: [ContextItem] = []

        init(onRemove: ((ContextItem) -> Void)?) {
            self.onRemove = onRemove
        }

        func show(_ items: [ContextItem]) {
            guard items.map(\.stableKey) != shown.map(\.stableKey) else { return }
            shown = items
            field?.objectValue = items.map(ContextToken.init)
            field?.invalidateIntrinsicContentSize()
        }

        func tokenField(_ tokenField: NSTokenField, displayStringForRepresentedObject representedObject: Any) -> String? {
            (representedObject as? ContextToken)?.item.displayLabel ?? (representedObject as? String)
        }

        func tokenField(_ tokenField: NSTokenField, hasMenuForRepresentedObject representedObject: Any) -> Bool {
            onRemove != nil && representedObject is ContextToken
        }

        func tokenField(_ tokenField: NSTokenField, menuForRepresentedObject representedObject: Any) -> NSMenu? {
            guard let token = representedObject as? ContextToken, onRemove != nil else { return nil }
            let menu = NSMenu()
            if let help = token.item.helpText {
                let detail = NSMenuItem(title: help, action: nil, keyEquivalent: "")
                detail.isEnabled = false
                menu.addItem(detail)
                menu.addItem(.separator())
            }
            let remove = NSMenuItem(title: String(localized: "Remove"), action: #selector(removeToken(_:)), keyEquivalent: "")
            remove.target = self
            remove.representedObject = token
            menu.addItem(remove)
            return menu
        }

        func tokenField(
            _ tokenField: NSTokenField,
            shouldAdd tokens: [Any],
            at index: Int
        ) -> [Any] {
            tokens.filter { $0 is ContextToken }
        }

        func tokenField(_ tokenField: NSTokenField, styleForRepresentedObject representedObject: Any) -> NSTokenField.TokenStyle {
            representedObject is ContextToken ? .rounded : .none
        }

        // Backspace over a token removes it, as in Mail.
        func controlTextDidChange(_ notification: Notification) {
            guard let field else { return }
            let remaining = Set(((field.objectValue as? [Any]) ?? []).compactMap { ($0 as? ContextToken)?.item.stableKey })
            for item in shown where !remaining.contains(item.stableKey) {
                onRemove?(item)
            }
        }

        @objc private func removeToken(_ sender: NSMenuItem) {
            guard let token = sender.representedObject as? ContextToken else { return }
            onRemove?(token.item)
        }
    }
}

final class ContextToken: NSObject {
    let item: ContextItem

    init(_ item: ContextItem) {
        self.item = item
    }

    override var description: String {
        item.displayLabel
    }
}

// Borderless, as Mail's address tokens sit on the header; it wraps to more lines when the tokens need them.
final class ContextTokenField: NSTokenField {
    init() {
        super.init(frame: .zero)
        isBezeled = false
        drawsBackground = false
        focusRingType = .none
        font = .systemFont(ofSize: NSFont.smallSystemFontSize)
        cell?.wraps = true
        cell?.isScrollable = false
        tokenStyle = .rounded
        setContentHuggingPriority(.required, for: .vertical)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("ContextTokenField does not support NSCoder init")
    }

    override var intrinsicContentSize: NSSize {
        guard let cell else { return super.intrinsicContentSize }
        let width = bounds.width > 0 ? bounds.width : 240
        let height = cell.cellSize(forBounds: NSRect(x: 0, y: 0, width: width, height: .greatestFiniteMagnitude)).height
        return NSSize(width: NSView.noIntrinsicMetric, height: height.rounded(.up))
    }

    override func setFrameSize(_ newSize: NSSize) {
        let widthChanged = newSize.width != frame.width
        super.setFrameSize(newSize)
        if widthChanged { invalidateIntrinsicContentSize() }
    }
}
