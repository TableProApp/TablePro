//
//  ERDiagramAccessibility.swift
//  TablePro
//
//  The diagram is drawn, so there is no view per table to carry a name. These publish one
//  accessibility element per table, and one per column under it, so VoiceOver reads the schema
//  instead of announcing a single image.
//
//  Nothing here is `@MainActor`. `accessibilityFrame()` and `accessibilityChildren()` override
//  members AppKit declares without isolation, so the overrides are nonisolated whatever the class
//  says, and an isolated member called from one of them will not compile. Every call still arrives
//  on the main thread, which is what the unchecked conformances rest on; the file touches only its
//  own stored values, nonisolated `setAccessibility*` setters and
//  `NSAccessibility.screenRect(fromView:rect:)`.
//

import AppKit

/// A table in the diagram.
///
/// The frame is computed on demand rather than stored. Measured on macOS 27:
/// `accessibilityFrameInParentSpace` honours neither the view's flip nor the scroll view's
/// magnification, so an element written that way is announced over a different table at any zoom
/// but 100%, and a *stored* `accessibilityFrame` goes stale on every zoom, scroll, window move and
/// layout pass. Computing it from the owning view answers correctly at every magnification and
/// scroll offset with nothing to invalidate.
final class ERDiagramNodeElement: NSAccessibilityElement, @unchecked Sendable {
    fileprivate weak var owner: NSView?
    fileprivate private(set) var rect: CGRect = .zero
    fileprivate private(set) var tableName = ""
    private var columns: [ERColumnDisplay] = []
    private var columnReferences: [CatalogName: [String]] = [:]
    private var builtColumns: [ERDiagramColumnElement]?

    func configure(
        owner: NSView,
        node: ERTableNode,
        rect: CGRect,
        relationships: String?,
        references: [CatalogName: [String]] = [:],
        isSelected: Bool
    ) {
        self.owner = owner
        self.rect = rect
        tableName = node.tableName

        setAccessibilityRole(.layoutItem)
        setAccessibilityRoleDescription(String(localized: "table"))
        setAccessibilityLabel(node.tableName)
        setAccessibilityValue(ERDiagramAccessibilityTree.columnCount(node.displayColumns.count))
        setAccessibilityHelp(relationships)
        setAccessibilityParent(owner)
        setAccessibilitySelected(isSelected)

        // A drag rewrites the rect on every pointer event, and the column elements read their row
        // from this one, so they only have to be rebuilt when the columns or their keys change.
        guard node.displayColumns != columns || references != columnReferences else { return }
        columnReferences = references
        columns = node.displayColumns
        builtColumns = nil
    }

    fileprivate func move(to rect: CGRect) {
        self.rect = rect
    }

    fileprivate func rowRect(at index: Int) -> CGRect {
        ERDiagramLayout.rowRect(at: index, in: rect)
    }

    override func accessibilityFrame() -> NSRect {
        guard let owner else { return .zero }
        return NSAccessibility.screenRect(fromView: owner, rect: rect)
    }

    override func accessibilityPerformShowMenu() -> Bool {
        guard let owner = owner as? ERDiagramSceneView else { return false }
        let target = ERDiagramMenuTarget.table(tableName)
        let rect = rect
        MainActor.assumeIsolated {
            owner.showMenu(for: target, at: rect)
        }
        return true
    }

    /// Built on the first question rather than with the table, so a schema of five hundred tables
    /// does not pay for every column of every one of them before anything asks.
    override func accessibilityChildren() -> [Any]? {
        if let builtColumns { return builtColumns }
        let built = columns.enumerated().map { index, column -> ERDiagramColumnElement in
            let element = ERDiagramColumnElement()
            element.configure(
                node: self, column: column, index: index, references: columnReferences[CatalogName(column.name)] ?? []
            )
            return element
        }
        builtColumns = built
        return built
    }
}

/// One column row inside a table. Its rectangle follows the table's, so dragging a table carries
/// its columns along and nothing has to be rebuilt.
final class ERDiagramColumnElement: NSAccessibilityElement, @unchecked Sendable {
    private weak var node: ERDiagramNodeElement?
    private var index = 0
    private var columnName = ""

    func configure(node: ERDiagramNodeElement, column: ERColumnDisplay, index: Int, references: [String] = []) {
        self.node = node
        self.index = index
        columnName = column.name

        var traits: [String] = [column.dataType]
        if column.isPrimaryKey { traits.append(String(localized: "primary key")) }
        if column.isForeignKey { traits.append(String(localized: "foreign key")) }
        // What the line drawn from this row says to a sighted reader.
        if !references.isEmpty {
            traits.append(String(format: String(localized: "references %@"), references.joined(separator: ", ")))
        }
        traits.append(column.isNullable ? String(localized: "optional") : String(localized: "required"))

        setAccessibilityRole(.staticText)
        setAccessibilityLabel(column.name)
        setAccessibilityValue(traits.joined(separator: ", "))
        setAccessibilityParent(node)
    }

    override func accessibilityFrame() -> NSRect {
        guard let node, let owner = node.owner else { return .zero }
        return NSAccessibility.screenRect(fromView: owner, rect: node.rowRect(at: index))
    }

    override func accessibilityPerformShowMenu() -> Bool {
        guard let node, let owner = node.owner as? ERDiagramSceneView else { return false }
        let target = ERDiagramMenuTarget.column(table: node.tableName, column: columnName)
        let rect = node.rowRect(at: index)
        MainActor.assumeIsolated {
            owner.showMenu(for: target, at: rect)
        }
        return true
    }
}

/// The element tree the scene view publishes, rebuilt only when something asks for it.
///
/// A node drag rewrites the scene on every pointer event. Building the tree there would rebuild
/// every element hundreds of times a second whether or not anything was listening, and would hand
/// a client a new object for the table it is reading.
final class ERDiagramAccessibilityTree {
    private var byNode: [UUID: ERDiagramNodeElement] = [:]
    private var ordered: [ERDiagramNodeElement] = []
    private var isStale = true

    /// Whether anything has ever asked. Nothing is posted before that: the elements do not exist
    /// yet, so a notification has nowhere to land, and asking for one is itself what builds them.
    private(set) var hasBeenAsked = false

    // A drag moves a table on every pointer event and changes nothing else, so the elements a client
    // holds take the new rects in place instead of rebuilding every label and relationship.
    func sceneDidChange(from old: ERDiagramScene, to new: ERDiagramScene) {
        guard !isStale else { return }
        guard old.nodes == new.nodes,
              old.edges == new.edges,
              old.selectedNodeIds == new.selectedNodeIds,
              old.nodeRects.count == new.nodeRects.count
        else {
            isStale = true
            return
        }
        for (id, element) in byNode {
            guard let rect = new.nodeRects[id] else {
                isStale = true
                return
            }
            element.move(to: rect)
        }
    }

    func elements(for scene: ERDiagramScene, owner: NSView) -> [ERDiagramNodeElement] {
        hasBeenAsked = true
        guard isStale else { return ordered }
        isStale = false

        let joins = Joins(scene: scene)
        var kept: [UUID: ERDiagramNodeElement] = [:]
        var next: [ERDiagramNodeElement] = []
        for node in scene.nodes {
            guard let rect = scene.nodeRects[node.id] else { continue }
            let element = byNode[node.id] ?? ERDiagramNodeElement()
            element.configure(
                owner: owner,
                node: node,
                rect: rect,
                relationships: joins.description(of: node.tableName),
                references: joins.columnReferences[CatalogName(node.tableName)] ?? [:],
                isSelected: scene.selectedNodeIds.contains(node.id)
            )
            kept[node.id] = element
            next.append(element)
        }
        byNode = kept
        ordered = next
        return next
    }

    func element(for nodeId: UUID) -> ERDiagramNodeElement? {
        byNode[nodeId]
    }

    static func summary(of scene: ERDiagramScene) -> String {
        ListFormatter.localizedString(byJoining: [tableCount(scene.nodes.count), relationshipCount(scene.edges.count)])
    }

    // `String(localized:)` does not inflect, so one and many are separate strings.
    static func tableCount(_ count: Int) -> String {
        count == 1 ? String(localized: "1 table") : String.localizedStringWithFormat(String(localized: "%d tables"), count)
    }

    static func relationshipCount(_ count: Int) -> String {
        count == 1 ? String(localized: "1 relationship") : String(format: String(localized: "%d relationships"), count)
    }

    static func columnCount(_ count: Int) -> String {
        count == 1 ? String(localized: "1 column") : String.localizedStringWithFormat(String(localized: "%d columns"), count)
    }

    /// What each table is joined to, so the shape of the schema is reachable without an element per
    /// relationship: a connector carries no text of its own, and a list of them read in isolation
    /// says nothing a table's own entry cannot.
    ///
    /// Built once per rebuild rather than per table, because asking every table to scan every edge
    /// is quadratic on a schema large enough to need this.
    struct Joins {
        private var references: [CatalogName: Set<CatalogName>] = [:]
        private var referencedBy: [CatalogName: Set<CatalogName>] = [:]
        private var related: [CatalogName: Set<CatalogName>] = [:]
        private var selfReferencing: Set<CatalogName> = []
        private(set) var columnReferences: [CatalogName: [CatalogName: [String]]] = [:]

        init(scene: ERDiagramScene) {
            for edge in scene.edges {
                let from = CatalogName(edge.fromTable)
                let to = CatalogName(edge.toTable)
                // A key staged for dropping no longer holds its column.
                for pair in edge.columns where edge.stagedEdit != .dropped {
                    columnReferences[from, default: [:]][CatalogName(pair.from), default: []]
                        .append("\(edge.toTable).\(pair.to)")
                }
                guard from != to else {
                    selfReferencing.insert(from)
                    continue
                }
                // A collapsed junction becomes one synthetic edge between the two parents, and that
                // relationship is symmetric: the hidden table owns both foreign keys, so neither
                // parent references the other.
                if edge.cardinality == .manyToMany {
                    related[from, default: []].insert(to)
                    related[to, default: []].insert(from)
                    continue
                }
                references[from, default: []].insert(to)
                referencedBy[to, default: []].insert(from)
            }
        }

        func description(of tableName: String) -> String? {
            let table = CatalogName(tableName)
            var parts: [String] = []
            if let names = list(references[table]) {
                parts.append(String(format: String(localized: "references %@"), names))
            }
            if let names = list(referencedBy[table]) {
                parts.append(String(format: String(localized: "referenced by %@"), names))
            }
            if let names = list(related[table]) {
                parts.append(String(format: String(localized: "related to %@"), names))
            }
            if selfReferencing.contains(table) {
                parts.append(String(localized: "references itself"))
            }
            return parts.isEmpty ? nil : parts.joined(separator: ", ")
        }

        private func list(_ names: Set<CatalogName>?) -> String? {
            guard let names, !names.isEmpty else { return nil }
            return names.sorted().map(\.text).joined(separator: ", ")
        }
    }
}
