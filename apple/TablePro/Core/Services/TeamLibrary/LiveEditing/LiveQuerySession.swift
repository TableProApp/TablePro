//
//  LiveQuerySession.swift
//  TablePro
//

import AppKit
import Combine
import os
import TableProFFI
import TableProTextEngine

// Where the shared text shows while its tab is in front.
@MainActor
internal protocol LiveEditorSurface: AnyObject {
    var liveText: String { get }
    var liveSelections: [NSRange] { get }
    // A word still open in an input method.
    var liveOpenWord: NSRange? { get }
    func goToLive(_ offset: Int)
    func applyLive(_ edits: [TextReplacement])
    func setLiveHistory(_ history: (any SharedTextHistory)?)
    func showLivePeople(_ people: [LivePersonInfo])
}

// The tab's own text, for the time another tab is in front. Typing in a large one reaches it late.
@MainActor
internal protocol LiveTabOwner: AnyObject {
    func liveTabText(_ tabId: UUID) -> String?
    func flushLiveTab(_ tabId: UUID)
    func setLiveTabText(_ text: String, moving shifts: [PositionShift], of tabId: UUID)
    // False when no tab has the text now.
    func keepInLooseTab(_ text: String, from tabId: UUID) -> Bool
}

// One tab whose query is edited together. Every change of the text passes through here once, whoever made it, so the
// editor and the core never have two texts.
@MainActor
internal final class LiveQuerySession: ObservableObject {
    private static let logger = Logger(subsystem: "com.TablePro", category: "LiveEditing")
    // A change this fresh can be in the statement before the person has read it.
    static let freshFor: Duration = .seconds(3)

    let tabId: UUID
    let vaultID: String

    @Published private(set) var state: LiveStateInfo
    @Published private(set) var reading = LiveReading()

    // Who is here, or where it stands.
    var onPresenceChange: (() -> Void)?
    // The person's own text got no tab, so the session is out of it and the core keeps the text for the next one.
    var onNotKept: (() -> Void)?

    private let handle: any LiveQueryHandle
    private weak var tab: (any LiveTabOwner)?
    private weak var surface: (any LiveEditorSurface)?
    private let now: @MainActor () -> ContinuousClock.Instant
    private var touches: [(range: NSRange, at: ContinuousClock.Instant)] = []
    private var isSyncScheduled = false
    private var hasLeft = false
    // The editor drops an edit that doesn't fit its text.
    private var mayDiffer = false
    // What the tab had when this session last read or wrote it, so a change somebody else made there stands out.
    private var tabText: String?

    init(
        tabId: UUID,
        vaultID: String,
        handle: any LiveQueryHandle,
        tab: any LiveTabOwner,
        now: @escaping @MainActor () -> ContinuousClock.Instant = { .now }
    ) {
        self.tabId = tabId
        self.vaultID = vaultID
        self.handle = handle
        self.tab = tab
        self.now = now
        state = handle.state()
        reading.hasJoined = state.phase == .together
    }

    // MARK: - The editor

    func show(in surface: any LiveEditorSurface) {
        guard !hasLeft, self.surface !== surface else { return }
        self.surface = surface
        let shown = surface.liveText
        if let tabText, !Self.isSame(tabText, shown) {
            tellDifference(to: shown)
            mayDiffer = true
        } else {
            let edits = Self.difference(from: shown, to: handle.attach())
            if !edits.isEmpty { surface.applyLive(edits) }
        }
        surface.setLiveHistory(self)
        surface.showLivePeople(state.people)
        sync()
    }

    // For a tab the person switched away from while it joined.
    func beginHidden() {
        guard surface == nil, !hasLeft else { return }
        settleTab()
        sync()
    }

    // Called while the views update, so the tab gets the text a turn later.
    func hide() {
        guard surface != nil else { return }
        leaveSurface()
        tabText = tab?.liveTabText(tabId)
        Task { @MainActor [weak self] in
            self?.settleTab()
        }
    }

    private func leaveSurface() {
        surface?.setLiveHistory(nil)
        surface?.showLivePeople([])
        surface = nil
    }

    private func settleTab() {
        guard surface == nil, !hasLeft, let tab, let text = tab.liveTabText(tabId) else { return }
        let shared = handle.attach()
        let edits = Self.difference(from: text, to: shared)
        if !edits.isEmpty { tab.setLiveTabText(shared, moving: [], of: tabId) }
        tabText = shared
    }

    // The caret or the text changed in the editor. The rest waits for the end of the change.
    func editorChanged() {
        scheduleSync()
    }

    // What was typed in the tab while it joined.
    func adopt(_ text: String) {
        tellDifference(to: text)
    }

    // The whole text was replaced, past the history.
    func documentReplaced() {
        guard let surface, !hasLeft else { return }
        tellDifference(to: surface.liveText)
        mayDiffer = true
        scheduleSync()
    }

    func goTo(_ person: LivePersonInfo) {
        guard let head = state.people.first(where: { $0.session == person.session })?.selections.first?.head else { return }
        surface?.goToLive(Int(head))
    }

    // MARK: - What the person decides

    func acknowledge(_ notice: LiveNotice) {
        switch notice {
        case .olderKey:
            reading.isUnderOlderKey = false
            handle.decided()
        case .textMoved: reading.hasMovedText = false
        case .changedWhileAway: reading.hasChangedWhileAway = false
        case .unconfirmed: reading.hasReadUnconfirmed = true
        default: break
        }
        sync()
    }

    // The person's own text went to a tab of its own.
    func movedText() {
        reading.hasMovedText = true
    }

    func resumeSending() {
        handle.resume()
        sync()
    }

    func joinAgain() {
        handle.joinAgain()
        sync()
    }

    var conflictingText: String? { hasLeft ? nil : handle.conflict() }

    var notice: AnyPublisher<LiveNotice?, Never> {
        $state.combineLatest($reading).map(LiveNotice.of).removeDuplicates().eraseToAnyPublisher()
    }

    // False when the person saw another text than the one that is saved now.
    func settleConflict(_ shown: String, takingSaved: Bool) -> Bool {
        guard !hasLeft else { return true }
        sync()
        guard let edits = handle.settleConflict(shown: shown, takeTheSaved: takingSaved) else { return false }
        apply([edits])
        sync()
        return true
    }

    // MARK: - The saved query

    func saves(_ text: String) {
        handle.saves(text: text)
    }

    func savedQueryChanged() {
        Task {
            do {
                try await handle.savedChanged()
            } catch {
                Self.logger.notice("Reading the saved query failed: \(error.publicLogShape, privacy: .public)")
            }
        }
    }

    // MARK: - Leaving

    // The text stays where it is, and the editor has its own history again.
    func close() {
        guard !hasLeft else { return }
        if let surface {
            tellSelections(surface)
        } else {
            settleTab()
        }
        leaveSurface()
        hasLeft = true
    }

    // What was typed last still goes out.
    func leave() async {
        close()
        do {
            try await handle.leave()
        } catch {
            Self.logger.notice("Leaving failed: \(error.publicLogShape, privacy: .public)")
        }
    }

    // MARK: - Run

    // Why a run of this range asks first, or nil. It takes no edits: what runs was read before, and has none of them.
    func runWarning(for range: NSRange) -> LiveRunWarning? {
        if reading.isUnderOlderKey || state.undecided { return .olderKey }
        let fresh = now() - Self.freshFor
        touches.removeAll { $0.at < fresh }
        return touches.contains { $0.range.location <= NSMaxRange(range) && NSMaxRange($0.range) >= range.location } ? .justChanged : nil
    }

    // MARK: - Keeping the two texts one

    func sync() {
        guard !hasLeft else { return }
        if let surface { tellSelections(surface) }
        let word = surface?.liveOpenWord
        let taken = handle.take(word: word.map {
            LiveRangeInfo(start: UInt32(clamping: $0.location), end: UInt32(clamping: NSMaxRange($0)))
        })
        if let mine = taken.mine {
            guard tab?.keepInLooseTab(mine, from: tabId) == true else {
                leaveSurface()
                hasLeft = true
                onNotKept?()
                return
            }
            handle.kept()
            movedText()
        }
        apply(taken.steps.map(\.edits))
        if taken.changedWhileAway { reading.hasChangedWhileAway = true }
        // Someone who is out of the vault can have made it.
        if taken.underOlderKey { reading.isUnderOlderKey = true }
        evenOut()
        show(taken.state)
    }

    private func evenOut() {
        guard mayDiffer, let surface else { return }
        mayDiffer = false
        if case .stopped = handle.state().phase { return }
        let (shown, shared) = (surface.liveText, handle.attach())
        guard !(shown as NSString).isEqual(to: shared) else { return }
        surface.applyLive(Self.difference(from: shown, to: shared))
    }

    private func show(_ next: LiveStateInfo) {
        guard next != state else { return }
        let (peopleChanged, phaseChanged) = (next.people != state.people, next.phase != state.phase)
        state = next
        // After the state, or a notice that is over would change once more.
        if next.phase == .together, !reading.hasJoined { reading.hasJoined = true }
        if peopleChanged { surface?.showLivePeople(next.people) }
        if peopleChanged || phaseChanged { onPresenceChange?() }
    }

    private func scheduleSync() {
        guard !isSyncScheduled, !hasLeft else { return }
        isSyncScheduled = true
        Task { @MainActor [weak self] in
            self?.isSyncScheduled = false
            self?.sync()
        }
    }

    private func tellSelections(_ surface: any LiveEditorSurface) {
        handle.selected(selections: surface.liveSelections.map {
            LiveSelectionInfo(anchor: UInt32(clamping: $0.location), head: UInt32(clamping: NSMaxRange($0)))
        })
    }

    private func apply(_ steps: [[LiveEditInfo]]) {
        let steps = steps.filter { !$0.isEmpty }
        guard !steps.isEmpty else { return }
        var shifts: [PositionShift] = []
        for edits in steps {
            let edits = edits.map { TextReplacement(range: $0.range, string: $0.string) }
            let shift = PositionShift(edits)
            shifts.append(shift)
            move(through: shift, touching: edits)
            surface?.applyLive(edits)
        }
        mayDiffer = true
        guard surface == nil else { return }
        let shared = handle.attach()
        tab?.setLiveTabText(shared, moving: shifts, of: tabId)
        tabText = shared
    }

    private func tellDifference(to text: String) {
        let edits = Self.difference(from: handle.attach(), to: LiveQueries.plain(text))
        guard !edits.isEmpty else { return }
        move(through: PositionShift(edits))
        _ = handle.edited(edits: edits.map { LiveEditInfo($0.range, $0.string) }, step: .new)
    }

    private func move(through shift: PositionShift, touching edits: [TextReplacement] = []) {
        touches = touches.map { (shift.moved($0.range), $0.at) }
        let at = now()
        for edit in edits {
            let start = shift.moved(edit.range.location, .before)
            touches.append((NSRange(location: start, length: (edit.string as NSString).length), at))
        }
        let fresh = at - Self.freshFor
        touches.removeAll { $0.at < fresh }
    }

    private static func isSame(_ left: String, _ right: String) -> Bool {
        (left as NSString).isEqual(to: right)
    }

    // One replacement, from the first character that differs to the last.
    static func difference(from old: String, to new: String) -> [TextReplacement] {
        let (old, new) = (Array(old.utf16), Array(new.utf16))
        guard old != new else { return [] }
        let shorter = min(old.count, new.count)
        var start = 0
        while start < shorter, old[start] == new[start] { start += 1 }
        if start > 0, UTF16.isLeadSurrogate(old[start - 1]) { start -= 1 }
        var end = 0
        while end < shorter - start, old[old.count - end - 1] == new[new.count - end - 1] { end += 1 }
        if end > 0, UTF16.isTrailSurrogate(old[old.count - end]) { end -= 1 }
        let inserted = Array(new[start ..< new.count - end])
        return [TextReplacement(
            range: NSRange(location: start, length: old.count - end - start),
            string: String(utf16CodeUnits: inserted, count: inserted.count)
        )]
    }
}

internal enum LiveRunWarning: Equatable {
    case justChanged
    case olderKey
}

extension LiveQuerySession: SharedTextHistory {
    var canUndo: Bool { handle.state().canUndo }
    var canRedo: Bool { handle.state().canRedo }

    func record(_ edit: TextReplacement, step: SharedEditStep) {
        move(through: PositionShift([edit]))
        _ = handle.edited(edits: [LiveEditInfo(edit.range, edit.string)], step: step.tag)
        scheduleSync()
    }

    func recordComposition(in ranges: [NSRange], step: SharedEditStep) {
        handle.accepted(
            ranges: ranges.map { LiveRangeInfo(start: UInt32(clamping: $0.location), end: UInt32(clamping: NSMaxRange($0))) },
            joined: step == .joined
        )
        scheduleSync()
    }

    func undo() -> [TextReplacement]? { applied(handle.undo()) }
    func redo() -> [TextReplacement]? { applied(handle.redo()) }

    private func applied(_ edits: [LiveEditInfo]?) -> [TextReplacement]? {
        guard let edits = edits?.map({ TextReplacement(range: $0.range, string: $0.string) }) else { return nil }
        move(through: PositionShift(edits))
        mayDiffer = true
        scheduleSync()
        return edits
    }
}

private extension SharedEditStep {
    var tag: LiveUndoStepTag {
        switch self {
        case .new: .new
        case .joined: .joined
        case .unrecorded: .unrecorded
        }
    }
}
