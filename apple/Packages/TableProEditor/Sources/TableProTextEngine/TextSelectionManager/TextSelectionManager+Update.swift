//
//  TextSelectionManager+Update.swift
//  TableProTextEngine
//
//  Created by Khan Winter on 10/22/23.
//

import Foundation

public extension TextSelectionManager {
    func didReplaceCharacters(in range: NSRange, replacementLength: Int) {
        // Net shift = chars added - chars removed. Selections past `range.max` move by this delta.
        // The previous formula short-circuited to `replacementLength` when non-zero, which dropped
        // the chars-removed term and over-shifted selections after a same-length replace (e.g. the
        // multi-cursor IME path replaces each marked range char-for-char).
        let delta = replacementLength - range.length
        for textSelection in self.textSelections {
            // A pivot that survives the edit points at an offset that no longer means what it did, and the
            // modifying motions subtract against it until the range length goes negative.
            textSelection.pivot = nil
            textSelection.suggestedXPos = nil
            if textSelection.range.location > range.max {
                textSelection.range.location = max(0, textSelection.range.location + delta)
                textSelection.range.length = 0
            } else if textSelection.range.intersection(range) != nil
                        || textSelection.range == range
                        || (textSelection.range.isEmpty && textSelection.range.location == range.max) {
                if replacementLength > 0 {
                    textSelection.range.location = range.location + replacementLength
                } else {
                    textSelection.range.location = range.location
                }
                textSelection.range.length = 0
            } else {
                textSelection.range.length = 0
            }
        }

        removeDuplicateSelections()
    }

    /// Carries every selection through edits someone else made. Each one keeps its text, its direction and its caret
    /// view.
    internal func move(through shift: PositionShift) {
        for textSelection in textSelections {
            let isReversed = textSelection.pivot == textSelection.range.max
            let moved = shift.moved(textSelection.range)
            if textSelection.pivot != nil {
                textSelection.pivot = isReversed ? moved.max : moved.location
            }
            textSelection.suggestedXPos = nil
            textSelection.range = moved
        }
        removeDuplicateSelections()
    }

    /// Call once the lines are laid out again: until then a caret's rect is the start of its line.
    internal func didMove() {
        updateSelectionViews(skipTimerReset: true)
        setNeedsDisplayForSelections()
        // The person moved nothing, so a screen reader is not told.
        notifySelectionChanged(announces: false)
    }

    private func removeDuplicateSelections() {
        var allRanges: Set<NSRange> = []
        for (idx, selection) in self.textSelections.enumerated().reversed() {
            if allRanges.contains(selection.range) {
                selection.view?.removeFromSuperview()
                self.textSelections.remove(at: idx)
            } else {
                allRanges.insert(selection.range)
            }
        }
    }

    func notifyAfterEdit(force: Bool = false) {
        updateSelectionViews(force: force)
        // An edit moves the selections whether or not a caret view moved, and a view that is not first responder has
        // no caret view at all.
        setNeedsDisplayForSelections()
        notifySelectionChanged()
    }
}
