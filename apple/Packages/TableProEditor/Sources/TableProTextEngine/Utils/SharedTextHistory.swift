import Foundation

public enum SharedEditStep: Equatable, Sendable {
    case new
    /// Goes on with the step before, as one run of typing.
    case joined
    /// In the text but not in the history, such as each key of an open composition.
    case unrecorded
}

/// The history of a text other people edit too. Every edit of theirs moves the ranges an undo manager keeps, so
/// whoever merges the edits keeps the history, and ``CEUndoManager`` asks there.
@MainActor
public protocol SharedTextHistory: AnyObject {
    var canUndo: Bool { get }
    var canRedo: Bool { get }

    /// Called for each local edit, right before the text changes.
    func record(_ edit: TextReplacement, step: SharedEditStep)

    /// A composition ended, and its text, unrecorded so far, counts as typed.
    func recordComposition(in ranges: [NSRange], step: SharedEditStep)

    /// What the editor has to change, in the coordinates of the text as it is. `nil` when there is no step left.
    func undo() -> [TextReplacement]?
    func redo() -> [TextReplacement]?
}
