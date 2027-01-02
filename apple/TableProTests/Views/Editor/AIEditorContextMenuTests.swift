//
//  AIEditorContextMenuTests.swift
//  TableProTests
//

import AppKit
@testable import TablePro
import TableProTextEngine
import Testing

@MainActor
struct AIEditorContextMenuTests {
    private func builtMenu(
        availability: AIQueryActionAvailability,
        onAction: ((AIQueryAction) -> Void)? = { _ in }
    ) -> AIEditorContextMenu {
        let menu = AIEditorContextMenu(title: "")
        menu.fullText = { "SELECT 1" }
        menu.aiAvailability = { availability }
        menu.onAIAction = onAction
        menu.menuNeedsUpdate(menu)
        return menu
    }

    private func available(statement: Bool = true, provider: Bool = true) -> AIQueryActionAvailability {
        AIQueryActionAvailability(
            aiEnabled: true,
            hasActiveProvider: provider,
            connectionPolicy: .alwaysAllow,
            isQueryTab: true,
            isConnected: true,
            hasStatement: statement
        )
    }

    private var aiTitles: [String] {
        AIQueryAction.editorActions.map(\.menuTitle)
    }

    @Test("With a statement and nothing selected, Review, Explain and Optimize are all offered")
    func offeredWithoutSelection() {
        let titles = builtMenu(availability: available()).items.map(\.title)
        #expect(Array(titles.suffix(aiTitles.count)) == aiTitles)
    }

    @Test("Unavailable AI items are hidden rather than dimmed", arguments: [false, true])
    func hiddenWhenUnavailable(missingProvider: Bool) {
        let availability = missingProvider ? available(provider: false) : .hidden
        let titles = builtMenu(availability: availability).items.map(\.title)
        #expect(titles.allSatisfy { !aiTitles.contains($0) })
    }

    @Test("AI items carry no key equivalent and dispatch their own action")
    func itemsDispatch() throws {
        var received: [AIQueryAction] = []
        let menu = builtMenu(availability: available()) { received.append($0) }
        let aiItems = menu.items.filter { aiTitles.contains($0.title) }
        #expect(aiItems.allSatisfy { $0.keyEquivalent.isEmpty })

        for item in aiItems {
            let action = try #require(item.action)
            NSApp.sendAction(action, to: item.target, from: item)
        }
        #expect(received == AIQueryAction.editorActions)
    }

    private func editorMenu(
        text: String = "SELECT id FROM users",
        foldState: Bool? = false,
        ai: AIQueryActionAvailability = .hidden,
        selection: EditorContextSelection = EditorContextSelection(
            selectedRange: NSRange(location: 0, length: 0),
            contextClickWord: nil
        ),
        canRun: Bool = true,
        explains: Bool = true,
        onRun: @escaping () -> Void = {},
        onExplain: @escaping () -> Void = {},
        onFormat: @escaping (NSRange) -> Void = { _ in },
        onFavorite: @escaping (String) -> Void = { _ in },
        onShare: @escaping (String) -> Void = { _ in }
    ) -> AIEditorContextMenu {
        let menu = AIEditorContextMenu(title: "")
        menu.fullText = { text }
        menu.selection = { selection }
        menu.canRun = { canRun }
        menu.onRun = onRun
        menu.supportsExplain = { explains }
        menu.onExplain = onExplain
        menu.aiAvailability = { ai }
        menu.onAIAction = { _ in }
        menu.onFormatSQL = onFormat
        menu.onSaveAsFavorite = onFavorite
        menu.onShareQuery = onShare
        menu.foldStateAtCursor = { foldState }
        menu.onToggleFold = {}
        menu.menuNeedsUpdate(menu)
        return menu
    }

    private func perform(_ title: String, in menu: AIEditorContextMenu) throws {
        let item = try #require(menu.items.first { $0.title == title })
        let action = try #require(item.action)
        NSApp.sendAction(action, to: item.target, from: item)
    }

    private func separatorsAreWellFormed(_ menu: NSMenu) -> Bool {
        let separators = menu.items.map { $0.isSeparatorItem }
        guard separators.first == false, separators.last == false else { return false }
        return !zip(separators, separators.dropFirst()).contains { $0 && $1 }
    }

    @Test("With every item available the groups are Run, Edit, Select All, Format and Fold, Save Query and Share, and AI")
    func fullMenuLayout() {
        let titles = editorMenu(ai: available()).items.map { $0.isSeparatorItem ? "-" : $0.title }
        let expected = [
            "Run Statement", "Explain", "-",
            "Cut", "Copy", "Paste", "-", "Select All", "-", "Format SQL", "Fold", "-",
            "Save Query…", "Share Query…", "-"
        ]
        #expect(titles == expected + aiTitles)
    }

    @Test("Run names what it runs: the statement, or the selection the user made")
    func runIsTitledByWhatRuns() {
        let word = NSRange(location: 10, length: 4)
        let cases: [(EditorContextSelection, String)] = [
            (EditorContextSelection(selectedRange: NSRange(location: 3, length: 0), contextClickWord: nil), "Run Statement"),
            (EditorContextSelection(selectedRange: word, contextClickWord: word), "Run Statement"),
            (EditorContextSelection(selectedRange: NSRange(location: 0, length: 9), contextClickWord: nil), "Run Selection"),
        ]
        for (selection, title) in cases {
            let titles = editorMenu(selection: selection).items.map(\.title)
            #expect(titles.first == title)
            #expect(!titles.contains(title == "Run Statement" ? "Run Selection" : "Run Statement"))
        }
    }

    @Test("Run and Explain dispatch their own action")
    func runAndExplainDispatch() throws {
        var ran = 0
        var explained = 0
        let menu = editorMenu(onRun: { ran += 1 }, onExplain: { explained += 1 })

        try perform("Run Statement", in: menu)
        try perform("Explain", in: menu)

        #expect(ran == 1)
        #expect(explained == 1)
    }

    @Test("Run and Explain are left out while the tab runs or the connection is down")
    func runAndExplainHiddenWhenBlocked() {
        let menu = editorMenu(canRun: false)
        let titles = menu.items.map(\.title)
        #expect(!titles.contains("Run Statement"))
        #expect(!titles.contains("Explain"))
        #expect(titles.contains("Format SQL"))
        #expect(separatorsAreWellFormed(menu))
    }

    @Test("Explain is hidden on an engine that declares no plan")
    func explainHiddenWithoutAPlan() {
        let titles = editorMenu(explains: false).items.map(\.title)
        #expect(!titles.contains("Explain"))
        #expect(titles.first == "Run Statement")
    }

    @Test("Run and Explain are hidden over an empty editor")
    func runHiddenWhenEmpty() {
        let titles = editorMenu(text: "", foldState: nil).items.map(\.title)
        #expect(!titles.contains("Run Statement"))
        #expect(!titles.contains("Explain"))
    }

    @Test("Format SQL and Save Query are hidden rather than dimmed over an empty editor")
    func textItemsHiddenWhenEmpty() {
        let menu = editorMenu(text: "", foldState: nil)
        let titles = menu.items.map { $0.title }
        #expect(!titles.contains("Format SQL"))
        #expect(!titles.contains("Save Query…"))
        #expect(!titles.contains("Share Query…"))
        #expect(menu.items.allSatisfy { $0.action != nil || $0.isSeparatorItem })
    }

    @Test("Fold is hidden rather than dimmed when the cursor is in no fold")
    func foldHiddenOutsideAFold() {
        let titles = editorMenu(foldState: nil).items.map { $0.title }
        #expect(!titles.contains("Fold"))
        #expect(!titles.contains("Unfold"))
        #expect(titles.contains("Format SQL"))
    }

    @Test("A collapsed fold offers Unfold")
    func collapsedFoldOffersUnfold() {
        let titles = editorMenu(foldState: true).items.map { $0.title }
        #expect(titles.contains("Unfold"))
        #expect(!titles.contains("Fold"))
    }

    @Test("Hidden items never leave a doubled, leading or trailing separator")
    func separatorsStayWellFormed() {
        for text in ["SELECT 1", ""] {
            for foldState in [false, nil] as [Bool?] {
                for ai in [available(), .hidden] {
                    let menu = editorMenu(text: text, foldState: foldState, ai: ai)
                    #expect(separatorsAreWellFormed(menu), "text: \(text.isEmpty ? "none" : text), fold: \(String(describing: foldState))")
                }
            }
        }
    }

    @Test("Format SQL after a right-click on a word formats as if nothing were selected")
    func formatIgnoresTheClickedWord() throws {
        let word = NSRange(location: 10, length: 4)
        var formatted: [NSRange] = []
        let menu = editorMenu(
            selection: EditorContextSelection(selectedRange: word, contextClickWord: word),
            onFormat: { formatted.append($0) }
        )

        try perform("Format SQL", in: menu)

        #expect(formatted == [NSRange(location: 10, length: 0)])
    }

    @Test("Format SQL keeps a selection the user made before right-clicking inside it")
    func formatKeepsAUserSelection() throws {
        let selection = NSRange(location: 0, length: 9)
        var formatted: [NSRange] = []
        let menu = editorMenu(
            selection: EditorContextSelection(selectedRange: selection, contextClickWord: nil),
            onFormat: { formatted.append($0) }
        )

        try perform("Format SQL", in: menu)

        #expect(formatted == [selection])
    }

    @Test("Save Query after a right-click on a word saves the whole query, not the word")
    func favoriteIgnoresTheClickedWord() throws {
        let word = NSRange(location: 10, length: 4)
        var saved: [String] = []
        let menu = editorMenu(
            selection: EditorContextSelection(selectedRange: word, contextClickWord: word),
            onFavorite: { saved.append($0) }
        )

        try perform("Save Query…", in: menu)

        #expect(saved == ["SELECT id FROM users"])
    }

    @Test("Save Query keeps a selection the user made")
    func favoriteKeepsAUserSelection() throws {
        var saved: [String] = []
        let menu = editorMenu(
            selection: EditorContextSelection(selectedRange: NSRange(location: 0, length: 9), contextClickWord: nil),
            onFavorite: { saved.append($0) }
        )

        try perform("Save Query…", in: menu)

        #expect(saved == ["SELECT id"])
    }

    @Test("Share Query after a right-click on a word shares the whole query, not the word")
    func shareIgnoresTheClickedWord() throws {
        let word = NSRange(location: 10, length: 4)
        var shared: [String] = []
        let menu = editorMenu(
            selection: EditorContextSelection(selectedRange: word, contextClickWord: word),
            onShare: { shared.append($0) }
        )

        try perform("Share Query…", in: menu)

        #expect(shared == ["SELECT id FROM users"])
    }

    @Test("Share Query shares a selection the user made")
    func shareKeepsAUserSelection() throws {
        var shared: [String] = []
        let menu = editorMenu(
            selection: EditorContextSelection(selectedRange: NSRange(location: 0, length: 9), contextClickWord: nil),
            onShare: { shared.append($0) }
        )

        try perform("Share Query…", in: menu)

        #expect(shared == ["SELECT id"])
    }

    private struct RenderedMenuRow {
        let isSeparator: Bool
        let label: String
    }

    private static func renderedMenuRows() -> [RenderedMenuRow] {
        let popupWindows = NSApp.windows.filter { window in
            window.isVisible && String(describing: type(of: window)).contains("PopupMenu")
        }
        guard let popupWindow = popupWindows.last, let contentView = popupWindow.contentView else {
            return []
        }
        var rows: [RenderedMenuRow] = []
        collectMenuRows(in: contentView, into: &rows)
        return rows
    }

    private static func collectMenuRows(in view: NSView, into rows: inout [RenderedMenuRow]) {
        if String(describing: type(of: view)) == "NSContextMenuItemView" {
            let labels = collectTextLabels(in: view)
            rows.append(RenderedMenuRow(isSeparator: labels.isEmpty, label: labels.joined(separator: " / ")))
            return
        }
        for subview in view.subviews {
            collectMenuRows(in: subview, into: &rows)
        }
    }

    private static func collectTextLabels(in view: NSView) -> [String] {
        var labels: [String] = []
        if let field = view as? NSTextField, !field.stringValue.isEmpty {
            labels.append(field.stringValue)
        }
        for subview in view.subviews {
            labels.append(contentsOf: collectTextLabels(in: subview))
        }
        return labels
    }

    @MainActor
    private final class PopupMenuCapture: NSObject {
        weak var menu: NSMenu?
        let deadline: TimeInterval
        var rows: [RenderedMenuRow] = []

        init(menu: NSMenu, timeout: TimeInterval = 2.0) {
            self.menu = menu
            self.deadline = ProcessInfo.processInfo.systemUptime + timeout
        }

        @objc func poll(_ timer: Timer) {
            let captured = AIEditorContextMenuTests.renderedMenuRows()
            guard !captured.isEmpty || ProcessInfo.processInfo.systemUptime >= deadline else { return }
            rows = captured
            timer.invalidate()
            menu?.cancelTrackingWithoutAnimation()
        }
    }

    private func openContextMenuAndCaptureRows(
        _ menu: AIEditorContextMenu,
        on textView: TextView,
        in window: NSWindow
    ) throws -> [RenderedMenuRow] {
        textView.menu = menu
        let point = NSPoint(x: 40, y: 40)
        let event = try #require(NSEvent.mouseEvent(
            with: .rightMouseDown,
            location: point,
            modifierFlags: [],
            timestamp: ProcessInfo.processInfo.systemUptime,
            windowNumber: window.windowNumber,
            context: nil,
            eventNumber: 0,
            clickCount: 1,
            pressure: 1
        ))
        let resolved = try #require(textView.menu(for: event))
        #expect(resolved === menu)

        let capture = PopupMenuCapture(menu: resolved)
        let timer = Timer(
            timeInterval: 0.02,
            target: capture,
            selector: #selector(PopupMenuCapture.poll(_:)),
            userInfo: nil,
            repeats: true
        )
        RunLoop.main.add(timer, forMode: .common)
        defer { timer.invalidate() }
        // Call popUpContextMenu directly so the menu tracks even when the test host app is inactive.
        NSMenu.popUpContextMenu(resolved, with: event, for: textView)
        return capture.rows
    }

    @Test("Rendered context menu on TextView has no doubled, leading, or trailing separator")
    func renderedPopupSeparatorsStayWellFormed() throws {
        let window = NSWindow(
            contentRect: NSRect(x: 100, y: 100, width: 400, height: 300),
            styleMask: [.titled, .closable],
            backing: .buffered,
            defer: false
        )
        window.isReleasedWhenClosed = false
        let textView = TextView(string: "SELECT id FROM users")
        textView.frame = NSRect(x: 0, y: 0, width: 400, height: 300)
        window.contentView = textView
        window.makeKeyAndOrderFront(nil)
        window.makeFirstResponder(textView)
        defer {
            textView.menu = nil
            window.orderOut(nil)
        }

        let scenarios: [(String, String, Bool, AIQueryActionAvailability)] = [
            ("default", "SELECT id FROM users", true, .hidden),
            ("with AI", "SELECT id FROM users", true, available()),
            ("blocked run", "SELECT id FROM users", false, .hidden),
            ("empty editor", "", false, .hidden)
        ]

        // Reuse one menu instance across opens, matching how SQLEditorCoordinator installs AIEditorContextMenu.
        let menu = AIEditorContextMenu(title: "")
        menu.selection = { EditorContextSelection(selectedRange: NSRange(location: 0, length: 0), contextClickWord: nil) }
        menu.onRun = {}
        menu.supportsExplain = { true }
        menu.onExplain = {}
        menu.onAIAction = { _ in }
        menu.onFormatSQL = { _ in }
        menu.onSaveAsFavorite = { _ in }
        menu.onShareQuery = { _ in }
        menu.foldStateAtCursor = { false }
        menu.onToggleFold = {}

        for (label, text, canRun, ai) in scenarios {
            textView.string = text
            menu.fullText = { text }
            menu.canRun = { canRun }
            menu.aiAvailability = { ai }
            menu.foldStateAtCursor = { text.isEmpty ? nil : false }

            let rows = try openContextMenuAndCaptureRows(menu, on: textView, in: window)
            let summary = rows.map { $0.isSeparator ? "---" : $0.label }.joined(separator: " | ")

            #expect(!rows.isEmpty, "\(label): expected AppKit popup menu rows")
            #expect(rows.first?.isSeparator == false, "\(label): leading separator in [\(summary)]")
            #expect(rows.last?.isSeparator == false, "\(label): trailing separator in [\(summary)]")
            let hasDoubledSeparator = zip(rows, rows.dropFirst()).contains { $0.isSeparator && $1.isSeparator }
            #expect(!hasDoubledSeparator, "\(label): doubled separator in [\(summary)]")
        }
    }
}
