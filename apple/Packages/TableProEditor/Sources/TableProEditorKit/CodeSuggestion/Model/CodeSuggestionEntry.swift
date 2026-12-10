//
//  CodeSuggestionEntry.swift
//  TableProEditorKit
//
//  Created by Khan Winter on 7/22/25.
//

import AppKit
import SwiftUI

// Represents an item that can be displayed in the code suggestion view
public protocol CodeSuggestionEntry {
    var label: String { get }
    var detail: String? { get }
    var documentation: String? { get }

    // Leave as `nil` if the link is in the same document.
    var pathComponents: [String]? { get }
    var targetPosition: CursorPosition? { get }
    var sourcePreview: String? { get }

    // A symbol drawn hierarchical in the label's color, never a colored badge.
    var image: Image { get }

    var deprecated: Bool { get }

    // Character index ranges in the label that matched the user's typed prefix.
    var matchedRanges: [Range<Int>] { get }
}

public extension CodeSuggestionEntry {
    var matchedRanges: [Range<Int>] { [] }
}
