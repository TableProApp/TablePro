//
//  TextViewController+TextFinder.swift
//  TableProEditorKit
//

import AppKit
import TableProTextEngine

extension TextViewController {
    // The scroll view holds the bar above its content, as it does for a text view (NSTextFinder.h).
    func setUpTextFinder() {
        let client = EditorTextFinderClient(controller: self)
        textFinderClient = client
        textFinder.client = client
        scrollView.findBarPosition = .aboveContent
        textFinder.findBarContainer = scrollView
        textFinder.isIncrementalSearchingEnabled = true
        scrollView.onFindBarChange = { [weak self] in
            guard let self else { return }
            gutterView.frame.origin.y = gutterOriginY
            NotificationCenter.default.post(name: Self.findBarDidToggleNotification, object: self)
        }
    }

    var emphasisManager: EmphasisManager? {
        textView?.emphasisManager
    }

    // NSTextFinder must hear of a change before it happens while it searches incrementally.
    func textFinderTextWillChange() {
        if isShowingFindBar {
            textFinder.noteClientStringWillChange()
        }
        textFinderClient?.textWillChange()
    }

    func textFinderTextDidChange() {
        textFinderClient?.textDidChange(whileSearching: isShowingFindBar)
    }

    // One undo group per call, so a Replace never merges into the typing before it or into the next Replace. The
    // edit skips the typing filters, which would wrap a pair or delete an indent.
    func replaceFindMatches(_ replacements: [TextReplacement]) -> Bool {
        guard let textView, textView.isEditable, !replacements.isEmpty else { return false }
        let length = (textView.string as NSString).length
        guard replacements.allSatisfy({ NSMaxRange($0.range) <= length }) else { return false }

        textView.undoManager?.beginUndoGrouping()
        isApplyingUnfilteredEdits = true
        textView.replaceCharacters(replacements)
        isApplyingUnfilteredEdits = false
        textView.undoManager?.endUndoGrouping()
        return true
    }
}

public extension TextViewController {
    static let findBarDidToggleNotification = Notification.Name("TableProEditorKit.findBarDidToggle")

    var isShowingFindBar: Bool {
        scrollView?.isFindBarVisible == true
    }

    func performTextFinderAction(_ action: NSTextFinder.Action) {
        textFinderClient?.refreshIfStale()
        textFinder.performAction(action)
    }

    func validateTextFinderAction(_ action: NSTextFinder.Action) -> Bool {
        textFinderClient?.refreshIfStale()
        return textFinder.validateAction(action)
    }

    func showFindPanel() {
        performTextFinderAction(.showFindInterface)
    }

    func showFindAndReplacePanel() {
        performTextFinderAction(textView.isEditable ? .showReplaceInterface : .showFindInterface)
    }

    func hideFindPanel() {
        performTextFinderAction(.hideFindInterface)
    }

    func findNext() {
        performTextFinderAction(.nextMatch)
    }

    func findPrevious() {
        performTextFinderAction(.previousMatch)
    }

    var hasSelectionForFind: Bool {
        guard let range = cursorPositions.first?.range else { return false }
        return !range.isEmpty
    }

    // Edit > Use Selection for Find: the bar stays shut and the caret stays put, as macOS does it.
    func useSelectionForFind() {
        guard hasSelectionForFind else { return }
        performTextFinderAction(.setSearchString)
    }
}
