//
//  ERDiagramAccessibilityTests.swift
//  TableProTests
//
//  The diagram used to publish one image element for the whole schema, so VoiceOver announced a
//  count and stopped. These pin the per-table tree and the frames it reports, which are the part
//  that silently goes wrong: a frame written in the wrong space lands the cursor on another table.
//

import AppKit
@testable import TablePro
import Testing

@MainActor
struct ERDiagramAccessibilityTests {
    private func column(_ name: String, primaryKey: Bool = false, foreignKey: Bool = false) -> ERColumnDisplay {
        ERColumnDisplay(
            id: "c.\(name)",
            name: name,
            dataType: "integer",
            isPrimaryKey: primaryKey,
            isForeignKey: foreignKey,
            isNullable: !primaryKey
        )
    }

    private func node(_ name: String, columns: [ERColumnDisplay]) -> ERTableNode {
        ERTableNode(id: UUID(), tableName: name, columns: columns, displayColumns: columns, clusterId: nil)
    }

    private func makeScene() -> ERDiagramScene {
        let employees = node("employees", columns: [column("id", primaryKey: true), column("company_id", foreignKey: true)])
        let organization = node("organization", columns: [column("id", primaryKey: true)])
        let edge = EREdge(
            id: UUID(),
            fkName: "fk_company",
            fromTable: "employees",
            toTable: "organization",
            columns: [ERColumnPair(from: "company_id", to: "id")],
            cardinality: .zeroOrManyToOne
        )
        return ERDiagramScene(
            nodes: [employees, organization],
            edges: [edge],
            nodeRects: [
                employees.id: CGRect(x: 40, y: 40, width: ERDiagramLayout.nodeWidth, height: 80),
                organization.id: CGRect(x: 400, y: 300, width: ERDiagramLayout.nodeWidth, height: 60)
            ],
            nodeIndex: ["employees": employees.id, "organization": organization.id],
            clusterColors: [:],
            selectedNodeIds: [],
            size: CGSize(width: 800, height: 600)
        )
    }

    private func makeView(_ scene: ERDiagramScene, magnification: CGFloat = 1.0) -> (ERDiagramSceneView, NSScrollView) {
        let scrollView = NSScrollView(frame: CGRect(x: 0, y: 0, width: 400, height: 300))
        scrollView.allowsMagnification = true
        scrollView.minMagnification = DiagramZoom.minimum
        scrollView.maxMagnification = DiagramZoom.maximum

        let view = ERDiagramSceneView(frame: CGRect(origin: .zero, size: scene.size))
        view.scene = scene
        scrollView.documentView = view

        let window = NSWindow(
            contentRect: CGRect(x: 120, y: 100, width: 400, height: 300),
            styleMask: [.titled],
            backing: .buffered,
            defer: false
        )
        window.contentView?.addSubview(scrollView)
        scrollView.magnification = magnification
        window.layoutIfNeeded()
        return (view, scrollView)
    }

    @Test("The canvas publishes one element per table instead of a single image")
    func publishesOneElementPerTable() {
        let scene = makeScene()
        let (view, _) = makeView(scene)

        #expect(view.isAccessibilityElement())
        #expect(view.accessibilityRole() == .layoutArea)
        #expect(view.accessibilityLabel() == "2 tables and 1 relationship")

        let children = view.accessibilityChildren() as? [ERDiagramNodeElement] ?? []
        #expect(children.count == 2)
        #expect(Set(children.compactMap { $0.accessibilityLabel() }) == ["employees", "organization"])
        #expect(children.allSatisfy { $0.accessibilityRole() == .layoutItem })
    }

    @Test("A table reads its column count and what it is joined to")
    func tableCarriesItsSummary() {
        let scene = makeScene()
        let (view, _) = makeView(scene)
        let children = view.accessibilityChildren() as? [ERDiagramNodeElement] ?? []
        let employees = children.first { $0.accessibilityLabel() == "employees" }
        let organization = children.first { $0.accessibilityLabel() == "organization" }

        #expect(employees?.accessibilityValue() as? String == "2 columns")
        #expect(employees?.accessibilityHelp() == "references organization")
        #expect(organization?.accessibilityHelp() == "referenced by employees")
    }

    @Test("A table's columns are reachable, with their type and key role")
    func columnsAreReachable() {
        let scene = makeScene()
        let (view, _) = makeView(scene)
        let children = view.accessibilityChildren() as? [ERDiagramNodeElement] ?? []
        guard let employees = children.first(where: { $0.accessibilityLabel() == "employees" }) else {
            Issue.record("no employees element")
            return
        }

        let columns = employees.accessibilityChildren() as? [ERDiagramColumnElement] ?? []
        #expect(columns.count == 2)
        #expect(columns.first?.accessibilityLabel() == "id")
        #expect(columns.first?.accessibilityValue() as? String == "integer, primary key, required")
        #expect(columns.last?.accessibilityValue() as? String == "integer, foreign key, references organization.id, optional")
    }

    @Test("Counts of one read in the singular")
    func singleCountsReadSingular() {
        let only = node("organization", columns: [column("id", primaryKey: true)])
        let scene = ERDiagramScene(
            nodes: [only],
            edges: [],
            nodeRects: [only.id: CGRect(x: 40, y: 40, width: ERDiagramLayout.nodeWidth, height: 60)],
            nodeIndex: ["organization": only.id]
        )
        let (view, _) = makeView(scene)
        let children = view.accessibilityChildren() as? [ERDiagramNodeElement] ?? []

        #expect(view.accessibilityLabel() == "1 table and 0 relationships")
        #expect(children.first?.accessibilityValue() as? String == "1 column")
    }

    @Test("A composite key counts as one relationship, and each of its columns names its target")
    func compositeKeyIsOneRelationship() {
        let lines = node("order_lines", columns: [column("order_id", primaryKey: true), column("line_no", primaryKey: true)])
        let shipments = node("shipments", columns: [column("order_id", foreignKey: true), column("line_no", foreignKey: true)])
        let edge = EREdge(
            id: UUID(),
            fkName: "fk_shipments_line",
            fromTable: "shipments",
            toTable: "order_lines",
            columns: [ERColumnPair(from: "order_id", to: "order_id"), ERColumnPair(from: "line_no", to: "line_no")],
            cardinality: .manyToOne
        )
        let scene = ERDiagramScene(
            nodes: [lines, shipments],
            edges: [edge],
            nodeRects: [
                lines.id: CGRect(x: 40, y: 40, width: ERDiagramLayout.nodeWidth, height: 80),
                shipments.id: CGRect(x: 400, y: 40, width: ERDiagramLayout.nodeWidth, height: 80)
            ],
            nodeIndex: ["order_lines": lines.id, "shipments": shipments.id]
        )
        let (view, _) = makeView(scene)
        let children = view.accessibilityChildren() as? [ERDiagramNodeElement] ?? []
        let columns = children.first { $0.accessibilityLabel() == "shipments" }?.accessibilityChildren() as? [ERDiagramColumnElement] ?? []

        #expect(view.accessibilityLabel() == "2 tables and 1 relationship")
        #expect(columns.map { $0.accessibilityValue() as? String } == [
            "integer, foreign key, references order_lines.order_id, optional",
            "integer, foreign key, references order_lines.line_no, optional"
        ])
    }

    /// The frame is the part that fails silently. `accessibilityFrameInParentSpace` honours neither
    /// the flip nor the magnification, so an element written that way is announced over a
    /// different table at any zoom but 100%.
    @Test("Every element reports the rectangle it is actually drawn in", arguments: [1.0, 0.41, 2.0] as [CGFloat])
    func framesTrackMagnification(magnification: CGFloat) {
        let scene = makeScene()
        let (view, _) = makeView(scene, magnification: magnification)
        let children = view.accessibilityChildren() as? [ERDiagramNodeElement] ?? []

        for element in children {
            guard let name = element.accessibilityLabel(),
                  let node = scene.nodes.first(where: { $0.tableName == name }),
                  let rect = scene.nodeRects[node.id] else {
                Issue.record("unmatched element")
                continue
            }
            let expected = NSAccessibility.screenRect(fromView: view, rect: rect)
            let reported = element.accessibilityFrame()

            #expect(abs(reported.origin.x - expected.origin.x) < 0.01)
            #expect(abs(reported.origin.y - expected.origin.y) < 0.01)
            #expect(abs(reported.width - expected.width) < 0.01)
            #expect(abs(reported.height - expected.height) < 0.01)
        }
    }

    @Test("A column element lands on its own row, not on the whole table")
    func columnFramesFollowTheirRow() {
        let scene = makeScene()
        let (view, _) = makeView(scene)
        let children = view.accessibilityChildren() as? [ERDiagramNodeElement] ?? []
        guard let employees = children.first(where: { $0.accessibilityLabel() == "employees" }),
              let columns = employees.accessibilityChildren() as? [ERDiagramColumnElement],
              columns.count == 2 else {
            Issue.record("no column elements")
            return
        }

        let first = columns[0].accessibilityFrame()
        let second = columns[1].accessibilityFrame()
        #expect(first.height == ERDiagramLayout.columnRowHeight)
        #expect(first != second)
        #expect(employees.accessibilityFrame().contains(first.insetBy(dx: 1, dy: 1)))
    }

    /// A collapsed junction becomes one synthetic edge between the two parents, and the hidden
    /// table owns both foreign keys, so neither parent references the other.
    @Test("A collapsed many-to-many reads the same from both sides")
    func manyToManyIsSymmetric() {
        let left = node("users", columns: [column("id", primaryKey: true)])
        let right = node("roles", columns: [column("id", primaryKey: true)])
        let scene = ERDiagramScene(
            nodes: [left, right],
            edges: [
                EREdge(
                    id: UUID(),
                    fkName: "user_roles",
                    fromTable: "users",
                    toTable: "roles",
                    columns: [ERColumnPair(from: "user_id", to: "role_id")],
                    cardinality: .manyToMany
                )
            ],
            nodeRects: [
                left.id: CGRect(x: 40, y: 40, width: ERDiagramLayout.nodeWidth, height: 60),
                right.id: CGRect(x: 400, y: 40, width: ERDiagramLayout.nodeWidth, height: 60)
            ],
            nodeIndex: ["users": left.id, "roles": right.id],
            clusterColors: [:],
            selectedNodeIds: [],
            size: CGSize(width: 800, height: 600)
        )
        let joins = ERDiagramAccessibilityTree.Joins(scene: scene)

        #expect(joins.description(of: "users") == "related to roles")
        #expect(joins.description(of: "roles") == "related to users")
    }

    @Test("Moving a table keeps the elements a client is holding")
    func elementsAreReusedAcrossSceneChanges() {
        var scene = makeScene()
        let (view, _) = makeView(scene)
        let before = view.accessibilityChildren() as? [ERDiagramNodeElement] ?? []
        #expect(before.count == 2)

        guard let moved = scene.nodes.first else {
            Issue.record("no node")
            return
        }
        scene.nodeRects[moved.id] = CGRect(x: 500, y: 500, width: ERDiagramLayout.nodeWidth, height: 80)
        view.scene = scene

        let after = view.accessibilityChildren() as? [ERDiagramNodeElement] ?? []
        #expect(after.count == 2)
        #expect(zip(before, after).allSatisfy { $0 === $1 })
        let element = after.first { $0.accessibilityLabel() == moved.tableName }
        #expect(element?.accessibilityFrame() == NSAccessibility.screenRect(
            fromView: view,
            rect: CGRect(x: 500, y: 500, width: ERDiagramLayout.nodeWidth, height: 80)
        ))
    }

    /// A client keeps the element it was given and reads its frame directly, so the element has to
    /// move with the table even when nothing asks for the canvas's children again.
    @Test("A held element reports a moved table's new frame without asking for children again")
    func heldElementFollowsAMove() {
        var scene = makeScene()
        let (view, _) = makeView(scene)
        let held = (view.accessibilityChildren() as? [ERDiagramNodeElement] ?? []).first
        guard let held, let moved = scene.nodes.first(where: { $0.tableName == held.accessibilityLabel() }) else {
            Issue.record("no element")
            return
        }

        let destination = CGRect(x: 520, y: 460, width: ERDiagramLayout.nodeWidth, height: 80)
        scene.nodeRects[moved.id] = destination
        view.scene = scene

        #expect(held.accessibilityFrame() == NSAccessibility.screenRect(fromView: view, rect: destination))
    }

    @Test("A table whose columns change in place, with its rect unchanged, reports the new columns")
    func columnChangeWithoutAMoveReachesTheElement() {
        var scene = makeScene()
        let (view, _) = makeView(scene)
        let held = (view.accessibilityChildren() as? [ERDiagramNodeElement] ?? [])
            .first { $0.accessibilityLabel() == "employees" }
        #expect(held?.accessibilityValue() as? String == "2 columns")

        guard let index = scene.nodes.firstIndex(where: { $0.tableName == "employees" }) else {
            Issue.record("no node")
            return
        }
        scene.nodes[index].displayColumns.append(column("name"))
        view.scene = scene

        #expect(held?.accessibilityValue() as? String == "3 columns")
        #expect((held?.accessibilityChildren() ?? []).count == 3)
    }

    @Test("A key staged for dropping takes its reference off the column, though the column ids stay the same")
    func stagedDropReachesTheColumn() {
        var scene = makeScene()
        let (view, _) = makeView(scene)
        let employees = (view.accessibilityChildren() as? [ERDiagramNodeElement] ?? [])
            .first { $0.accessibilityLabel() == "employees" }
        let before = (employees?.accessibilityChildren() as? [ERDiagramColumnElement] ?? []).last
        #expect(before?.accessibilityValue() as? String == "integer, foreign key, references organization.id, optional")

        scene.edges[0].stagedEdit = .dropped
        if let index = scene.nodes.firstIndex(where: { $0.tableName == "employees" }) {
            scene.nodes[index].displayColumns[1] = column("company_id")
        }
        view.scene = scene
        _ = view.accessibilityChildren()

        let after = (employees?.accessibilityChildren() as? [ERDiagramColumnElement] ?? []).last
        #expect(after?.accessibilityValue() as? String == "integer, optional")
    }

    @Test("A table added without moving the others gets an element")
    func addedTableGetsAnElement() {
        var scene = makeScene()
        let (view, _) = makeView(scene)
        #expect((view.accessibilityChildren() ?? []).count == 2)

        let added = node("invoices", columns: [column("id", primaryKey: true)])
        scene.nodes.append(added)
        scene.nodeIndex["invoices"] = added.id
        scene.nodeRects[added.id] = CGRect(x: 600, y: 40, width: ERDiagramLayout.nodeWidth, height: 60)
        view.scene = scene

        let labels = (view.accessibilityChildren() as? [ERDiagramNodeElement] ?? []).compactMap { $0.accessibilityLabel() }
        #expect(labels.contains("invoices"))
    }

    @Test("A held element reports a new selection without asking for children again")
    func heldElementFollowsSelection() {
        var scene = makeScene()
        let (view, _) = makeView(scene)
        let held = (view.accessibilityChildren() as? [ERDiagramNodeElement] ?? []).first
        guard let held, let node = scene.nodes.first(where: { $0.tableName == held.accessibilityLabel() }) else {
            Issue.record("no element")
            return
        }
        #expect(!held.isAccessibilitySelected())

        scene.selectedNodeId = node.id
        view.scene = scene

        #expect(held.isAccessibilitySelected())
    }

    @Test("The selected table is what the canvas reports as focused")
    func selectionIsFocused() {
        var scene = makeScene()
        let (view, _) = makeView(scene)
        #expect(view.accessibilityFocusedUIElement as? ERDiagramSceneView === view)

        scene.selectedNodeId = scene.nodes.first?.id
        view.scene = scene

        let focused = view.accessibilityFocusedUIElement as? ERDiagramNodeElement
        #expect(focused?.accessibilityLabel() == scene.nodes.first?.tableName)
    }

    @Test("Selecting a table selects its element")
    func selectionIsPublished() {
        var scene = makeScene()
        let (view, _) = makeView(scene)
        #expect((view.accessibilitySelectedChildren() ?? []).isEmpty)

        scene.selectedNodeId = scene.nodes.first?.id
        view.scene = scene

        let selected = view.accessibilitySelectedChildren() as? [ERDiagramNodeElement] ?? []
        #expect(selected.count == 1)
        #expect(selected.first?.accessibilityLabel() == scene.nodes.first?.tableName)
    }

    @Test("A self-referencing table says so")
    func selfReferenceIsAnnounced() {
        let employees = node("employees", columns: [column("id", primaryKey: true), column("manager_id", foreignKey: true)])
        let scene = ERDiagramScene(
            nodes: [employees],
            edges: [
                EREdge(
                    id: UUID(),
                    fkName: "fk_manager",
                    fromTable: "employees",
                    toTable: "employees",
                    columns: [ERColumnPair(from: "manager_id", to: "id")],
                    cardinality: .zeroOrManyToOne
                )
            ],
            nodeRects: [employees.id: CGRect(x: 40, y: 40, width: ERDiagramLayout.nodeWidth, height: 80)],
            nodeIndex: ["employees": employees.id],
            clusterColors: [:],
            selectedNodeIds: [],
            size: CGSize(width: 800, height: 600)
        )

        #expect(ERDiagramAccessibilityTree.Joins(scene: scene).description(of: "employees") == "references itself")
    }
}
