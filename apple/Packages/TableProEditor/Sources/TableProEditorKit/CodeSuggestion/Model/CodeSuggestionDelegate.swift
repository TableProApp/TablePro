//
//  CodeSuggestionDelegate.swift
//  TableProEditorKit
//
//  Created by Abe Malla on 12/26/24.
//

import TableProTextEngine

@MainActor
public protocol CodeSuggestionDelegate: AnyObject {
    func completionTriggerCharacters() -> Set<String>

    // Optional. In the turn of the key or command that asks, before the request starts; a request that only
    // refreshes an open window, or asks again after one ends, does not call it.
    func completionRequestDidBegin(textView: TextViewController)

    func completionSuggestionsRequested(
        textView: TextViewController,
        cursorPosition: CursorPosition,
        isManualTrigger: Bool
    ) async -> CodeSuggestionResponse?

    // This can't be async, we need it to be snappy. At most, it should just be filtering completion items
    func completionOnCursorMove(
        textView: TextViewController,
        cursorPosition: CursorPosition
    ) -> [CodeSuggestionEntry]?

    // Optional. True when the items `completionOnCursorMove` gave for this position are a partial pool: the window
    // keeps them and asks for the full answer behind them.
    func completionNeedsFreshItems(textView: TextViewController, cursorPosition: CursorPosition) -> Bool

    // Optional. Someone else's edits are about to go in. True when none of them touches the word being completed and the
    // delegate has moved its positions along; otherwise the window closes.
    func completionTextWillShift(textView: TextViewController, by shift: PositionShift) -> Bool

    // Optional
    func completionWindowDidShow(textView: TextViewController, itemCount: Int)

    // Optional
    func completionWindowDidClose()

    func completionWindowApplyCompletion(
        item: CodeSuggestionEntry,
        textView: TextViewController,
        cursorPosition: CursorPosition?
    )
    // Optional
    func completionWindowDidSelect(item: CodeSuggestionEntry)
}

public extension CodeSuggestionDelegate {
    func completionTriggerCharacters() -> Set<String> { [] }
    func completionRequestDidBegin(textView: TextViewController) { }
    func completionNeedsFreshItems(textView: TextViewController, cursorPosition: CursorPosition) -> Bool { false }
    func completionTextWillShift(textView: TextViewController, by shift: PositionShift) -> Bool { false }
    func completionWindowDidShow(textView: TextViewController, itemCount: Int) { }
    func completionWindowDidClose() { }
    func completionWindowDidSelect(item: CodeSuggestionEntry) { }

    func completionSuggestionsRequested(
        textView: TextViewController,
        cursorPosition: CursorPosition,
        isManualTrigger: Bool
    ) async -> CodeSuggestionResponse? {
        await completionSuggestionsRequested(textView: textView, cursorPosition: cursorPosition)
    }

    func completionSuggestionsRequested(
        textView: TextViewController,
        cursorPosition: CursorPosition
    ) async -> CodeSuggestionResponse? {
        nil
    }
}
