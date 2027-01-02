//
//  TextView+ReplaceCharacters.swift
//  TableProTextEngine
//
//  Created by Khan Winter on 9/3/23.
//

import AppKit
import TextStory

extension TextView {
    // A text other people edit too has line feeds only, whatever the document had when it was opened.
    var insertedLineEnding: LineEnding {
        editorUndoManager?.sharedHistory == nil ? layoutManager.detectedLineEnding : .lineFeed
    }

    func withSharedLineEndings(_ string: String) -> String {
        editorUndoManager?.sharedHistory == nil ? string : LineEnding.toLineFeeds(string)
    }
}

public extension TextView {
    /// Replace the characters in the given ranges with the given string.
    /// - Parameters:
    ///   - ranges: The ranges to replace
    ///   - string: The string to insert in the ranges.
    ///   - skipUpdateSelection: Skips the selection update step
    func replaceCharacters(
        in ranges: [NSRange],
        with string: String,
        skipUpdateSelection: Bool = false
    ) {
        replaceCharacters(
            ranges.map { TextReplacement(range: $0, string: string) },
            skipUpdateSelection: skipUpdateSelection
        )
    }

    /// Replaces each range with its own string as one edit: one text change notification, one undo mutation per
    /// range, and the selection carried through every replacement. Ranges are in the coordinates of the text before
    /// the edit and must not overlap.
    ///
    /// An input method's composition still open is accepted first, as `NSTextView` does, so the history holds the
    /// composed text before this edit. Accepting it moves no text, so the ranges stay valid.
    /// - Parameters:
    ///   - replacements: The ranges to replace and what to put in each.
    ///   - skipUpdateSelection: Skips the selection update step
    func replaceCharacters(_ replacements: [TextReplacement], skipUpdateSelection: Bool = false) {
        acceptComposition()
        replaceCharacters(replacements, skipUpdateSelection: skipUpdateSelection, asksDelegate: true)
    }

    /// `asksDelegate` is false for an input method's own edits: the delegate's `shouldReplaceContentsIn` is where the
    /// editor runs its typing filters, and a composition is not typing until it is committed.
    internal func replaceCharacters(
        _ replacements: [TextReplacement],
        skipUpdateSelection: Bool,
        asksDelegate: Bool
    ) {
        guard isEditable else { return }
        let replacements = replacements.map {
            TextReplacement(range: $0.range, string: withSharedLineEndings($0.string))
        }
        NotificationCenter.default.post(name: Self.textWillChangeNotification, object: self)
        textStorage.beginEditing()

        func valid(range: NSRange, string: String) -> Bool {
            guard !range.isEmpty || !string.isEmpty else { return false }
            guard asksDelegate else { return true }
            return delegate?.textView(self, shouldReplaceContentsIn: range, with: string) ?? true
        }

        // Can't insert an empty string into an empty range. One must be not empty
        for replacement in replacements.sorted(by: { $0.range.location > $1.range.location })
        where valid(range: replacement.range, string: replacement.string) {
            let range = replacement.range
            let string = replacement.string
            delegate?.textView(self, willReplaceContentsIn: range, with: string)

            editorUndoManager?.registerMutation(
                TextMutation(string: string as String, range: range, limit: textStorage.length)
            )
            textStorage.replaceCharacters(
                in: range,
                with: NSAttributedString(string: string, attributes: typingAttributes)
            )
            if !skipUpdateSelection {
                selectionManager.didReplaceCharacters(in: range, replacementLength: (string as NSString).length)
            }

            delegate?.textView(self, didReplaceContentsIn: range, with: string)
        }

        textStorage.endEditing()

        if !skipUpdateSelection {
            selectionManager.notifyAfterEdit()
        }
        NotificationCenter.default.post(name: Self.textDidChangeNotification, object: self)

        // Whether the caret is still in view cannot be read off `rectForOffset` here: the edit left the caret's line
        // waiting to be laid out, and until it is, the rect is the line's start. Pasting a long line then read as
        // visible and left the caret off the trailing edge, and typing in a long line scrolled horizontally read as
        // hidden and moved the view on every keystroke. `scrollSelectionToVisible` lays the line out first, and it
        // leaves the view alone when the caret is already showing.
        //
        // A caller that skips the selection update is applying one step of a batch, an indent or a grouped undo, whose
        // selection still describes the text before the edit. It reveals the final selection once the batch is done.
        guard !skipUpdateSelection else { return }
        scrollSelectionToVisible()
    }

    /// Replace the characters in a range with a new string.
    /// - Parameters:
    ///   - range: The range to replace.
    ///   - string: The string to insert in the range.
    ///   - skipUpdateSelection: Skips the selection update step
    func replaceCharacters(
        in range: NSRange,
        with string: String,
        skipUpdateSelection: Bool = false
    ) {
        replaceCharacters(in: [range], with: string, skipUpdateSelection: skipUpdateSelection)
    }

    /// Iterates over all text selections in the `TextView` and applies the provided callback.
    ///
    /// This method is typically used when you need to perform an operation on each text selection in the editor,
    /// such as adjusting indentation, or other selection-based operations. The callback
    /// is executed for each selection, and you can modify the selection or perform related tasks.
    ///
    /// - Parameters:
    /// - callback: A closure that will be executed for each selection in the `TextView`. It takes two parameters:
    /// a `TextView` instance, allowing access to the view's properties and methods and a
    /// `TextSelectionManager.TextSelection` representing the current selection to operate on.
    ///
    /// - Note: The selections are iterated in reverse order, so modifications to earlier selections won't affect later
    ///   ones. The method automatically calls `notifyAfterEdit()` on the `selectionManager` after all
    ///   selections are processed.
    func editSelections(callback: (TextView, TextSelectionManager.TextSelection) -> Void) {
        for textSelection in selectionManager.textSelections.reversed() {
            callback(self, textSelection)
        }
        selectionManager.notifyAfterEdit(force: true)
    }
}
