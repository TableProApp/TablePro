import Foundation

/// Moves positions through edits made somewhere else, the way the core moves everyone's selections
/// (`core/crates/live-text/src/shape.rs`).
public struct PositionShift {
    public enum Side {
        /// Stays ahead of text inserted right here.
        case before
        /// Moves behind it.
        case after
    }

    // Ascending, in the coordinates of the text before the first one.
    let edits: [TextReplacement]

    /// - Parameter edits: In the coordinates of the text before any of them, not overlapping.
    public init(_ edits: [TextReplacement]) {
        self.edits = edits
            .filter { !$0.range.isEmpty || !$0.string.isEmpty }
            .sorted { $0.range.location < $1.range.location }
    }

    public var isEmpty: Bool { edits.isEmpty }

    public func moved(_ position: Int, _ side: Side) -> Int {
        var shift = 0
        for edit in edits {
            let range = edit.range
            let length = (edit.string as NSString).length
            if position < range.location || (position == range.location && side == .before) { break }
            if position < range.max { return range.location + shift + length }
            shift += length - range.length
        }
        return position + shift
    }

    /// A caret stays ahead of text inserted at it, and text inserted at either end of a range stays outside.
    public func moved(_ range: NSRange) -> NSRange {
        guard !range.isEmpty else { return NSRange(location: moved(range.location, .before), length: 0) }
        let start = moved(range.location, .after)
        return NSRange(location: start, length: max(0, moved(range.max, .before) - start))
    }

    /// Whether an edit changes text in the range or stands right at one of its ends.
    public func touches(_ range: NSRange) -> Bool {
        edits.contains { $0.range.location <= range.max && $0.range.max >= range.location }
    }

    /// Where the new text of each edit stands afterwards.
    var insertedRanges: [NSRange] {
        var shift = 0
        return edits.map { edit in
            let length = (edit.string as NSString).length
            defer { shift += length - edit.range.length }
            return NSRange(location: edit.range.location + shift, length: length)
        }
    }
}
