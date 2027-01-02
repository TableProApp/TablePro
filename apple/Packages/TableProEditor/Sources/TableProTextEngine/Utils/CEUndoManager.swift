//
//  CEUndoManager.swift
//  TableProTextEngine
//
//  Created by Khan Winter on 7/8/23.
//

import AppKit
import TextStory

/// Maintains a history of edits applied to the editor and allows for undo/redo actions using those edits.
/// 
/// This object also groups edits into sequences that make for a better undo/redo editing experience such as:
/// - Breaking undo groups on newlines
/// - Grouping pasted text
///
/// If needed, the automatic undo grouping can be overridden using the `beginGrouping()` and `endGrouping()` methods.
///
/// The undo and redo stacks together hold at most ``maximumHistoryBytes``. A new step that goes over it drops the
/// oldest steps first, as `levelsOfUndo` does for `UndoManager`, measured in bytes so one whole-document replace cannot
/// outweigh thousands of keystrokes.
public class CEUndoManager: UndoManager {
    /// The default ``maximumHistoryBytes``: enough for several whole-document replaces of a large script.
    public static let defaultMaximumHistoryBytes = 32 * 1_024 * 1_024

    /// Represents a group of mutations that should be treated as one mutation when undoing/redoing.
    struct UndoGroup {
        var mutations: [Mutation]
        /// What the group's mutations hold, in bytes.
        var bytes: Int

        init(mutations: [Mutation]) {
            self.mutations = mutations
            self.bytes = mutations.reduce(0) { $0 + $1.bytes }
        }

        mutating func append(_ mutation: Mutation) {
            mutations.append(mutation)
            bytes += mutation.bytes
        }
    }

    /// A single undo mutation.
    struct Mutation {
        var mutation: TextMutation
        var inverse: TextMutation

        /// The text both sides keep, as UTF-16, plus the mutation itself, so even an empty one is charged.
        var bytes: Int {
            (mutation.string.utf16.count + inverse.string.utf16.count) * MemoryLayout<UInt16>.size
                + MemoryLayout<Mutation>.stride
        }
    }

    public struct History {
        var undoStack: [UndoGroup]
        var redoStack: [UndoGroup]

        public var isEmpty: Bool { undoStack.isEmpty && redoStack.isEmpty }

        /// What the history holds, in bytes, charged the way ``CEUndoManager/maximumHistoryBytes`` is.
        public var bytes: Int {
            undoStack.reduce(0) { $0 + $1.bytes } + redoStack.reduce(0) { $0 + $1.bytes }
        }
    }

    /// The most the undo and redo stacks may hold together, in bytes of text. The newest step is kept even when it
    /// alone is larger, so the edit just made can always be undone. Zero means no limit.
    public var maximumHistoryBytes = CEUndoManager.defaultMaximumHistoryBytes {
        didSet { trimToBudget() }
    }

    /// What the undo and redo stacks hold now, in bytes.
    public private(set) var historyBytes = 0

    private var _isUndoing: Bool = false
    private var _isRedoing: Bool = false

    override public var isUndoing: Bool { _isUndoing }
    override public var isRedoing: Bool { _isRedoing }

    override public var undoCount: Int { undoStack.count }
    override public var redoCount: Int { redoStack.count }

    override public var canUndo: Bool { sharedHistory?.canUndo ?? !undoStack.isEmpty }
    override public var canRedo: Bool { sharedHistory?.canRedo ?? !redoStack.isEmpty }

    /// Set while other people edit this text too. This manager then keeps no steps of its own: it says which edits
    /// belong to one step and applies what the shared history answers.
    public weak var sharedHistory: (any SharedTextHistory)? {
        didSet {
            guard sharedHistory !== oldValue else { return }
            clearStack()
            // The shared text has no other, and it is the document's own once nobody shares it any more.
            if sharedHistory != nil { textView?.layoutManager.detectedLineEnding = .lineFeed }
            lastShared = nil
            shouldBreakNextGroup = true
        }
    }

    // The last recorded edit, which says whether the next one goes on with it.
    private var lastShared: Mutation?

    /// A stack of operations that can be undone.
    private var undoStack: [UndoGroup] = []
    /// A stack of operations that can be redone.
    private var redoStack: [UndoGroup] = []

    private weak var textView: TextView?
    public private(set) var isGrouping: Bool = false

    /// After ``endUndoGrouping`` is called, we'd expect the next mutation to be exclusive no matter what. This
    /// flag facilitates that, and is set by ``endUndoGrouping``
    private var shouldBreakNextGroup: Bool = false

    /// True when the manager is ignoring mutations.
    private var isDisabled: Bool = false

    // MARK: - Init

    override public init() { }

    convenience init(textView: TextView) {
        self.init()
        self.textView = textView
    }

    // MARK: - Undo/Redo

    /// Performs an undo operation if there is one available.
    override public func undo() {
        guard !isDisabled, let textView else {
            return
        }
        // An open composition is in the text but not in the history; accepting it first, as `NSTextView` does, keeps
        // every inverse range pointing at the text it was recorded against.
        textView.acceptComposition()

        if let sharedHistory {
            _isUndoing = true
            applyShared(sharedHistory.undo(), to: textView, will: .NSUndoManagerWillUndoChange, did: .NSUndoManagerDidUndoChange)
            _isUndoing = false
            return
        }
        guard let item = undoStack.popLast() else {
            NSSound.beep()
            return
        }

        _isUndoing = true
        NotificationCenter.default.post(name: .NSUndoManagerWillUndoChange, object: self)
        textView.textStorage.beginEditing()
        for mutation in item.mutations.reversed() {
            textView.replaceCharacters(
                in: mutation.inverse.range,
                with: mutation.inverse.string,
                skipUpdateSelection: true
            )
        }
        textView.textStorage.endEditing()

        updateSelectionsForMutations(mutations: item.mutations.map { $0.mutation })
        textView.scrollSelectionToVisible()

        NotificationCenter.default.post(name: .NSUndoManagerDidUndoChange, object: self)
        redoStack.append(item)
        _isUndoing = false
    }

    /// Performs a redo operation if there is one available.
    override public func redo() {
        guard !isDisabled, let textView else {
            return
        }
        textView.acceptComposition()

        if let sharedHistory {
            _isRedoing = true
            applyShared(sharedHistory.redo(), to: textView, will: .NSUndoManagerWillRedoChange, did: .NSUndoManagerDidRedoChange)
            _isRedoing = false
            return
        }
        guard let item = redoStack.popLast() else {
            NSSound.beep()
            return
        }

        _isRedoing = true
        NotificationCenter.default.post(name: .NSUndoManagerWillRedoChange, object: self)
        textView.selectionManager.removeCursors()
        textView.textStorage.beginEditing()
        for mutation in item.mutations {
            textView.replaceCharacters(
                in: mutation.mutation.range,
                with: mutation.mutation.string,
                skipUpdateSelection: true
            )
        }
        textView.textStorage.endEditing()

        updateSelectionsForMutations(mutations: Self.redoneRanges(of: item.mutations))
        textView.scrollSelectionToVisible()

        NotificationCenter.default.post(name: .NSUndoManagerDidRedoChange, object: self)
        undoStack.append(item)
        _isRedoing = false
    }

    private func applyShared(
        _ edits: [TextReplacement]?,
        to textView: TextView,
        will: Notification.Name,
        did: Notification.Name
    ) {
        lastShared = nil
        guard let edits else {
            NSSound.beep()
            return
        }
        NotificationCenter.default.post(name: will, object: self)
        textView.applySharedUndo(edits)
        NotificationCenter.default.post(name: did, object: self)
    }

    /// Each inverse range is where its text sat right after its own mutation. Mutations applied after it and in front
    /// of it have moved that text since. In a group applied last to first, like Replace All, that is every later
    /// mutation, so a running sum does it in one pass; in a group applied first to last, like an indent, it is none.
    private static func redoneRanges(of mutations: [Mutation]) -> [TextMutation] {
        let pairs = zip(mutations, mutations.dropFirst())
        let isLastToFirst = pairs.allSatisfy { NSMaxRange($1.mutation.range) <= $0.mutation.range.location }
        let isFirstToLast = pairs.allSatisfy { $1.mutation.range.location >= NSMaxRange($0.inverse.range) }
        var shifts = [Int](repeating: 0, count: mutations.count)
        if isLastToFirst {
            var later = 0
            for index in mutations.indices.reversed() {
                shifts[index] = later
                later += delta(of: mutations[index].mutation)
            }
        } else if !isFirstToLast {
            for index in mutations.indices {
                let location = mutations[index].inverse.range.location
                for laterIndex in (index + 1)..<mutations.count
                where NSMaxRange(mutations[laterIndex].mutation.range) <= location {
                    shifts[index] += delta(of: mutations[laterIndex].mutation)
                }
            }
        }
        return mutations.indices.map { index in
            let inverse = mutations[index].inverse
            return TextMutation(
                string: inverse.string,
                range: NSRange(location: inverse.range.location + shifts[index], length: inverse.range.length),
                limit: inverse.limit + shifts[index]
            )
        }
    }

    private static func delta(of mutation: TextMutation) -> Int {
        (mutation.string as NSString).length - mutation.range.length
    }

    /// We often undo/redo a group of mutations that contain updated ranges that are next to each other but for a user
    /// should be one continuous range. This merges those ranges into a set of disjoint ranges before updating the
    /// selection manager.
    private func updateSelectionsForMutations(mutations: [TextMutation]) {
        if mutations.reduce(0, { $0 + $1.range.length }) == 0 {
            if let minimumMutation = mutations.min(by: { $0.range.location < $1.range.location }) {
                // If the mutations are only deleting text (no replacement), we just place the cursor at the last range,
                // since all the ranges are the same but the other method will return no ranges (empty range).
                textView?.selectionManager.setSelectedRange(
                    NSRange(location: minimumMutation.range.location, length: 0)
                )
            }
        } else {
            let mergedRanges = mutations.reduce(into: IndexSet(), { set, mutation in
                set.insert(range: mutation.range)
            })
            textView?.selectionManager.setSelectedRanges(mergedRanges.rangeView.map { NSRange($0) })
        }
    }

    /// Clears the undo/redo stacks.
    public func clearStack() {
        undoStack.removeAll()
        redoStack.removeAll()
        historyBytes = 0
    }

    public var history: History {
        History(undoStack: undoStack, redoStack: redoStack)
    }

    // The next edit starts its own step instead of joining the restored history's last one.
    public func restore(_ history: History) {
        undoStack = history.undoStack
        redoStack = history.redoStack
        historyBytes = history.bytes
        isGrouping = false
        shouldBreakNextGroup = true
        trimToBudget()
    }

    // MARK: - Mutations

    override public func registerUndo(withTarget target: Any, selector: Selector, object anObject: Any?) {
        // no-op, but just in case to save resources:
        removeAllActions()
    }

    /// Registers a mutation into the undo stack.
    ///
    /// Calling this method while the manager is disabled or in an undo/redo operation will result in a no-op.
    /// - Parameter mutation: The mutation to register for undo/redo
    public func registerMutation(_ mutation: TextMutation) {
        removeAllActions()
        guard let textStorage = textView?.textStorage else { return }
        if let sharedHistory {
            let step = sharedStep(for: mutation, in: textStorage)
            sharedHistory.record(TextReplacement(range: mutation.range, string: mutation.string), step: step)
            return
        }
        guard isRecording else { return }
        push(Mutation(mutation: mutation, inverse: textStorage.inverseMutation(for: mutation)))
    }

    private func sharedStep(for mutation: TextMutation, in textStorage: NSTextStorage) -> SharedEditStep {
        guard isRecording else { return .unrecorded }
        let new = Mutation(mutation: mutation, inverse: textStorage.inverseMutation(for: mutation))
        let joins = !shouldBreakNextGroup
            && lastShared.map { isGrouping || shouldContinueGroup(new, lastMutation: $0) } ?? false
        lastShared = new
        shouldBreakNextGroup = false
        return joins ? .joined : .new
    }

    /// Typing goes on as one step although someone else's edit moved it.
    func shiftSharedStep(through shift: PositionShift) {
        guard let last = lastShared else { return }
        let side: PositionShift.Side = last.mutation.range.isEmpty ? .after : .before
        let location = shift.moved(last.mutation.range.location, side)
        let moved = TextMutation(
            string: last.mutation.string,
            range: NSRange(location: location, length: last.mutation.range.length),
            limit: last.mutation.limit
        )
        lastShared = Mutation(mutation: moved, inverse: last.inverse)
    }

    /// Records text already in the document as if it had just been typed there.
    ///
    /// An input method's composition stays out of the history while it is marked, since every keystroke rewrites it.
    /// When it ends without a commit its text stays, and this makes that text an undoable insertion.
    /// - Parameter ranges: Where the text sits now. They must not overlap.
    public func registerInsertions(in ranges: [NSRange]) {
        removeAllActions()
        guard let textStorage = textView?.textStorage, isRecording else {
            return
        }
        if let sharedHistory {
            let written = ranges.filter { !$0.isEmpty }.sorted { $0.location < $1.location }
            guard !written.isEmpty else { return }
            sharedHistory.recordComposition(in: written, step: isGrouping && !shouldBreakNextGroup ? .joined : .new)
            lastShared = nil
            shouldBreakNextGroup = false
            return
        }
        var length = textStorage.length - ranges.reduce(0) { $0 + $1.length }
        for range in ranges.sorted(by: { $0.location < $1.location }) where !range.isEmpty {
            let mutation = TextMutation(
                insert: textStorage.substring(from: range) ?? "",
                at: range.location,
                limit: length
            )
            length += range.length
            push(Mutation(mutation: mutation, inverse: TextMutation(delete: range, limit: length)))
        }
    }

    private var isRecording: Bool {
        !isDisabled && !isUndoing && !isRedoing
    }

    private func push(_ newMutation: Mutation) {
        // We can continue a group if:
        // - A group exists
        // - We're not direct to break the current group
        // - We're forced grouping OR we automagically detect we can group.
        if !undoStack.isEmpty,
            let lastMutation = undoStack.last?.mutations.last,
           !shouldBreakNextGroup,
           isGrouping || shouldContinueGroup(newMutation, lastMutation: lastMutation) {
            undoStack[undoStack.count - 1].append(newMutation)
        } else {
            undoStack.append(UndoGroup(mutations: [newMutation]))
            shouldBreakNextGroup = false
        }
        historyBytes += newMutation.bytes - redoStack.reduce(0) { $0 + $1.bytes }
        redoStack.removeAll()
        trimToBudget()
    }

    /// Drops the oldest steps until the history fits ``maximumHistoryBytes``: the bottom of the undo stack, then the
    /// bottom of the redo stack, which is the step furthest from the text. One step always stays.
    private func trimToBudget() {
        guard maximumHistoryBytes > 0, historyBytes > maximumHistoryBytes else { return }
        var bytes = historyBytes
        var droppedUndo = 0
        while bytes > maximumHistoryBytes, droppedUndo < undoStack.count,
              undoStack.count - droppedUndo + redoStack.count > 1 {
            bytes -= undoStack[droppedUndo].bytes
            droppedUndo += 1
        }
        var droppedRedo = 0
        while bytes > maximumHistoryBytes, droppedRedo < redoStack.count,
              undoStack.count - droppedUndo + redoStack.count - droppedRedo > 1 {
            bytes -= redoStack[droppedRedo].bytes
            droppedRedo += 1
        }
        undoStack.removeFirst(droppedUndo)
        redoStack.removeFirst(droppedRedo)
        historyBytes = bytes
    }

    // MARK: - Grouping

    /// Groups all incoming mutations.
    override public func beginUndoGrouping() {
        guard !isGrouping else { return }
        isGrouping = true
        // This is a new undo group, break for it.
        shouldBreakNextGroup = true
    }

    /// Stops grouping all incoming mutations.
    override public func endUndoGrouping() {
        guard isGrouping else { return }
        isGrouping = false
        // We just ended a group, do not allow the next mutation to be added to the group we just made.
        shouldBreakNextGroup = true
    }

    /// Determines whether or not two mutations should be grouped.
    ///
    /// Will break group if:
    /// - Last mutation is delete and new is insert, and vice versa *(insert and delete)*.
    /// - Last mutation was not whitespace, new is whitespace *(insert)*.
    /// - New mutation is a newline *(insert and delete)*.
    /// - New mutation is not sequential with the last one *(insert and delete)*.
    ///
    /// - Parameters:
    ///   - mutation: The current mutation.
    ///   - lastMutation: The last mutation applied to the document.
    /// - Returns: Whether or not the given mutations can be grouped.
    private func shouldContinueGroup(_ mutation: Mutation, lastMutation: Mutation) -> Bool {
        // If last mutation was delete & new is insert or vice versa, split group
        if (mutation.mutation.range.length > 0 && lastMutation.mutation.range.length == 0)
            || (mutation.mutation.range.length == 0 && lastMutation.mutation.range.length > 0) {
            return false
        }

        if mutation.mutation.string.isEmpty {
            // Deleting
            return (
                lastMutation.mutation.range.location == mutation.mutation.range.max
                && LineEnding(line: lastMutation.inverse.string) == nil
            )
        } else {
            // Inserting

            // Only attempt this check if the mutations are small enough.
            // If the last mutation was not whitespace, and the new one is, break the group.
            if lastMutation.mutation.string.count < 1_024
                && mutation.mutation.string.count < 1_024
                && !lastMutation.mutation.string.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                && mutation.mutation.string.trimmingCharacters(in: .whitespaces).isEmpty {
                return false
            }

            return (
                lastMutation.mutation.range.max + 1 == mutation.mutation.range.location
                && LineEnding(line: mutation.mutation.string) == nil
            )
        }
    }

    // MARK: - Disable

    /// Sets the undo manager to ignore incoming mutations until the matching `enable` method is called.
    /// Cannot be nested.
    public func disable() {
        isDisabled = true
    }

    /// Sets the undo manager to begin receiving incoming mutations after a call to `disable`
    /// Cannot be nested.
    public func enable() {
        isDisabled = false
    }

    // MARK: - Internal

    /// Sets a new text view to use for mutation registration, undo/redo operations.
    /// - Parameter newTextView: The new text view.
    func setTextView(_ newTextView: TextView) {
        self.textView = newTextView
    }
}
