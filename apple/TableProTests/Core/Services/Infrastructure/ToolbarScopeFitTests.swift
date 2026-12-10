//
//  ToolbarScopeFitTests.swift
//  TableProTests
//

import CoreGraphics
@testable import TablePro
import Testing

struct ToolbarScopeFitTests {
    typealias Shown = ToolbarScopeFit.Shown

    // 300 pt laid out naturally: the database gives up 36 pt to its floor and the schema 26, and the schema with its
    // chevron takes 110 pt with their spacing.
    private static let both = ToolbarScopeFit(natural: 300, spacing: 6, floor: 64, database: 100, schema: 90, separator: 8)

    private static let narrowingCases: [(CGFloat, Shown)] = [
        (300, Shown(database: true, schema: true)),
        (238, Shown(database: true, schema: true)),
        (237, Shown(database: true, schema: false)),
        (154, Shown(database: true, schema: false)),
        (153, Shown(database: false, schema: false)),
    ]

    @Test("Narrowing, the names shrink to their floor, then the schema leaves, then the database", arguments: narrowingCases)
    func narrowing(width: CGFloat, expected: Shown) {
        #expect(Self.both.shown(at: width) == expected)
    }

    @Test("A name already shorter than the floor has nothing to give up")
    func shortNamesLeaveAtTheirNaturalWidth() {
        let fit = ToolbarScopeFit(natural: 200, spacing: 6, floor: 64, database: 40, schema: 50, separator: 8)
        #expect(fit.shown(at: 200) == Shown(database: true, schema: true))
        #expect(fit.shown(at: 199) == Shown(database: true, schema: false))
    }

    @Test("An engine that switches only the schema drops it at its floor")
    func schemaOnly() {
        let fit = ToolbarScopeFit(natural: 200, spacing: 6, floor: 64, database: nil, schema: 90, separator: nil)
        #expect(fit.shown(at: 174) == Shown(database: false, schema: true))
        #expect(fit.shown(at: 173) == Shown(database: false, schema: false))
    }

    @Test("With no scope to name nothing shows at any width")
    func noScopes() {
        let fit = ToolbarScopeFit(natural: 113, spacing: 6, floor: 64, database: nil, schema: nil, separator: nil)
        #expect(fit.shown(at: 1_000) == Shown(database: false, schema: false))
        #expect(ToolbarScopeFit.empty.shown(at: 1_000) == Shown(database: false, schema: false))
    }
}
