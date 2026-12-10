//
//  SourceEditorState.swift
//  TableProEditorKit
//
//  Created by Khan Winter on 6/19/25.
//

import AppKit

public struct SourceEditorState: Equatable, Hashable, Sendable, Codable {
    public var cursorPositions: [CursorPosition]?
    public var scrollPosition: CGPoint?
    public var findPanelVisible: Bool?
    public var collapsedFoldRanges: [Range<Int>]?

    public init(
        cursorPositions: [CursorPosition]? = nil,
        scrollPosition: CGPoint? = nil,
        findPanelVisible: Bool? = nil,
        collapsedFoldRanges: [Range<Int>]? = nil
    ) {
        self.cursorPositions = cursorPositions
        self.scrollPosition = scrollPosition
        self.findPanelVisible = findPanelVisible
        self.collapsedFoldRanges = collapsedFoldRanges
    }
}
