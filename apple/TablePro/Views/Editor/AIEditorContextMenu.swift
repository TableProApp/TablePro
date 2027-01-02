//
//  AIEditorContextMenu.swift
//  TablePro
//

import AppKit

final class AIEditorContextMenu: NSMenu, NSMenuDelegate {
    var fullText: (() -> String?)?
    var selection: (() -> EditorContextSelection)?
    // Live, not captured at setup: the tab's run and connection change while the menu stays installed.
    var canRun: (() -> Bool)?
    var onRun: (() -> Void)?
    var supportsExplain: (() -> Bool)?
    var onExplain: (() -> Void)?
    var aiAvailability: (() -> AIQueryActionAvailability)?
    var onAIAction: ((AIQueryAction) -> Void)?
    var onSaveAsFavorite: ((String) -> Void)?
    var onShareQuery: ((String) -> Void)?
    var onFormatSQL: ((NSRange) -> Void)?
    var canFormatSQL: (() -> Bool)?
    // Nil when there is no fold at the cursor.
    var foldStateAtCursor: (() -> Bool?)?
    var onToggleFold: (() -> Void)?

    override init(title: String) {
        super.init(title: title)
        delegate = self
    }

    @available(*, unavailable)
    required init(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    func menuNeedsUpdate(_ menu: NSMenu) {
        let groups = [runItems, editingItems, [selectAllItem], formattingItems, favoriteItems, aiItems]
            .filter { !$0.isEmpty }
        let items = groups.enumerated().flatMap { index, group in
            index == 0 ? group : [NSMenuItem.separator()] + group
        }
        // Replacing `menu.items` wholesale inside `menuNeedsUpdate` leaves a phantom trailing separator in AppKit's
        // rendered popup when context menu plug-ins (such as AutoFill) are enabled on macOS 27.3.1.
        menu.removeAllItems()
        items.forEach(menu.addItem)
    }

    private var hasText: Bool {
        fullText?()?.isEmpty == false
    }

    // Left out while nothing can run; Run and Explain in the editor bar and the Query menu dim instead.
    // Titled by what runs: the selection when there is one, else the statement under the click.
    private var runItems: [NSMenuItem] {
        guard hasText, canRun?() ?? false else { return [] }
        var items: [NSMenuItem] = []
        if onRun != nil {
            let title = effectiveSelection.length > 0
                ? String(localized: "Run Selection")
                : String(localized: "Run Statement")
            let item = NSMenuItem(title: title, action: #selector(handleRun), keyEquivalent: "")
            item.target = self
            item.image = NSImage(systemSymbolName: "play", accessibilityDescription: nil)
            items.append(item)
        }
        if onExplain != nil, supportsExplain?() ?? true {
            let item = NSMenuItem(title: String(localized: "Explain"), action: #selector(handleExplain), keyEquivalent: "")
            item.target = self
            item.image = NSImage(systemSymbolName: "list.bullet.indent", accessibilityDescription: nil)
            items.append(item)
        }
        return items
    }

    private var editingItems: [NSMenuItem] {
        [
            NSMenuItem(title: String(localized: "Cut"), action: #selector(NSText.cut(_:)), keyEquivalent: ""),
            NSMenuItem(title: String(localized: "Copy"), action: #selector(NSText.copy(_:)), keyEquivalent: ""),
            NSMenuItem(title: String(localized: "Paste"), action: #selector(NSText.paste(_:)), keyEquivalent: "")
        ]
    }

    private var selectAllItem: NSMenuItem {
        NSMenuItem(title: String(localized: "Select All"), action: #selector(NSText.selectAll(_:)), keyEquivalent: "")
    }

    private var formattingItems: [NSMenuItem] {
        [formatItem, foldItem].compactMap { $0 }
    }

    private var formatItem: NSMenuItem? {
        guard hasText, onFormatSQL != nil, canFormatSQL?() ?? true else { return nil }
        let item = NSMenuItem(title: String(localized: "Format SQL"), action: #selector(handleFormatSQL), keyEquivalent: "")
        item.target = self
        item.image = NSImage(systemSymbolName: "text.alignleft", accessibilityDescription: nil)
        return item
    }

    private var foldItem: NSMenuItem? {
        guard onToggleFold != nil, let collapsed = foldStateAtCursor?() else { return nil }
        let item = NSMenuItem(
            title: collapsed ? String(localized: "Unfold") : String(localized: "Fold"),
            action: #selector(handleToggleFold),
            keyEquivalent: ""
        )
        item.target = self
        item.image = NSImage(
            systemSymbolName: collapsed ? "arrow.up.left.and.arrow.down.right" : "arrow.down.right.and.arrow.up.left",
            accessibilityDescription: nil
        )
        return item
    }

    private var favoriteItems: [NSMenuItem] {
        guard hasText else { return [] }
        var items: [NSMenuItem] = []
        if onSaveAsFavorite != nil {
            let item = NSMenuItem(
                title: String(localized: "Save Query…"),
                action: #selector(handleSaveAsFavorite),
                keyEquivalent: ""
            )
            item.target = self
            item.image = NSImage(systemSymbolName: "star", accessibilityDescription: nil)
            items.append(item)
        }
        // AppKit fills a menu on the main thread.
        if onShareQuery != nil, MainActor.assumeIsolated({ ShareAvailability.isAvailable }) {
            let item = NSMenuItem(
                title: String(localized: "Share Query…"),
                action: #selector(handleShareQuery),
                keyEquivalent: ""
            )
            item.target = self
            item.image = NSImage(systemSymbolName: "square.and.arrow.up", accessibilityDescription: nil)
            items.append(item)
        }
        return items
    }

    private var aiItems: [NSMenuItem] {
        guard onAIAction != nil, aiAvailability?().isEnabled == true else { return [] }
        return AIQueryAction.editorActions.map { Self.aiMenuItem(for: $0, target: self) }
    }

    private static func aiMenuItem(for action: AIQueryAction, target: AIEditorContextMenu) -> NSMenuItem {
        let item = NSMenuItem(title: action.menuTitle, action: #selector(handleAIAction(_:)), keyEquivalent: "")
        item.target = target
        item.representedObject = action.rawValue
        item.image = NSImage(systemSymbolName: action.systemImage, accessibilityDescription: nil)
        return item
    }

    private var effectiveSelection: NSRange {
        selection?().effectiveRange ?? NSRange(location: 0, length: 0)
    }

    @objc private func handleRun() {
        onRun?()
    }

    @objc private func handleExplain() {
        onExplain?()
    }

    @objc private func handleAIAction(_ sender: NSMenuItem) {
        guard let rawValue = sender.representedObject as? String,
              let action = AIQueryAction(rawValue: rawValue) else { return }
        onAIAction?(action)
    }

    @objc private func handleToggleFold() {
        onToggleFold?()
    }

    @objc private func handleFormatSQL() {
        onFormatSQL?(effectiveSelection)
    }

    @objc private func handleSaveAsFavorite() {
        guard let text = fullText?(), !text.isEmpty else { return }
        let selected = selection?().selectedText(in: text)
        onSaveAsFavorite?(selected ?? text)
    }

    @objc private func handleShareQuery() {
        guard let text = fullText?(), !text.isEmpty else { return }
        let selected = selection?().selectedText(in: text)
        onShareQuery?(selected ?? text)
    }
}
