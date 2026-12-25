//
//  TreeSitterClient+Highlight.swift
//  TableProEditorKit
//
//  Created by Khan Winter on 3/10/23.
//

import Foundation
import SwiftTreeSitter
import TableProGrammars

extension TreeSitterClient {
    func queryHighlightsForRange(range: NSRange) -> [HighlightRange] {
        let (state, text) = pipeline.withValue { ($0.state, $0.stateText) }
        guard let state, let text else { return [] }
        let readCallback = text.readCallback

        var highlights: [HighlightRange] = []
        var injectedSet = IndexSet(integersIn: range)

        for layer in state.layers where layer.id != state.primaryLayer.id {
            // Query injected only if a layer's ranges intersects with `range`
            for layerRange in layer.ranges {
                if let rangeIntersection = range.intersection(layerRange) {
                    let queryResult = queryLayerHighlights(
                        layer: layer,
                        range: rangeIntersection,
                        readCallback: readCallback
                    )

                    highlights.append(contentsOf: queryResult)
                    injectedSet.remove(integersIn: rangeIntersection)
                }
            }
        }

        // Query primary for any ranges that weren't used in the injected layers.
        for range in injectedSet.rangeView {
            let queryResult = queryLayerHighlights(
                layer: state.layers[0],
                range: NSRange(range),
                readCallback: readCallback
            )
            highlights.append(contentsOf: queryResult)
        }

        return highlights
    }

    /// Queries the given language layer for any highlights.
    /// - Parameters:
    ///   - layer: The layer to query.
    ///   - range: The range to query for.
    /// - Returns: Any ranges to highlight.
    internal func queryLayerHighlights(
        layer: LanguageLayer,
        range: NSRange,
        readCallback: @escaping SwiftTreeSitter.Predicate.TextProvider
    ) -> [HighlightRange] {
        guard let tree = layer.tree,
              let rootNode = tree.rootNode else {
            return []
        }

        guard let queryCursor = layer.languageQuery?.execute(node: rootNode, in: tree) else {
            return []
        }
        queryCursor.setRange(range)
        queryCursor.matchLimit = Constants.matchLimit

        return highlightsFromCursor(cursor: queryCursor, includedRange: range, readCallback: readCallback)
    }

    /// Resolves a query cursor to the highlight ranges it contains.
    /// - Parameters:
    ///     - cursor: The cursor to resolve.
    ///     - includedRange: The range to include highlights from.
    ///     - readCallback: Reads the text the cursor's tree was parsed from, for the query's predicates.
    /// - Returns: Any highlight ranges contained in the cursor.
    internal func highlightsFromCursor(
        cursor: QueryCursor,
        includedRange: NSRange,
        readCallback: @escaping SwiftTreeSitter.Predicate.TextProvider
    ) -> [HighlightRange] {
        cursor
            .resolve(with: .init(textProvider: readCallback)) // Resolve our cursor against the query
            .highlightRanges(within: includedRange)
    }
}

extension Sequence<QueryMatch> {
    /// One highlight for each range, by its lowest indexed capture. The editor keeps the first of
    /// two highlights on a range and a view that only shows code draws the last, so a number, which the SQL grammar also
    /// captures as a string, had one color in the editor and another beside it.
    func highlightRanges(within includedRange: NSRange? = nil) -> [HighlightRange] {
        var highlights: [HighlightRange] = []
        var found: [NSRange: (index: Int, position: Int)] = [:]
        // SwiftTreeSitter returns captures in the reverse order of what we need to filter with.
        for capture in flatMap(\.captures).reversed() {
            let existing = found[capture.range]
            if let existing, existing.index <= capture.index { continue }
            guard let name = CaptureName.fromString(capture.name) else { continue }
            let range = includedRange.map { capture.range.intersection($0) ?? .zero } ?? capture.range
            guard range.length > 0 else { continue }

            let highlight = HighlightRange(range: range, capture: name)
            if let existing {
                highlights[existing.position] = highlight
            } else {
                highlights.append(highlight)
            }
            found[capture.range] = (capture.index, existing?.position ?? highlights.count - 1)
        }
        return highlights
    }
}
