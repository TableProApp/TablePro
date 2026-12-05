//
//  FindPanelViewModel+Emphasis.swift
//  TableProEditorKit
//
//  Created by Khan Winter on 4/18/25.
//

import TableProTextEngine

extension FindPanelViewModel {
    /// Shows every match, the nearest to the caret active. The matches go to a windowed group, which builds a layer
    /// only for the ones on screen, so a document with tens of thousands of matches costs a handful of layers.
    func addMatchEmphases() {
        guard let target = target, let emphasisManager = target.textView.emphasisManager else {
            return
        }
        refreshMatchesIfStale()
        // Selecting the active match moves the document selection, so it must read the matches as the text is now, not
        // the set from before an edit whose off-main search has not landed.
        resolvePendingResearch()

        let emphases = findMatches.enumerated().map { index, range in
            Emphasis(
                range: range,
                style: .standard,
                inactive: index != currentFindMatchIndex,
                selectInDocument: index == currentFindMatchIndex
            )
        }

        emphasisManager.setWindowedEmphases(emphases, for: EmphasisGroup.find)
    }

    func flashCurrentMatch() {
        refreshMatchesIfStale()
        guard let target = target,
              let emphasisManager = target.textView.emphasisManager,
              let currentFindMatchIndex else {
            return
        }

        let currentMatch = findMatches[currentFindMatchIndex]

        // Clear existing emphases
        emphasisManager.removeEmphases(for: EmphasisGroup.find)

        // Create emphasis with the nearest match as active
        let emphasis = (
            Emphasis(
                range: currentMatch,
                style: .standard,
                flash: true,
                inactive: false,
                selectInDocument: true
            )
        )

        // Add the emphasis
        emphasisManager.addEmphases([emphasis], for: EmphasisGroup.find)
    }

    func clearMatchEmphases() {
        target?.textView.emphasisManager?.removeEmphases(for: EmphasisGroup.find)
    }
}
