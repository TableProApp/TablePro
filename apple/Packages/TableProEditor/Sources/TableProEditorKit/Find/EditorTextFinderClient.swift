//
//  EditorTextFinderClient.swift
//  TableProEditorKit
//

import AppKit
import os
import TableProTextEngine

// The editor's text for AppKit's find bar. NSTextFinder reads the text on a background queue while it searches
// (measured on macOS 27: every read of an incremental search came off the main thread), so it reads an immutable copy
// taken on the main thread; selection, scrolling and replacing run on the main thread against the live text view.
final class EditorTextFinderClient: NSObject, NSTextFinderClient {
    private weak var controller: TextViewController?
    private let snapshot = OSAllocatedUnfairLock<NSString>(uncheckedState: "")
    private var isStale = true
    private var pendingReplacements: [TextReplacement] = []

    init(controller: TextViewController) {
        self.controller = controller
    }

    // Copies the text when it changed since the last copy; called before every action and as the bar searches.
    @MainActor
    func refreshIfStale() {
        guard isStale, let textView = controller?.textView else { return }
        let copy = NSString(string: textView.string)
        snapshot.withLockUnchecked { $0 = copy }
        isStale = false
    }

    @MainActor
    func textDidChange(whileSearching: Bool) {
        isStale = true
        if whileSearching {
            refreshIfStale()
        }
    }

    // Some edits report only that they will happen; the copy is retaken once the edit has landed.
    @MainActor
    func textWillChange() {
        isStale = true
        DispatchQueue.main.async { [weak self] in
            self?.refreshIfStale()
        }
    }

    // MARK: - Content

    nonisolated var string: String {
        snapshot.withLockUnchecked { $0 as String }
    }

    @MainActor var isSelectable: Bool { true }

    @MainActor var allowsMultipleSelection: Bool { true }

    @MainActor var isEditable: Bool {
        controller?.textView?.isEditable ?? false
    }

    // MARK: - Selection

    @MainActor var firstSelectedRange: NSRange {
        controller?.textView?.selectionManager.textSelections.first?.range ?? NSRange(location: 0, length: 0)
    }

    @MainActor var selectedRanges: [NSValue] {
        get {
            let ranges = controller?.textView?.selectionManager.textSelections.map(\.range) ?? []
            return (ranges.isEmpty ? [NSRange(location: 0, length: 0)] : ranges).map { NSValue(range: $0) }
        }
        set {
            guard let controller, let textView = controller.textView else { return }
            let ranges = newValue.map(\.rangeValue)
            guard !ranges.isEmpty else { return }
            ranges.forEach { controller.revealFold(containing: $0.location) }
            textView.selectionManager.setSelectedRanges(ranges)
            controller.updateCursorPosition()
        }
    }

    @MainActor
    func scrollRangeToVisible(_ range: NSRange) {
        guard let controller, let textView = controller.textView else { return }
        controller.revealFold(containing: range.location)
        textView.scrollToRange(range)
    }

    // MARK: - Replacing

    // NSTextFinder asks once with every range, replaces from the last match to the first, then reports the end
    // (measured on macOS 27), so the whole run applies as one edit and one undo step.
    @MainActor
    func shouldReplaceCharacters(inRanges ranges: [NSValue], with strings: [String]) -> Bool {
        pendingReplacements = []
        return isEditable
    }

    @MainActor
    func replaceCharacters(in range: NSRange, with string: String) {
        pendingReplacements.append(TextReplacement(range: range, string: string))
    }

    @MainActor
    func didReplaceCharacters() {
        let replacements = pendingReplacements.sorted { $0.range.location < $1.range.location }
        pendingReplacements = []
        guard let controller, !replacements.isEmpty else { return }
        _ = controller.replaceFindMatches(replacements)
        refreshIfStale()
    }

    // MARK: - Feedback

    @MainActor
    func contentView(at index: Int, effectiveCharacterRange outRange: NSRangePointer) -> NSView {
        let length = snapshot.withLockUnchecked { $0.length }
        outRange.pointee = NSRange(location: 0, length: length)
        return controller?.textView ?? NSView()
    }

    @MainActor
    func rects(forCharacterRange range: NSRange) -> [NSValue]? {
        guard let textView = controller?.textView else { return nil }
        return textView.layoutManager.rectsFor(range: range).map { NSValue(rect: $0) }
    }

    @MainActor
    func drawCharacters(in range: NSRange, forContentView view: NSView) {
        (view as? TextView)?.drawText(in: range)
    }

    @MainActor var visibleCharacterRanges: [NSValue] {
        guard let range = controller?.textView?.visibleTextRange else { return [] }
        return [NSValue(range: range)]
    }
}
