import Foundation
@testable import TableProUtilities
import Testing

struct SidebarSearchTests {
    @Test("A plain search admits every container and matches names")
    func plainSearch() {
        let search = SidebarSearch("sheet")
        #expect(search.qualified == nil)
        #expect(search.admits(database: "shop", schema: "attendance"))
        #expect(search.matchesName("timesheet"))
        #expect(!search.matchesName("orders"))
    }

    @Test("A plain search matches a container by its own name")
    func plainContainerName() {
        let search = SidebarSearch("attend")
        #expect(search.matchesContainer(database: "shop", schema: "attendance"))
        #expect(!search.matchesContainer(database: "shop", schema: "public"))
    }

    @Test("A qualified search admits only the container it names")
    func qualifiedAdmits() {
        let search = SidebarSearch("attendance.time")
        #expect(search.admits(database: "shop", schema: "attendance"))
        #expect(!search.admits(database: "shop", schema: "public"))
        #expect(search.nameQuery == "time")
        #expect(search.matchesName("timesheet"))
    }

    @Test("A qualified search matches its container by substring, like the plain filter")
    func qualifiedSubstring() {
        #expect(SidebarSearch("tend.sheet").admits(database: nil, schema: "attendance"))
        #expect(!SidebarSearch("atd.sheet").admits(database: nil, schema: "attendance"))
    }

    @Test("A trailing dot matches the container and every name in it")
    func trailingDot() {
        let search = SidebarSearch("attendance.")
        #expect(search.matchesContainer(database: "shop", schema: "attendance"))
        #expect(search.matchesName("anything"))
    }

    @Test("A qualified search with a name does not match the container by itself")
    func namedQueryDoesNotMatchContainer() {
        #expect(!SidebarSearch("attendance.time").matchesContainer(database: "shop", schema: "attendance"))
    }

    @Test("A database, a schema and a name need both containers to match")
    func threeParts() {
        let search = SidebarSearch("shop.attendance.time")
        #expect(search.admits(database: "shop", schema: "attendance"))
        #expect(!search.admits(database: "other", schema: "attendance"))
        #expect(!search.admits(database: nil, schema: "attendance"))
    }

    @Test("A name that holds a dot matches its own text anywhere")
    func literalDottedName() {
        let search = SidebarSearch("audit.events")
        #expect(search.matchesObject(named: "audit.events", database: "shop", schema: "public"))
        #expect(search.matchesObject(named: "events", database: "shop", schema: "audit"))
        #expect(!search.matchesObject(named: "events", database: "shop", schema: "public"))
    }

    @Test("A plain search matches objects by name alone")
    func plainObjectMatch() {
        let search = SidebarSearch("sheet")
        #expect(search.matchesObject(named: "timesheet", database: "shop", schema: "attendance"))
        #expect(!search.matchesObject(named: "orders", database: "shop", schema: "attendance"))
    }

    @Test("An object whose name misses matches by its comment")
    func commentMatch() {
        let search = SidebarSearch("客户")
        #expect(search.matchesObject(named: "t_a", comment: "客户表", database: "shop", schema: "public"))
        #expect(search.rankTier(named: "t_a", comment: "客户表", database: "shop", schema: "public") == .comment)
        #expect(!search.matchesObject(named: "t_b", comment: "订单", database: "shop", schema: "public"))
        #expect(!search.matchesObject(named: "t_c", comment: "", database: "shop", schema: "public"))
        #expect(!search.matchesObject(named: "t_d", comment: nil, database: "shop", schema: "public"))
        #expect(SidebarSearch("khach hang").matchesObject(named: "t_a", comment: "Khách hàng", database: nil, schema: nil))
    }

    @Test("A name match keeps its own tier, and the comment is not read")
    func nameMatchSkipsComment() {
        var reads = 0
        let comment = { () -> String? in
            reads += 1
            return "users of the shop"
        }
        let search = SidebarSearch("user")
        // Outside #expect, which evaluates each argument of a call it checks and so would read the comment itself.
        let tier = search.rankTier(named: "users", comment: comment(), database: nil, schema: nil)
        let matches = search.matchesObject(named: "users", comment: comment(), database: nil, schema: nil)
        #expect(tier == .prefix)
        #expect(matches)
        #expect(reads == 0)
    }

    @Test("A qualified search matches a comment inside the container it names, and the whole text anywhere")
    func qualifiedCommentMatch() {
        let search = SidebarSearch("sales.客户")
        #expect(search.matchesObject(named: "t_a", comment: "客户表", database: "shop", schema: "sales"))
        #expect(!search.matchesObject(named: "t_a", comment: "客户表", database: "shop", schema: "hr"))
        #expect(SidebarSearch("v1.2").matchesObject(named: "t_a", comment: "schema v1.2 rows", database: "shop", schema: "hr"))
    }

    @Test("Comment matches rank after every name match, each in arrival order")
    func commentMatchesRankLast() {
        let rows: [(name: String, comment: String?)] = [
            ("audit", "user actions"),
            ("audit_user", nil),
            ("member", "a user account"),
            ("user", nil),
            ("orders", "placed by a customer")
        ]
        let ranked = SidebarSearch("user").ranked(
            rows, name: { $0.name }, comment: { $0.comment }, database: nil, schema: { _ in nil }
        )
        #expect(ranked.map(\.name) == ["user", "audit_user", "audit", "member"])
    }

    @Test("On an engine with no schemas the container is the database")
    func schemaLessEngine() {
        let search = SidebarSearch("shop.orders")
        #expect(search.admits(database: "shop", schema: nil))
        #expect(!search.admits(database: "blog", schema: nil))
    }

    private struct Row {
        let name: String
        let schema: String?

        var path: String { "\(schema ?? "").\(name)" }
    }

    private static let rows = [
        Row(name: "audit_user", schema: "public"),
        Row(name: "users", schema: "public"),
        Row(name: "user", schema: "attendance"),
        Row(name: "user_log", schema: "attendance"),
        Row(name: "timesheet", schema: "attendance"),
        Row(name: "timesheet", schema: "payroll"),
        Row(name: "audit.events", schema: "public"),
        Row(name: "events", schema: "audit"),
        Row(name: "café_orders", schema: nil),
        Row(name: "orders", schema: nil)
    ]

    @Test(
        "One pass keeps the rows and order that filtering then ranking by name gave",
        arguments: ["", "  ", "user", " USER ", "log", "sheet", "cafe", "attendance.", "attendance.user",
                    "tend.sheet", "shop.attendance.time", "audit.events", "shop.", "zzz"]
    )
    func rankedMatchesFilterThenRank(query: String) {
        let search = SidebarSearch(query)
        let admitted = Self.rows.filter { search.matchesObject(named: $0.name, database: "shop", schema: $0.schema) }
        let twoPasses = SidebarNameFilter.ranked(admitted, query: search.nameQuery, name: { $0.name })
        let onePass = search.ranked(Self.rows, name: { $0.name }, database: "shop", schema: { $0.schema })
        #expect(onePass.map(\.path) == twoPasses.map(\.path))
    }

    private struct CommentedRow {
        let name: String
        let schema: String?
        let comment: String?

        var path: String { "\(schema ?? "").\(name)" }
    }

    private static let commentedRows = [
        CommentedRow(name: "users", schema: "public", comment: nil),
        CommentedRow(name: "t_a", schema: "sales", comment: "客户表"),
        CommentedRow(name: "t2", schema: "hr", comment: "schema v1.2 rows"),
        CommentedRow(name: "accounts", schema: "public", comment: "one row per user"),
        CommentedRow(name: "user_log", schema: "attendance", comment: "客户 user events"),
        CommentedRow(name: "timesheet", schema: "attendance", comment: ""),
        CommentedRow(name: "orders", schema: nil, comment: "café orders")
    ]

    @Test(
        "One pass keeps the rows filtering by name or comment gave, name matches ranked first",
        arguments: ["", "user", "客户", "sales.客户", "hr.客户", "v1.2", "cafe", "attendance.", "attendance.user", "zzz"]
    )
    func rankedWithCommentsMatchesFilter(query: String) {
        let search = SidebarSearch(query)
        let rows = Self.commentedRows
        let byName = rows.filter { search.matchesObject(named: $0.name, database: "shop", schema: $0.schema) }
        let byComment = rows.filter { row in
            !search.matchesObject(named: row.name, database: "shop", schema: row.schema)
                && search.matchesObject(named: row.name, comment: row.comment, database: "shop", schema: row.schema)
        }
        let expected = search.isEmpty ? rows : SidebarNameFilter.ranked(byName, query: search.nameQuery, name: { $0.name }) + byComment
        let onePass = search.ranked(rows, name: { $0.name }, comment: { $0.comment }, database: "shop", schema: { $0.schema })
        #expect(onePass.map(\.path) == expected.map(\.path))
    }

    @Test("Each name is read once per pass, matches included")
    func rankedReadsEachNameOnce() {
        var reads = 0
        let readName = { (row: Row) -> String in
            reads += 1
            return row.name
        }
        let matched = SidebarSearch("user").ranked(Self.rows, name: readName, database: "shop", schema: { $0.schema })
        #expect(matched.map(\.name) == ["user", "users", "user_log", "audit_user"])
        #expect(reads == Self.rows.count)
    }
}
