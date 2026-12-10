//
//  MainContentCoordinator+ObjectInspector.swift
//  TablePro
//

import Foundation

// The object Edit Comment… opened; its comment field takes focus once it is on screen.
struct CommentFocusRequest: Equatable {
    let id = UUID()
    let name: String
    let schema: String?
    let database: String?

    init(target: DatabaseObjectTarget) {
        name = target.name
        schema = target.schema
        database = target.scope.database
    }

    func matches(name: String, schema: String?, database: String?) -> Bool {
        self.name == name && (self.schema ?? "") == (schema ?? "") && (self.database ?? "") == (database ?? "")
    }
}

extension MainContentCoordinator {
    func objectInspectorSource(for tab: QueryTab) -> ObjectInspectorSource? {
        switch tab.tabType {
        case .objectSource:
            guard let ref = tab.display.objectRef else { return nil }
            return .object(objectInspector(forTab: tab.id, ref: ref.resolvingDatabase(browseDatabaseName)))
        case .erDiagram:
            return erDiagramModels[tab.id].map { .diagram($0) }
        default:
            return nil
        }
    }

    func objectInspector(forTab tabId: UUID, ref: DatabaseObjectRef) -> ObjectInspectorModel {
        if let model = objectInspectors[tabId], model.ref == ref { return model }
        let target = ObjectInspectorFacts.commentType(of: ref).flatMap { type in
            commentTarget(for: ref, type: type)
        }
        let model = ObjectInspectorModel(
            ref: ref,
            commentTarget: target,
            stagedComment: { [weak self] target in self?.stagedComment(on: target) ?? .none },
            stage: { [weak self] draft, target in self?.stageComment(draft, on: target) },
            isReadOnly: { [weak self] in self?.safeModeLevel.blocksAllWrites ?? true }
        )
        // A type's tab reads its definition with its own model, whose facts are newer than the listing's.
        if let attributes = userTypeEditors[tabId]?.serverType?.attributes {
            model.adopt(attributes: attributes)
        }
        objectInspectors[tabId] = model
        return model
    }

    private func commentTarget(for ref: DatabaseObjectRef, type: TableInfo.TableType) -> DatabaseObjectTarget? {
        let support = DatabaseObjectToolEligibility.Support.of(services.databaseManager.driver(for: connectionId))
        guard support.commentableTypes.contains(type),
              let scope = services.databaseManager.resolvedScope(
                  database: ref.database, schema: ref.schema, for: connectionId
              )
        else { return nil }
        return DatabaseObjectTarget(name: ref.name, type: type, schema: scope.schema ?? ref.schema, scope: scope)
    }

    // SC-8: the comment's home is the inspector. A view's is on its source tab; a table's is its Structure's table
    // properties, the same field the Structure view edits.
    func editComment(of ref: DatabaseTreeTableRef) {
        guard !safeModeLevel.blocksAllWrites, let target = objectTarget(for: ref) else { return }
        commentFocusRequest = CommentFocusRequest(target: target)
        if let objectRef = DatabaseObjectRef(relation: ref.table, database: target.scope.database, schema: target.schema) {
            showObjectSource(objectRef)
        } else {
            let disposition = openTableTab(
                ref.table.name,
                schema: ref.schema ?? ref.table.schema,
                database: target.scope.database,
                showStructure: true,
                isView: !ref.table.type.allowsRowEditing,
                objectType: ref.table.type,
                forceNonPreview: true
            )
            // The table can already be open in another window, which then comes forward and takes the request.
            let shown = disposition == .focusedElsewhere
                ? WindowManager.shared.coordinators(for: connectionId).first { $0 !== self && $0.isKeyWindow } ?? self
                : self
            if shown !== self {
                shown.commentFocusRequest = commentFocusRequest
                commentFocusRequest = nil
            }
            // An open Structure view shows a selected column's form; the table's own properties hold the comment.
            if let tabId = shown.tabManager.selectedTabId {
                shown.structureSessions[tabId]?.editor.clearSelection()
            }
            shown.trailingPaneProxy?.showInspector()
            return
        }
        trailingPaneProxy?.showInspector()
    }

    // Called when the inspector's context is rebuilt, never while a view computes its body.
    func routeCommentFocus(to source: ObjectInspectorSource?) {
        guard case .object(let model) = source, let target = model.commentTarget,
              consumeCommentFocus(name: target.name, schema: target.schema, database: target.scope.database)
        else { return }
        model.requestCommentFocus()
    }

    // True once: the field that matches takes focus and the request is spent.
    func consumeCommentFocus(name: String, schema: String?, database: String?) -> Bool {
        guard let request = commentFocusRequest, request.matches(name: name, schema: schema, database: database)
        else { return false }
        commentFocusRequest = nil
        return true
    }
}
