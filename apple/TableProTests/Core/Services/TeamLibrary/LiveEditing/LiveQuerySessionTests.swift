//
//  LiveQuerySessionTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProFFI
import TableProTestSupport
import TableProTextEngine
import Testing

@MainActor
private final class Surface: LiveEditorSurface {
    var liveText: String
    var liveSelections: [NSRange] = [NSRange(location: 0, length: 0)]
    var liveOpenWord: NSRange?
    private(set) var history: (any SharedTextHistory)?
    private(set) var people: [LivePersonInfo] = []
    private(set) var wentTo: [Int] = []

    init(_ text: String) {
        liveText = text
    }

    // As the editor does, it drops what doesn't fit.
    func applyLive(_ edits: [TextReplacement]) {
        guard edits.allSatisfy({ NSMaxRange($0.range) <= (liveText as NSString).length }) else { return }
        liveText = FakeLiveQuery.applying(edits.map { LiveEditInfo($0.range, $0.string) }, to: liveText)
    }

    func setLiveHistory(_ history: (any SharedTextHistory)?) { self.history = history }
    func showLivePeople(_ people: [LivePersonInfo]) { self.people = people }
    func goToLive(_ offset: Int) { wentTo.append(offset) }

    func type(_ text: String, at location: Int, deleting length: Int = 0) {
        let edit = TextReplacement(range: NSRange(location: location, length: length), string: text)
        history?.record(edit, step: .new)
        applyLive([edit])
    }
}

@MainActor
private final class Tab: LiveTabOwner {
    var text: String?
    private(set) var moves = 0
    private(set) var loose: [String] = []
    private let makesTabs: Bool

    init(_ text: String, makesTabs: Bool = true) {
        self.text = text
        self.makesTabs = makesTabs
    }

    func liveTabText(_ tabId: UUID) -> String? { text }
    func flushLiveTab(_ tabId: UUID) {}

    func setLiveTabText(_ text: String, moving shifts: [PositionShift], of tabId: UUID) {
        self.text = text
        moves += shifts.count
    }

    func keepInLooseTab(_ text: String, from tabId: UUID) -> Bool {
        if makesTabs { loose.append(text) }
        return makesTabs
    }
}

@MainActor
struct LiveQuerySessionTests {
    private func session(_ query: FakeLiveQuery, _ tab: Tab, now: @escaping @MainActor () -> ContinuousClock.Instant = { .now }) -> LiveQuerySession {
        LiveQuerySession(tabId: UUID(), vaultID: "v", handle: query, tab: tab, now: now)
    }

    private func edit(_ at: Int, _ delete: Int, _ text: String) -> LiveEditInfo {
        LiveEditInfo(NSRange(location: at, length: delete), text)
    }

    // MARK: - One text

    @Test("The text of the others replaces the tab's when it first shows, and nothing is sent for it")
    func firstShow() {
        let (query, tab, surface) = (FakeLiveQuery("select 2"), Tab("select 1"), Surface("select 1"))
        session(query, tab).show(in: surface)
        #expect(surface.liveText == "select 2")
        #expect(query.told.isEmpty)
    }

    @Test("Typing goes to the core before the text changes, and what others type lands in the editor")
    func bothWays() {
        let (query, tab, surface) = (FakeLiveQuery("select 1"), Tab("select 1"), Surface("select 1"))
        let live = session(query, tab)
        live.show(in: surface)
        surface.type(", 2", at: 8)
        #expect(query.text == "select 1, 2")
        query.receive([edit(0, 6, "SELECT")])
        live.sync()
        #expect(surface.liveText == "SELECT 1, 2")
        #expect(query.text == surface.liveText)
    }

    @Test("The word open in an input method goes with each take, so nothing lands in it")
    func openWord() {
        let (query, tab, surface) = (FakeLiveQuery("select "), Tab("select "), Surface("select "))
        let live = session(query, tab)
        live.show(in: surface)
        surface.liveOpenWord = NSRange(location: 7, length: 2)
        live.sync()
        #expect(query.words.last == LiveRangeInfo(start: 7, end: 9))
    }

    @Test("The word an input method leaves goes to the core as its two ends")
    func acceptedWord() {
        let (query, tab, surface) = (FakeLiveQuery("select mã"), Tab("select mã"), Surface("select mã"))
        let live = session(query, tab)
        live.show(in: surface)
        surface.history?.recordComposition(in: [NSRange(location: 7, length: 2)], step: .new)
        #expect(query.accepted == [LiveRangeInfo(start: 7, end: 9)])
    }

    @Test("An edit the editor had no room for doesn't leave the two texts apart")
    func evensOut() {
        let (query, tab, surface) = (FakeLiveQuery("select 1, 2"), Tab("select 1, 2"), Surface("select 1, 2"))
        let live = session(query, tab)
        live.show(in: surface)
        surface.liveText = "select 1"
        query.receive([edit(10, 1, "3")])
        live.sync()
        #expect(surface.liveText == "select 1, 3")
    }

    @Test("Two texts of the same length are evened out too")
    func evensOutTheSameLength() {
        let (query, tab, surface) = (FakeLiveQuery("select 1, 2"), Tab("select 1, 2"), Surface("select 1, 2"))
        let live = session(query, tab)
        live.show(in: surface)
        surface.liveText = "select 1, 9"
        query.receive([edit(0, 6, "SELECT")])
        live.sync()
        #expect(surface.liveText == "SELECT 1, 2")
    }

    @Test("A document with Windows line ends comes in with the shared text's")
    func replacedWithReturns() {
        let (query, tab, surface) = (FakeLiveQuery("a\nb"), Tab("a\nb"), Surface("a\nb"))
        let live = session(query, tab)
        live.show(in: surface)
        surface.liveText = "a\r\nb\r\nc"
        live.documentReplaced()
        live.sync()
        #expect(query.text == "a\nb\nc")
        #expect((surface.liveText as NSString).isEqual(to: "a\nb\nc"))
    }

    @Test("A document replaced past the history goes out as the one piece that changed")
    func replaced() {
        let (query, tab, surface) = (FakeLiveQuery("select a from t"), Tab("select a from t"), Surface("select a from t"))
        let live = session(query, tab)
        live.show(in: surface)
        surface.liveText = "select b from t"
        live.documentReplaced()
        #expect(query.told.map(\.edits) == [[edit(7, 1, "b")]])
    }

    @Test("Behind another tab, the tab's own text follows the others")
    func hidden() {
        let (query, tab, surface) = (FakeLiveQuery("select 1"), Tab("select 1"), Surface("select 1"))
        let live = session(query, tab)
        live.show(in: surface)
        live.hide()
        #expect(surface.history == nil)
        query.receive([edit(8, 0, " -- x")])
        live.sync()
        #expect(tab.text == "select 1 -- x")
        #expect(tab.moves == 1)
        #expect(surface.liveText == "select 1")

        let again = Surface("select 1 -- x")
        live.show(in: again)
        #expect(query.told.isEmpty)
        #expect(again.liveText == "select 1 -- x")
    }

    @Test("Keys a large tab had not taken yet survive a switch away and back, and delete nothing for the others")
    func lateKeys() async throws {
        let (query, tab, surface) = (FakeLiveQuery("select 1"), Tab("select 1"), Surface("select 1"))
        let live = session(query, tab)
        live.show(in: surface)
        surface.type("0", at: 8)
        live.hide()
        let again = Surface("select 1")
        live.show(in: again)
        #expect(query.text == "select 10")
        #expect(again.liveText == "select 10")

        live.hide()
        try await waitUntil { tab.text == "select 10" }
    }

    @Test("Text somebody changed in the tab while it was hidden goes out on the next show")
    func changedWhileHidden() async throws {
        let (query, tab, surface) = (FakeLiveQuery("select 1"), Tab("select 1"), Surface("select 1"))
        let live = session(query, tab)
        live.show(in: surface)
        live.hide()
        live.show(in: Surface("select 1;"))
        #expect(query.text == "select 1;")
    }

    @Test("A difference never cuts a character in two", arguments: [
        ("a😀b", "a😁b"), ("😀", "😀😀"), ("", "x"), ("abcabc", "abc"), ("same", "same"), ("aXa", "aa")
    ])
    func difference(old: String, new: String) {
        let edits = LiveQuerySession.difference(from: old, to: new)
        #expect(FakeLiveQuery.applying(edits.map { LiveEditInfo($0.range, $0.string) }, to: old) == new)
        for edit in edits {
            #expect(edit.string == String(utf16CodeUnits: Array(edit.string.utf16), count: edit.string.utf16.count))
            #expect(!edit.string.unicodeScalars.contains("\u{FFFD}"))
        }
    }

    // MARK: - What the person is told

    @Test("Text the others don't have goes to a tab of its own before anything else goes out")
    func mine() {
        let (query, tab, surface) = (FakeLiveQuery("select 1"), Tab("select 1"), Surface("select 1"))
        let live = session(query, tab)
        query.give(mine: "select mine")
        live.show(in: surface)
        #expect(tab.loose == ["select mine"])
        #expect(query.calls == ["kept"])
        #expect(LiveNotice.of(live.state, live.reading) == .textMoved)
    }

    @Test("Text that gets no tab stays in the core and in the editor, and the session ends")
    func notKept() async throws {
        let (query, tab) = (FakeLiveQuery("select 1"), Tab("select 1", makesTabs: false))
        let (live, surface) = (session(query, tab), Surface("select 1"))
        var ended = 0
        live.onNotKept = { ended += 1 }
        live.show(in: surface)
        query.give(mine: "select 1")
        query.receive([edit(0, 8, "select theirs")])
        live.sync()
        live.sync()
        #expect(ended == 1)
        #expect(surface.liveText == "select 1")
        #expect(surface.history == nil)
        await live.leave()
        #expect(query.calls == ["leave"])
        #expect(tab.text == "select 1")
    }

    @Test("What was written under an older key asks until the person keeps it")
    func olderKey() {
        let (query, tab, surface) = (FakeLiveQuery("select 1"), Tab("select 1"), Surface("select 1"))
        let live = session(query, tab)
        live.show(in: surface)
        query.receive([edit(0, 0, "x")], older: true)
        live.sync()
        live.sync()
        #expect(live.runWarning(for: NSRange(location: 4, length: 2)) == .olderKey)
        #expect(LiveNotice.of(live.state, live.reading) == .olderKey)
        live.acknowledge(.olderKey)
        #expect(query.calls.contains("decided"))
        #expect(LiveNotice.of(live.state, live.reading) == nil)
    }

    @Test("Run asks for three seconds after somebody changed what runs, and only then")
    func freshChange() {
        var now = ContinuousClock.now
        let text = "select 1;\nselect 2;"
        let (query, tab, surface) = (FakeLiveQuery(text), Tab(text), Surface(text))
        let live = session(query, tab) { now }
        live.show(in: surface)
        query.receive([edit(17, 1, "3")])
        live.sync()
        let (first, second) = (NSRange(location: 0, length: 9), NSRange(location: 10, length: 9))
        #expect(live.runWarning(for: first) == nil)
        #expect(live.runWarning(for: second) == .justChanged)
        surface.type("-- a\n", at: 0)
        #expect(live.runWarning(for: NSRange(location: 15, length: 9)) == .justChanged)
        now = now.advanced(by: .seconds(4))
        #expect(live.runWarning(for: NSRange(location: 15, length: 9)) == nil)
    }

    @Test("A change that comes after Run read the text is not taken, and one before it asks")
    func changeOnTheWay() {
        let (query, tab, surface) = (FakeLiveQuery("delete from a where 1=0"), Tab(""), Surface("delete from a where 1=0"))
        let live = session(query, tab)
        live.show(in: surface)
        query.receive([edit(20, 3, "1=1")])
        #expect(live.runWarning(for: NSRange(location: 0, length: 23)) == nil)
        #expect(surface.liveText == "delete from a where 1=0")
        live.sync()
        #expect(live.runWarning(for: NSRange(location: 0, length: 23)) == .justChanged)
        #expect(surface.liveText == "delete from a where 1=1")
    }

    @Test("Taking the saved text changes the editor, keeping the shared one doesn't")
    func conflict() {
        let (query, tab, surface) = (FakeLiveQuery("select 1"), Tab("select 1"), Surface("select 1"))
        let live = session(query, tab)
        live.show(in: surface)
        query.give(conflict: "select saved")
        #expect(live.conflictingText == "select saved")
        #expect(live.settleConflict("select saved", takingSaved: false))
        #expect(surface.liveText == "select 1")
        query.give(conflict: "select saved")
        #expect(live.settleConflict("select saved", takingSaved: true))
        #expect(surface.liveText == "select saved")
    }

    @Test("An answer about one saved text settles no other")
    func staleConflict() {
        let (query, tab, surface) = (FakeLiveQuery("select 1"), Tab("select 1"), Surface("select 1"))
        let live = session(query, tab)
        live.show(in: surface)
        query.give(conflict: "select newer")
        #expect(!live.settleConflict("select saved", takingSaved: true))
        #expect(surface.liveText == "select 1")
        #expect(live.conflictingText == "select newer")
    }

    @Test("Undo is the person's own last change, as the core has it")
    func undo() throws {
        let (query, tab, surface) = (FakeLiveQuery("select 12"), Tab("select 12"), Surface("select 12"))
        let live = session(query, tab)
        live.show(in: surface)
        query.give(undo: [edit(8, 1, "")])
        let edits = try #require(surface.history?.undo())
        surface.applyLive(edits)
        #expect(surface.liveText == "select 1")
        #expect(query.text == "select 1")
        #expect(surface.history?.undo() == nil)
    }

    // MARK: - Leaving

    @Test("Leaving keeps the text, gives the editor its history back and takes nothing more")
    func leaving() async {
        let (query, tab, surface) = (FakeLiveQuery("select 1"), Tab("select 1"), Surface("select 1"))
        let live = session(query, tab)
        query.put(FakeLiveEditing.state(people: [FakeLiveEditing.person("ana")]))
        live.show(in: surface)
        #expect(surface.people.map(\.account) == ["ana"])
        await live.leave()
        #expect(query.calls == ["leave"])
        #expect(surface.history == nil)
        #expect(surface.people.isEmpty)
        query.receive([edit(0, 0, "x")])
        live.sync()
        #expect(surface.liveText == "select 1")
    }

    @Test("Go to Cursor goes where the person is now")
    func goTo() {
        let (query, tab, surface) = (FakeLiveQuery("select 1"), Tab("select 1"), Surface("select 1"))
        let live = session(query, tab)
        query.put(FakeLiveEditing.state(people: [FakeLiveEditing.person("ana", at: 5)]))
        live.show(in: surface)
        live.goTo(FakeLiveEditing.person("ana", at: 1))
        live.goTo(FakeLiveEditing.person("bo", session: "s2", at: 1))
        #expect(surface.wentTo == [5])
    }

    // MARK: - Notices

    @Test("One notice at a time, and the one that stops the person comes first")
    func order() {
        var reading = LiveReading(isUnderOlderKey: true, hasMovedText: true, hasChangedWhileAway: true)
        #expect(LiveNotice.of(FakeLiveEditing.state(conflict: true), reading) == .conflict)
        #expect(LiveNotice.of(FakeLiveEditing.state(), reading) == .olderKey)
        reading.isUnderOlderKey = false
        #expect(LiveNotice.of(FakeLiveEditing.state(), reading) == .textMoved)
        reading = LiveReading(hasReadUnconfirmed: true)
        #expect(LiveNotice.of(FakeLiveEditing.state(unconfirmed: true), reading) == nil)
        #expect(LiveNotice.of(FakeLiveEditing.state(unconfirmed: true), LiveReading()) == .unconfirmed)
        // One that won't come back by itself is the hub's to end.
        #expect(LiveNotice.of(FakeLiveEditing.state(.stopped(code: "sync.live.split", canJoinAgain: false)), reading) == nil)
        for hasJoined in [false, true] {
            reading.hasJoined = hasJoined
            #expect(LiveNotice.of(FakeLiveEditing.state(.stopped(code: "sync.live.behind", canJoinAgain: true)), reading)
                == .stopped(LiveEditingEnd(code: "sync.live.behind", hadJoined: hasJoined)))
        }
    }
}
