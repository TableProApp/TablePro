//
//  ObjectInspectorTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

@MainActor
struct ObjectInspectorTests {
    private static let scope = DatabaseScope(connectionId: UUID(), database: "shop", schema: "public")
    private static let viewTarget = DatabaseObjectTarget(name: "order_totals", type: .view, schema: "public", scope: scope)

    private func values(_ facts: [ObjectInspectorFact]) -> [String: String] {
        Dictionary(facts.map { ($0.label, $0.value) }, uniquingKeysWith: { first, _ in first })
    }

    @Test("A function is named with its arguments, then the driver's facts follow in the driver's order")
    func functionFacts() {
        let ref = DatabaseObjectRef(
            kind: .function,
            name: "order_discount",
            database: "shop",
            schema: "public",
            argumentSignature: "(p_order_id integer, p_percent numeric)",
            attributes: [
                ObjectAttribute(label: "Owner", value: "shop_owner"),
                ObjectAttribute(label: "Volatility", value: "STABLE"),
                ObjectAttribute(label: "Schema", value: "ignored, already said"),
            ]
        )
        let facts = ObjectInspectorFacts.facts(for: ref, attributes: ref.attributes)
        #expect(facts.first?.value == "order_discount(p_order_id integer, p_percent numeric)")
        #expect(facts.map(\.label) == [
            String(localized: "Name"), String(localized: "Kind"), String(localized: "Schema"),
            String(localized: "Database"), "Owner", "Volatility",
        ])
        #expect(values(facts)[String(localized: "Schema")] == "public")
        #expect(ObjectInspectorFacts.commentType(of: ref) == nil)
    }

    @Test("A trigger names its table; a view and a materialized view carry their comment here")
    func triggerAndViewFacts() {
        let trigger = DatabaseObjectRef(kind: .trigger, name: "orders_audit", database: "shop", schema: "public", table: "orders")
        #expect(values(ObjectInspectorFacts.facts(for: trigger, attributes: []))[String(localized: "Table")] == "orders")
        #expect(ObjectInspectorFacts.commentType(of: trigger) == nil)

        let view = DatabaseObjectRef(kind: .view, name: "order_totals", database: "shop", schema: "public")
        #expect(ObjectInspectorFacts.commentType(of: view) == .view)
        let matview = DatabaseObjectRef(kind: .materializedView, name: "monthly_revenue", database: "shop", schema: "public")
        #expect(ObjectInspectorFacts.commentType(of: matview) == .materializedView)
        #expect(values(ObjectInspectorFacts.facts(for: matview, attributes: []))[String(localized: "Kind")]
            == DatabaseObjectKind.materializedView.displayName)
    }

    @Test("A diagram's table shows its name, kind, place and column count")
    func diagramTableFacts() {
        let node = ERTableNode(
            id: UUID(),
            tableName: "orders",
            columns: [
                ERColumnDisplay(id: "id", name: "id", dataType: "integer", isPrimaryKey: true, isForeignKey: false, isNullable: false),
                ERColumnDisplay(id: "total", name: "total", dataType: "numeric", isPrimaryKey: false, isForeignKey: false, isNullable: true),
            ],
            displayColumns: []
        )
        let facts = values(ObjectInspectorFacts.facts(forTable: node, schema: "public", database: "shop"))
        #expect(facts[String(localized: "Name")] == "orders")
        #expect(facts[String(localized: "Columns")] == 2.formatted(.number))
    }

    @Test("Typing in the comment stages it against the server's comment; going back unstages it")
    func commentStages() async {
        var staged: String?? = .none
        var stagedDrafts: [ObjectCommentDraft] = []
        let model = ObjectInspectorModel(
            ref: DatabaseObjectRef(kind: .view, name: "order_totals", database: "shop", schema: "public"),
            commentTarget: Self.viewTarget,
            readComment: { _ in "Totals per order" },
            stagedComment: { _ in staged },
            stage: { draft, _ in
                stagedDrafts.append(draft)
                staged = draft.matchesServer ? .none : .some(draft.commentToSave)
            },
            isReadOnly: { false }
        )
        #expect(model.commentState == .loading)
        await model.loadComment()
        #expect(model.commentState == .loaded)
        #expect(model.commentText == "Totals per order")

        model.setCommentText("Order totals, refreshed nightly")
        #expect(stagedDrafts.last?.commentToSave == "Order totals, refreshed nightly")
        #expect(stagedDrafts.last?.matchesServer == false)

        model.setCommentText("Totals per order")
        #expect(stagedDrafts.last?.matchesServer == true)
        #expect(staged == .none)
    }

    @Test("A comment staged before the inspector opened is what it shows")
    func showsStagedComment() async {
        let model = ObjectInspectorModel(
            ref: DatabaseObjectRef(kind: .view, name: "order_totals", database: "shop", schema: "public"),
            commentTarget: Self.viewTarget,
            readComment: { _ in "Totals per order" },
            stagedComment: { _ in .some(nil) },
            stage: { _, _ in },
            isReadOnly: { false }
        )
        await model.loadComment()
        #expect(model.commentText == "")
    }

    @Test("Read-only Safe Mode keeps the comment from staging")
    func readOnlyBlocksStaging() async {
        var stageCount = 0
        let model = ObjectInspectorModel(
            ref: DatabaseObjectRef(kind: .view, name: "order_totals", database: "shop", schema: "public"),
            commentTarget: Self.viewTarget,
            readComment: { _ in nil },
            stagedComment: { _ in .none },
            stage: { _, _ in stageCount += 1 },
            isReadOnly: { true }
        )
        await model.loadComment()
        #expect(!model.canEditComment)
        model.setCommentText("new")
        #expect(stageCount == 0)
    }

    @Test("Edit Comment's focus waits for the comment to load, then is spent once")
    func focusRequestWaitsForLoad() async {
        let model = ObjectInspectorModel(
            ref: DatabaseObjectRef(kind: .view, name: "order_totals", database: "shop", schema: "public"),
            commentTarget: Self.viewTarget,
            readComment: { _ in "x" },
            stagedComment: { _ in .none },
            stage: { _, _ in },
            isReadOnly: { false }
        )
        model.requestCommentFocus()
        #expect(!model.takeFocusRequest())
        await model.loadComment()
        #expect(model.takeFocusRequest())
        #expect(!model.takeFocusRequest())
    }

    @Test("Edit Comment's request matches only the object it opened")
    func commentFocusRequestMatches() {
        let request = CommentFocusRequest(target: Self.viewTarget)
        #expect(request.matches(name: "order_totals", schema: "public", database: "shop"))
        #expect(!request.matches(name: "order_totals", schema: "public", database: "archive"))
        #expect(!request.matches(name: "order_totals", schema: "reporting", database: "shop"))
        #expect(!request.matches(name: "orders", schema: "public", database: "shop"))
    }
}
