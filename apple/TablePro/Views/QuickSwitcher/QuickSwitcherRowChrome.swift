//
//  QuickSwitcherRowChrome.swift
//  TablePro
//

import SwiftUI

// The bold run over the characters a fuzzy match hit, drawn the same way by every chooser.
internal enum QuickSwitcherRowChrome {
    static func highlightedName(_ name: String, matchedIndices: [Int]) -> AttributedString {
        var attributed = AttributedString(name)
        guard !matchedIndices.isEmpty else { return attributed }
        let characterIndices = Array(attributed.characters.indices)
        for index in matchedIndices where index < characterIndices.count {
            let start = characterIndices[index]
            let end = attributed.characters.index(after: start)
            attributed[start..<end].font = .body.weight(.semibold)
        }
        return attributed
    }
}
