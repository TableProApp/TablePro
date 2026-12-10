//
//  ObjectInspector.swift
//  TablePro
//

import Combine
import os
import SwiftUI

struct ObjectInspectorFact: Identifiable, Equatable {
    let label: String
    let value: String

    var id: String { label }
}

// What the inspector says about an object with no rows: its name, kind and place, then the driver's own facts in the
// driver's order (owner, volatility, security), never interpreted here.
enum ObjectInspectorFacts {
    static func facts(for ref: DatabaseObjectRef, attributes: [ObjectAttribute]) -> [ObjectInspectorFact] {
        var facts = [
            ObjectInspectorFact(label: String(localized: "Name"), value: name(of: ref)),
            ObjectInspectorFact(label: String(localized: "Kind"), value: ref.kindDisplayName),
        ]
        if !ref.isDatabaseScoped, let schema = ref.schema, !schema.isEmpty {
            facts.append(ObjectInspectorFact(label: String(localized: "Schema"), value: schema))
        }
        if let table = ref.table, !table.isEmpty {
            facts.append(ObjectInspectorFact(label: String(localized: "Table"), value: table))
        }
        if !ref.database.isEmpty {
            facts.append(ObjectInspectorFact(label: String(localized: "Database"), value: ref.database))
        }
        return appending(attributes, to: facts)
    }

    static func facts(forTable node: ERTableNode, schema: String?, database: String) -> [ObjectInspectorFact] {
        var facts = [
            ObjectInspectorFact(label: String(localized: "Name"), value: node.tableName),
            ObjectInspectorFact(label: String(localized: "Kind"), value: ObjectKind.table.displayName),
        ]
        if let schema, !schema.isEmpty {
            facts.append(ObjectInspectorFact(label: String(localized: "Schema"), value: schema))
        }
        if !database.isEmpty {
            facts.append(ObjectInspectorFact(label: String(localized: "Database"), value: database))
        }
        facts.append(ObjectInspectorFact(
            label: String(localized: "Columns"),
            value: node.columns.count.formatted(.number)
        ))
        return facts
    }

    // A routine is named with its arguments, since two overloads share a name.
    static func name(of ref: DatabaseObjectRef) -> String {
        switch ref.kind {
        case .procedure, .function:
            guard let signature = ref.argumentSignature, !signature.isEmpty else { return ref.name }
            return ref.name + signature
        case .trigger, .userType, .view, .materializedView, .serverObject:
            return ref.name
        }
    }

    // Only a view or a materialized view has its comment here; a table's lives in its Structure's table properties.
    static func commentType(of ref: DatabaseObjectRef) -> TableInfo.TableType? {
        switch ref.kind {
        case .view: .view
        case .materializedView: .materializedView
        case .procedure, .function, .trigger, .userType, .serverObject: nil
        }
    }

    private static func appending(_ attributes: [ObjectAttribute], to facts: [ObjectInspectorFact]) -> [ObjectInspectorFact] {
        var result = facts
        var seen = Set(facts.map { $0.label.lowercased() })
        for attribute in attributes where seen.insert(attribute.label.lowercased()).inserted {
            result.append(ObjectInspectorFact(label: attribute.label, value: attribute.value))
        }
        return result
    }
}

// One object tab's inspector: its facts, and for a view its comment, staged with the window's other changes (SC-8).
@MainActor
final class ObjectInspectorModel: ObservableObject {
    enum CommentState: Equatable {
        case unavailable
        case loading
        case loaded
        case failed(String)
    }

    private static let logger = Logger(subsystem: "com.TablePro", category: "ObjectInspector")

    let ref: DatabaseObjectRef
    let commentTarget: DatabaseObjectTarget?

    @Published private(set) var attributes: [ObjectAttribute]
    @Published private(set) var commentState: CommentState
    @Published private(set) var commentText = ""
    @Published private(set) var focusRequest = 0

    private var serverComment: String?
    private var focusPending = false
    private let readComment: (DatabaseObjectTarget) async throws -> String?
    private let stagedComment: (DatabaseObjectTarget) -> String??
    private let stage: (ObjectCommentDraft, DatabaseObjectTarget) -> Void
    private let isReadOnly: () -> Bool

    init(
        ref: DatabaseObjectRef,
        commentTarget: DatabaseObjectTarget?,
        readComment: @escaping (DatabaseObjectTarget) async throws -> String? = { try await ObjectCommentEditing.currentComment(of: $0) },
        stagedComment: @escaping (DatabaseObjectTarget) -> String??,
        stage: @escaping (ObjectCommentDraft, DatabaseObjectTarget) -> Void,
        isReadOnly: @escaping () -> Bool
    ) {
        self.ref = ref
        self.commentTarget = commentTarget
        self.attributes = ref.attributes
        self.commentState = commentTarget == nil ? .unavailable : .loading
        self.readComment = readComment
        self.stagedComment = stagedComment
        self.stage = stage
        self.isReadOnly = isReadOnly
    }

    var facts: [ObjectInspectorFact] {
        ObjectInspectorFacts.facts(for: ref, attributes: attributes)
    }

    var canEditComment: Bool {
        commentState == .loaded && !isReadOnly()
    }

    func adopt(attributes: [ObjectAttribute]) {
        guard !attributes.isEmpty, attributes != self.attributes else { return }
        self.attributes = attributes
    }

    // Read fresh each time the pane comes back: another window or another app may have changed it.
    func loadComment() async {
        guard let commentTarget else { return }
        if commentState != .loaded { commentState = .loading }
        do {
            serverComment = ObjectCommentDraft.normalized(try await readComment(commentTarget))
            commentState = .loaded
            syncFromStaged()
        } catch is CancellationError {
        } catch {
            Self.logger.error("Comment read failed: \(error.publicLogShape, privacy: .public)")
            if commentState != .loaded { commentState = .failed(error.localizedDescription) }
        }
    }

    // Shows what Save would write: the staged comment, else the server's.
    func syncFromStaged() {
        guard let commentTarget, commentState == .loaded else { return }
        switch stagedComment(commentTarget) {
        case .some(let staged): commentText = staged ?? ""
        case .none: commentText = serverComment ?? ""
        }
    }

    func setCommentText(_ text: String) {
        guard let commentTarget, canEditComment else { return }
        commentText = text
        var draft = ObjectCommentDraft(original: serverComment)
        draft.text = text
        stage(draft, commentTarget)
    }

    func requestCommentFocus() {
        focusPending = true
        focusRequest &+= 1
    }

    // Spent once the field can take it: a request made while the comment loads waits for it.
    func takeFocusRequest() -> Bool {
        guard focusPending, canEditComment else { return false }
        focusPending = false
        return true
    }
}

// The source a tab's inspector shows, compared by identity: the view observes the model itself.
enum ObjectInspectorSource: Equatable {
    case object(ObjectInspectorModel)
    case diagram(ERDiagramViewModel)

    var identity: ObjectIdentifier {
        switch self {
        case .object(let model): ObjectIdentifier(model)
        case .diagram(let diagram): ObjectIdentifier(diagram)
        }
    }

    static func == (lhs: ObjectInspectorSource, rhs: ObjectInspectorSource) -> Bool {
        switch (lhs, rhs) {
        case (.object(let left), .object(let right)): left === right
        case (.diagram(let left), .diagram(let right)): left === right
        default: false
        }
    }
}

struct ObjectInspectorView: View {
    let source: ObjectInspectorSource
    var server: ServerIdentityPresentation?

    var body: some View {
        switch source {
        case .object(let model):
            ObjectFactsPane(model: model, server: server)
        case .diagram(let diagram):
            DiagramInspectorPane(diagram: diagram, server: server)
        }
    }
}

private struct ObjectFactsPane: View {
    @ObservedObject var model: ObjectInspectorModel
    var server: ServerIdentityPresentation?

    @FocusState private var isCommentFocused: Bool

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                InspectorInfoSection(title: String(localized: "General")) {
                    ForEach(model.facts) { fact in
                        InspectorInfoRow(label: fact.label, value: fact.value)
                    }
                }
                if model.commentTarget != nil {
                    InspectorInfoSection(title: String(localized: "Comment")) {
                        commentField
                    }
                }
                if let server {
                    InspectorServerSection(server: server)
                }
            }
            .padding(.horizontal, InspectorMetrics.horizontalInset)
            .padding(.vertical, 12)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("object-inspector")
        .task(id: model.ref) { await model.loadComment() }
        .onReceive(DatabaseManager.shared.objectWillChange.receive(on: RunLoop.main)) { _ in
            guard !isCommentFocused else { return }
            model.syncFromStaged()
        }
        .onReceive(AppCommands.shared.objectChanged.receive(on: RunLoop.main)) { change in
            guard let target = model.commentTarget, change.name == target.name else { return }
            Task { await model.loadComment() }
        }
        .onChange(of: model.focusRequest) { _ in takeFocus() }
        .onChange(of: model.commentState) { _ in takeFocus() }
        .onAppear { takeFocus() }
    }

    private func takeFocus() {
        guard model.takeFocusRequest() else { return }
        isCommentFocused = true
    }

    @ViewBuilder
    private var commentField: some View {
        switch model.commentState {
        case .unavailable:
            EmptyView()
        case .loading:
            ProgressView()
                .controlSize(.small)
        case .failed(let message):
            VStack(alignment: .leading, spacing: 6) {
                Text(message)
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                    .textSelection(.enabled)
                Button(String(localized: "Try Again")) {
                    Task { await model.loadComment() }
                }
                .controlSize(.small)
                .accessibilityIdentifier("object-inspector-comment-retry")
            }
        case .loaded:
            TextField(
                String(localized: "Comment"),
                text: Binding(get: { model.commentText }, set: { model.setCommentText($0) }),
                prompt: Text(String(localized: "None")),
                axis: .vertical
            )
            .lineLimit(1...6)
            .labelsHidden()
            .focused($isCommentFocused)
            .disabled(!model.canEditComment)
            .help(String(localized: "The comment is written when you save changes."))
            .accessibilityIdentifier("object-inspector-comment")
        }
    }
}

private struct DiagramInspectorPane: View {
    @ObservedObject var diagram: ERDiagramViewModel
    var server: ServerIdentityPresentation?

    private var selectedNode: ERTableNode? {
        diagram.selectedNodeId.flatMap { id in diagram.graph.nodes.first { $0.id == id } }
    }

    var body: some View {
        if let session = diagram.inspectedSession {
            DiagramDefinitionPane(editor: session.editor, session: session) { facts }
        } else {
            facts
        }
    }

    @ViewBuilder
    private var facts: some View {
        if let node = selectedNode {
            ScrollView {
                VStack(alignment: .leading, spacing: 14) {
                    InspectorInfoSection(title: String(localized: "General")) {
                        ForEach(ObjectInspectorFacts.facts(
                            forTable: node,
                            schema: diagram.schemaName,
                            database: diagram.databaseName
                        )) { fact in
                            InspectorInfoRow(label: fact.label, value: fact.value)
                        }
                    }
                    if let server {
                        InspectorServerSection(server: server)
                    }
                }
                .padding(.horizontal, InspectorMetrics.horizontalInset)
                .padding(.vertical, 12)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("object-inspector")
        } else {
            UnavailableStateView(
                String(localized: "No Table Selected"),
                systemImage: ObjectKind.table.symbolName,
                description: Text(String(localized: "Select a table in the diagram to see its details."))
            )
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }
}

// SC-15: a column or key staged on the canvas edits in the Structure editor's own form, so the diagram and the
// Structure view never word, check or stage a definition two ways.
private struct DiagramDefinitionPane<Facts: View>: View {
    @ObservedObject var editor: StructureDefinitionEditor
    let session: StructureEditingSession
    @ViewBuilder let facts: () -> Facts

    var body: some View {
        if case .entity = editor.inspectorTarget {
            StructureInspectorView(source: .table(session), tableMetadata: nil)
        } else {
            facts()
        }
    }
}
