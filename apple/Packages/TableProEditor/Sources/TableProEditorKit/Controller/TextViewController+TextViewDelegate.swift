//
//  TextViewController+TextViewDelegate.swift
//  TableProEditorKit
//
//  Created by Khan Winter on 10/14/23.
//

import Foundation
import TableProTextEngine
import TextStory

extension TextViewController: TextViewDelegate {
    public func textView(_ textView: TextView, willReplaceContentsIn range: NSRange, with string: String) {
        textFinderTextWillChange()
        pendingEditRemovesLineBreak = range.length > 0
            && (textView.textStorage.string as NSString)
                .rangeOfCharacter(from: .newlines, options: [], range: range).location != NSNotFound
        for coordinator in self.textCoordinators.values() {
            if let coordinator = coordinator as? TextViewDelegate {
                coordinator.textView(textView, willReplaceContentsIn: range, with: string)
            }
        }
    }

    public func textView(_ textView: TextView, didReplaceContentsIn range: NSRange, with string: String) {
        gutterView.setNeedsDisplayForEdit(
            at: range.location,
            movesLinesBelow: wrapLines || pendingEditRemovesLineBreak
                || (string as NSString).rangeOfCharacter(from: .newlines).location != NSNotFound
        )
        pendingEditRemovesLineBreak = false
        textFinderTextDidChange()
        snippetTextDidReplace(in: range, with: string)
        for coordinator in self.textCoordinators.values() {
            if let coordinator = coordinator as? TextViewDelegate {
                coordinator.textView(textView, didReplaceContentsIn: range, with: string)
            } else {
                coordinator.textViewDidChangeText(controller: self)
            }
        }

        guard !isApplyingUnfilteredEdits else {
            suggestionTriggerModel.programmaticEditDidReplaceContents()
            return
        }
        suggestionTriggerModel.textView(textView, didReplaceContentsIn: range, with: string)
    }

    public func textView(_ textView: TextView, shouldReplaceContentsIn range: NSRange, with string: String) -> Bool {
        let mutation = TextMutation(
            string: string,
            range: range,
            limit: textView.textStorage.length
        )

        return shouldApplyMutation(mutation, to: textView)
    }
}
