//
//  MainContentCoordinator+Explain.swift
//  TablePro
//

import Foundation
import TableProEditorKit
import TableProPluginKit
import TableProSQLGrammar

// The one path that runs EXPLAIN, from the Query menu, Explain With or the editor's context menu. Each authorizes
// through the execution gate and is fenced against a superseded result, as a normal query is.
extension MainContentCoordinator {
    @discardableResult
    func runExplain(
        onTab tabId: UUID,
        variant: ExplainVariant? = nil,
        target: AIQueryTarget = .selectionOrStatementAtCursor,
        subjectSQL: String? = nil
    ) -> Task<Void, Never>? {
        guard tabManager.selectedTab?.id == tabId else { return nil }
        // Nil when the discard prompt has to ask first: the plan follows the answer.
        var started: Task<Void, Never>?
        confirmRunDiscard(onTab: tabId) { [weak self] in
            started = self?.startExplain(variant: variant, target: target, subjectSQL: subjectSQL, onTab: tabId)
        }
        return started
    }

    func analyzeOption(for context: QueryPlanContext?, onTab tabId: UUID) -> QueryPlanAnalyzeOption? {
        QueryPlanAnalyzeOption.resolve(
            variants: connection.type.explainVariants,
            context: context,
            currentScope: QueryPlanScope(
                connectionId: connection.id,
                databaseType: connection.type,
                databaseName: queryExecutionCoordinator.historyDatabaseName(tabId: tabId),
                schemaName: queryExecutionCoordinator.historySchemaName(tabId: tabId)
            )
        )
    }

    // Checked again at the click: the tab's database or schema can change while the plan stays on screen.
    @discardableResult
    func analyzePlan(_ context: QueryPlanContext, onTab tabId: UUID) -> Task<Void, Never>? {
        guard let option = analyzeOption(for: context, onTab: tabId) else { return nil }
        return runExplain(onTab: tabId, variant: option.counterpart, subjectSQL: context.subjectSQL)
    }

    private func startExplain(
        variant: ExplainVariant?,
        target statementTarget: AIQueryTarget,
        subjectSQL: String?,
        onTab tabId: UUID
    ) -> Task<Void, Never>? {
        // As a run does, so that what is explained is what the screen shows.
        liveQueries.session(for: tabId)?.sync()
        flushEditorText(forTab: tabId)
        guard let tab = tabManager.tabs.first(where: { $0.id == tabId }) else { return nil }
        guard !tabExecution.isExecuting(tabId) else {
            traceExecutionBlocked(tabId: tabId, site: "runExplain")
            return nil
        }
        guard !isShowingSafeModePrompt else { return nil }
        // The plan bar's Analyze switch explains the plan's own statement, wherever the editor's cursor went since.
        let statement: SQLStatementScanner.ExecutableStatement
        let anchor: StatementAnchor?
        if let subjectSQL {
            guard let subject = QueryStatementScanner
                .executableStatements(in: subjectSQL, model: statementModel, grammar: lexicalGrammar).first else { return nil }
            statement = subject
            anchor = nil
        } else {
            guard let resolved = explainStatement(in: tab, target: statementTarget) else { return nil }
            statement = resolved
            anchor = tab.tabType == .table ? nil : StatementAnchor(resolved)
        }
        guard let request = ExplainRequest.make(
            variant: variant,
            declaredVariants: connection.type.explainVariants,
            databaseType: connection.type,
            statement: statement.sql
        ) else {
            tabManager.mutate(tabId: tabId) {
                $0.execution.errorMessage = String(
                    localized: "EXPLAIN is not supported for this database type."
                )
            }
            return nil
        }
        let runs = (variant ?? connection.type.explainVariants.first)?.runsStatement == true
            || request.operationKind(databaseType: connection.type).declaresWrite
        guard runs else { return authorizeExplain(request, anchor: anchor, onTab: tabId) }
        // Nil when somebody else's change has to be asked about first. The plan's own statement is not at a known place.
        var started: Task<Void, Never>?
        confirmLiveRun(onTab: tabId, of: subjectSQL == nil ? statement.range : nil) { [weak self] in
            started = self?.authorizeExplain(request, anchor: anchor, onTab: tabId)
        }
        return started
    }

    private func authorizeExplain(
        _ request: ExplainRequest,
        anchor: StatementAnchor?,
        onTab tabId: UUID
    ) -> Task<Void, Never>? {
        guard !isShowingSafeModePrompt,
              let tab = tabManager.tabs.first(where: { $0.id == tabId }),
              let target = queryExecutionCoordinator.runTarget(onTab: tabId) else { return nil }
        isShowingSafeModePrompt = true
        let authorization = authorizationRequest(for: request, runsIn: scope(for: tab))
        return Task {
            defer { isShowingSafeModePrompt = false }
            switch await executionGate.authorize(authorization) {
            case .authorized:
                guard queryExecutionCoordinator.stillHolds(target) else { return }
                queryExecutionCoordinator.executeExplain(request, anchor: anchor, onTab: tabId)
            case .denied(let reason, let cause):
                reportRunDenial(reason, cause: cause, statement: authorization.sql, onTab: tabId)
            }
        }
    }

    // MARK: - Request

    // An Oracle actual plan runs its statement in the tab's schema, where a bare name resolves.
    private func authorizationRequest(for request: ExplainRequest, runsIn: DatabaseScope?) -> OperationRequest {
        let kind = request.operationKind(databaseType: connection.type)
        return OperationRequest(
            connectionId: connectionId,
            databaseType: connection.type,
            sql: request.gatedSQL(databaseType: connection.type),
            kind: kind,
            caller: .userInterface,
            capabilities: .interactiveUser,
            operationDescription: OperationConfirmationPrompt.runTitle(statementCount: 1, changesData: kind.declaresWrite),
            runsIn: runsIn
        )
    }

    // Resolved as a run resolves it, so the plan is anchored to the statement the reader would have run. A table tab's
    // query is generated rather than typed, so its offset is meaningless and the caller drops it.
    private func explainStatement(in tab: QueryTab, target: AIQueryTarget) -> SQLStatementScanner.ExecutableStatement? {
        let fullQuery = tab.content.query

        let sql: String
        let sourceOffset: Int
        if tab.tabType == .table {
            sql = fullQuery
            sourceOffset = 0
        } else {
            let resolved = editorText(for: target, in: fullQuery)
            sql = resolved.sql
            sourceOffset = resolved.offset
        }

        return QueryStatementScanner
            .executableStatements(in: sql, model: statementModel, grammar: lexicalGrammar)
            .first?
            .offset(by: sourceOffset)
    }
}
