//
//  FindPanelViewModel+Find.swift
//  TableProEditorKit
//
//  Created by Khan Winter on 4/18/25.
//

import Foundation

extension FindPanelViewModel {
    // MARK: - Find

    /// Debounce before an edit's off-main re-search runs, so a burst of keystrokes searches once.
    private static let researchDebounce: TimeInterval = 0.15

    /// Searches the whole document for the find text and updates ``findMatches`` and the emphases. The entry point for
    /// a find-field change; an edit to the document re-searches off the main thread through ``editDidFinish()``.
    func find() {
        cancelResearch()
        staleMatchesCaret = nil
        findMatches = searchResults().map(\.range)
        currentFindMatchIndex = getNearestEmphasisIndex(matchRanges: findMatches, caret: caretLocation)
        if isFocused {
            addMatchEmphases()
        }
    }

    /// Searches the document again after it was replaced wholesale. Replacing the text posts no change notification,
    /// so the stored matches would otherwise point into text that is gone.
    func documentDidReplace() {
        cancelResearch()
        clearMatchEmphases()
        if defersSearch, !findText.isEmpty {
            staleMatchesCaret = StaleMatchesCaret(location: caretLocation)
            return
        }
        staleMatchesCaret = nil
        findMatches = searchResults().map(\.range)
        currentFindMatchIndex = getNearestEmphasisIndex(matchRanges: findMatches, caret: caretLocation)
    }

    /// Re-search after an undo or redo, which restores the caret only once the text is back.
    func findAfterEdit() {
        if defersSearch {
            cancelResearch()
            staleMatchesCaret = StaleMatchesCaret(location: caretLocation)
        } else {
            find()
        }
    }

    // MARK: - Off-main re-search

    /// The document changed. Searching the whole text on the main thread on every keystroke stalls a large document,
    /// so the matches are re-searched off it: drop the now-stale emphases and schedule one debounced search that swaps
    /// the matches in when it lands. With the panel hidden and unfocused nothing shows the matches, so it only notes
    /// the caret for the next command that reads them. Replace runs its own search; undo re-searches from its own
    /// notification.
    func editDidFinish() {
        guard !findText.isEmpty, !isReplacingMatches, !isReplayingUndo else { return }
        guard !defersSearch else {
            // Deferred: the stale caret is now authoritative, so drop any search still running from before the panel
            // was hidden. It would otherwise burn the background queue and publish offsets into the old text.
            cancelResearch()
            staleMatchesCaret = StaleMatchesCaret(location: caretLocation)
            return
        }
        clearMatchEmphases()
        scheduleResearch()
    }

    /// Schedules the off-main search, cancelling the one it supersedes. Debounced so a run of keystrokes starts one
    /// search, not one per key.
    private func scheduleResearch() {
        cancelResearch()
        researchPending = true
        let work = DispatchWorkItem { [weak self] in self?.runResearch() }
        researchWorkItem = work
        DispatchQueue.main.asyncAfter(deadline: .now() + Self.researchDebounce, execute: work)
    }

    /// Searches the whole document off the main thread and swaps the result in on the main thread, unless a newer
    /// search has taken its place. The token stops a superseded scan mid-document instead of letting it run to the end.
    private func runResearch() {
        researchWorkItem = nil
        guard let target, let regex = makeRegex() else {
            researchPending = false
            findMatches = []
            currentFindMatchIndex = nil
            if isFocused { addMatchEmphases() }
            return
        }
        let token = SearchCancellationToken()
        inFlightSearchToken = token
        let string = target.textView.string
        let fullRange = NSRange(location: 0, length: (string as NSString).length)
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            if token.isCancelled { return }
            var ranges: [NSRange] = []
            // `.reportProgress` calls the block during a long match that finds nothing, so a catastrophic pattern a
            // newer edit superseded stops at the next step instead of scanning the whole document.
            regex.enumerateMatches(in: string, options: [.reportProgress], range: fullRange) { result, _, stop in
                if token.isCancelled {
                    stop.pointee = true
                    return
                }
                if let range = result?.range, range.length > 0 {
                    ranges.append(range)
                }
            }
            if token.isCancelled { return }
            DispatchQueue.main.async {
                guard let self, self.inFlightSearchToken === token else { return }
                self.inFlightSearchToken = nil
                self.researchPending = false
                self.findMatches = ranges
                self.currentFindMatchIndex = self.getNearestEmphasisIndex(matchRanges: ranges, caret: self.caretLocation)
                if self.isFocused { self.addMatchEmphases() }
            }
        }
    }

    /// Lands a pending off-main search now, synchronously, so a command that acts on one match (Replace, Find Next,
    /// restoring the focused highlights) reads the matches as the text is now, not the set from before the edit.
    func resolvePendingResearch() {
        guard researchPending else { return }
        cancelResearch()
        findMatches = searchResults().map(\.range)
        currentFindMatchIndex = getNearestEmphasisIndex(matchRanges: findMatches, caret: caretLocation)
    }

    /// Drops a scheduled or running off-main search, so an authoritative search (a find-field change, a document swap,
    /// a stale-match refresh, an undo) wins over it.
    func cancelResearch() {
        researchWorkItem?.cancel()
        researchWorkItem = nil
        inFlightSearchToken?.cancel()
        inFlightSearchToken = nil
        researchPending = false
    }

    func refreshMatchesIfStale() {
        guard let stale = staleMatchesCaret else { return }
        cancelResearch()
        staleMatchesCaret = nil
        findMatches = searchResults().map(\.range)
        currentFindMatchIndex = getNearestEmphasisIndex(matchRanges: findMatches, caret: stale.location)
    }

    private var defersSearch: Bool {
        !isShowingFindPanel && !isFocused
    }

    private var caretLocation: Int? {
        target?.cursorPositions.first?.range.location
    }

    /// The find text's matches in the document as it is now. Empty when there is no target, no find text, or a
    /// regular expression that does not compile.
    func searchResults() -> [NSTextCheckingResult] {
        guard let target, let regex = makeRegex() else { return [] }
        return regex.matches(in: target.textView.string, range: target.textView.documentRange)
            .filter { !$0.range.isEmpty }
    }

    private func makeRegex() -> NSRegularExpression? {
        guard !findText.isEmpty else { return nil }

        // Set case sensitivity based on matchCase property
        var findOptions: NSRegularExpression.Options = matchCase ? [] : [.caseInsensitive]

        // Add multiline options for regular expressions
        if findMethod == .regularExpression {
            findOptions.insert(.dotMatchesLineSeparators)
            findOptions.insert(.anchorsMatchLines)
        }

        let pattern: String

        switch findMethod {
        case .contains:
            // Simple substring match, escape special characters
            pattern = NSRegularExpression.escapedPattern(for: findText)

        case .matchesWord:
            // Match whole words only using word boundaries
            pattern = "\\b" + NSRegularExpression.escapedPattern(for: findText) + "\\b"

        case .startsWith:
            // Match at the start of a line or after a word boundary
            pattern = "(?:^|\\b)" + NSRegularExpression.escapedPattern(for: findText)

        case .endsWith:
            // Match at the end of a line or before a word boundary
            pattern = NSRegularExpression.escapedPattern(for: findText) + "(?:$|\\b)"

        case .regularExpression:
            // Use the pattern directly without additional escaping
            pattern = findText
        }

        return try? NSRegularExpression(pattern: pattern, options: findOptions)
    }

    // MARK: - Get Nearest Emphasis Index

    private func getNearestEmphasisIndex(matchRanges: [NSRange], caret: Int?) -> Int? {
        // order the array as follows
        // Found: 1 -> 2 -> 3 -> 4
        // Cursor:       |
        // Result: 3 -> 4 -> 1 -> 2
        guard let start = caret else { return nil }

        var left = 0
        var right = matchRanges.count - 1
        var bestIndex = -1
        var bestDiff = Int.max  // Stores the closest difference

        while left <= right {
            let mid = left + (right - left) / 2
            let midStart = matchRanges[mid].location
            let diff = abs(midStart - start)

            // If it's an exact match, return immediately
            if diff == 0 {
                return mid
            }

            // If this is the closest so far, update the best index
            if diff < bestDiff {
                bestDiff = diff
                bestIndex = mid
            }

            // Move left or right based on the cursor position
            if midStart < start {
                left = mid + 1
            } else {
                right = mid - 1
            }
        }

        return bestIndex >= 0 ? bestIndex : nil
    }
}
