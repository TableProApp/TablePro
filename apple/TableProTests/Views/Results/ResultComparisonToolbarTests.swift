//
//  ResultComparisonToolbarTests.swift
//  TableProTests
//

import AppKit
@testable import TablePro
import TableProPluginKit
import TableProTestSupport
import Testing

@MainActor
struct ResultComparisonToolbarTests {
    private static func side(
        _ title: String,
        columns: [String],
        rows: [[String]],
        isTruncated: Bool = false
    ) -> ResultComparisonSide {
        ResultComparisonSide(
            title: title,
            detail: "orders (Shop)",
            columns: columns,
            rows: ContiguousArray(rows.enumerated().map { index, values in
                Row(id: .existing(index), values: ContiguousArray(values.map { PluginCellValue.text($0) }))
            }),
            isTruncated: isTruncated
        )
    }

    private static func model(
        left: ResultComparisonSide,
        rights: [ResultComparisonSide?]
    ) -> ResultComparisonModel {
        let candidates = rights.enumerated().map { index, right in
            ResultComparisonCandidate(
                id: UUID(),
                title: right?.title ?? "Closed",
                group: index == 0 ? "This Tab" : "Other Tab",
                isPinned: true,
                read: { right }
            )
        }
        return ResultComparisonModel(left: left, preferredRightId: nil) { candidates }
    }

    private static func item(_ identifier: String, in toolbar: SecondaryWindowToolbar) throws -> NSMenuToolbarItem {
        let vended = toolbar.toolbar(
            toolbar.toolbar,
            itemForItemIdentifier: NSToolbarItem.Identifier(identifier),
            willBeInsertedIntoToolbar: true
        )
        return try #require(vended as? NSMenuToolbarItem)
    }

    private static func opened(_ item: NSMenuToolbarItem) -> [NSMenuItem] {
        item.menu.delegate?.menuNeedsUpdate?(item.menu)
        // Item 0 is the pull-down's own title, which the menu never lists.
        return Array(item.menu.items.dropFirst())
    }

    private static func choose(_ title: String, in item: NSMenuToolbarItem) throws {
        let entry = try #require(opened(item).first { $0.title == title })
        #expect(entry.isEnabled)
        let target = try #require(entry.target as? ClosureMenuTarget)
        target.fire()
    }

    @Test("Each toolbar menu draws its choice, and its label names the choice for VoiceOver")
    func menusShowTheirChoice() async throws {
        let model = Self.model(
            left: Self.side("Result 2", columns: ["id", "v"], rows: [["2", "99"], ["3", "30"]]),
            rights: [Self.side("Result 1", columns: ["id", "v"], rows: [["1", "10"], ["2", "20"], ["3", "30"]])]
        )
        try await waitUntil { model.comparison != nil }
        let toolbar = ResultComparisonToolbar.make(model: model)
        let compareWith = try Self.item(ResultComparisonToolbar.compareWith, in: toolbar)
        let key = try Self.item(ResultComparisonToolbar.keyColumns, in: toolbar)
        let show = try Self.item(ResultComparisonToolbar.show, in: toolbar)

        #expect(compareWith.title == "Result 1")
        #expect(key.title == String(localized: "Whole Rows"))
        #expect(show.title == ResultComparisonFilter.difference.title)
        #expect(show.label.contains(String(localized: "Show")))
        #expect(show.label.contains(ResultComparisonFilter.difference.title))
        #expect(model.subtitle == "1 only left, 2 only right, 0 changed, 1 same")

        try Self.choose("id", in: key)
        try await waitUntil { model.comparison?.keyPairs == [0] }
        key.validate()
        #expect(key.title == "id")
        #expect(model.subtitle == "0 only left, 1 only right, 1 changed, 1 same")
        #expect(Self.opened(key).first { $0.title == "id" }?.state == .on)

        try Self.choose(String(localized: "Match Whole Rows"), in: key)
        #expect(model.keyPairs.isEmpty)

        try Self.choose(ResultComparisonFilter.all.title, in: show)
        #expect(model.filter == .all)
    }

    @Test("Compare With lists every open result under its tab, and picking one compares with it")
    func compareWithPicksAnotherResult() async throws {
        let model = Self.model(
            left: Self.side("Result 3", columns: ["id"], rows: [["1"]]),
            rights: [
                Self.side("Result 1", columns: ["id"], rows: [["1"]]),
                Self.side("Result 2", columns: ["id"], rows: [["2"]])
            ]
        )
        let toolbar = ResultComparisonToolbar.make(model: model)
        let compareWith = try Self.item(ResultComparisonToolbar.compareWith, in: toolbar)
        #expect(Self.opened(compareWith).map(\.title) == ["This Tab", "Result 1", "Other Tab", "Result 2"])

        try Self.choose("Result 2", in: compareWith)

        compareWith.validate()
        #expect(compareWith.title == "Result 2")
        #expect(model.right?.title == "Result 2")
        try await waitUntil { model.comparison?.count(of: .onlyLeft) == 1 }
    }

    @Test("With nothing to compare with, the menus that need it are dimmed")
    func dimmedWithoutAResult() throws {
        let model = Self.model(left: Self.side("Result 1", columns: ["id"], rows: [["1"]]), rights: [])
        let toolbar = ResultComparisonToolbar.make(model: model)
        for identifier in [ResultComparisonToolbar.compareWith, ResultComparisonToolbar.keyColumns] {
            let item = try Self.item(identifier, in: toolbar)
            item.validate()
            #expect(!item.isEnabled)
        }
    }

    @Test("A long choice is cut in the middle, so the other menus keep their place")
    func longChoiceIsShortened() {
        #expect(ChoiceMenuToolbarItem.shortened("Result 1") == "Result 1")
        let short = ChoiceMenuToolbarItem.shortened(String(repeating: "a", count: 40) + "z")
        #expect(short.count == 28)
        #expect(short.contains("\u{2026}"))
        #expect(short.hasSuffix("z"))
    }

    @Test("A cut-off result and columns only one side has are notes, one line for each side")
    func notices() async throws {
        let model = Self.model(
            left: Self.side("Result 2", columns: ["id", "a"], rows: [["1", "x"]], isTruncated: true),
            rights: [Self.side("Result 1", columns: ["id", "b"], rows: [["1", "y"]])]
        )
        #expect(model.notices.count == 2)
        let columns = try #require(model.notices.last)
        #expect(columns.detail.components(separatedBy: "\n").count == 2)

        let plain = Self.model(
            left: Self.side("Result 2", columns: ["id"], rows: [["1"]]),
            rights: [Self.side("Result 1", columns: ["id"], rows: [["1"]])]
        )
        #expect(plain.notices.isEmpty)
    }

    @Test("A closed result and one with no shared column offer the other open results")
    func deadEndsOfferAnotherResult() {
        let closed = Self.model(
            left: Self.side("Result 3", columns: ["id"], rows: [["1"]]),
            rights: [nil, Self.side("Result 2", columns: ["id"], rows: [["1"]])]
        )
        #expect(closed.otherCandidates.map(\.title) == ["Result 2"])

        let alone = Self.model(
            left: Self.side("Result 2", columns: ["a"], rows: [["1"]]),
            rights: [Self.side("Result 1", columns: ["b"], rows: [["1"]])]
        )
        #expect(alone.otherCandidates.isEmpty)
        for reason in [ResultComparisonIdleReason.rightClosed, .noCommonColumns] {
            #expect(ResultComparisonIdleState(reason, offersOthers: true)
                != ResultComparisonIdleState(reason, offersOthers: false))
        }
    }
}
