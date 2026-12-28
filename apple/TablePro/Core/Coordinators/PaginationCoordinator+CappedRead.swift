//
//  PaginationCoordinator+CappedRead.swift
//  TablePro
//

import Foundation
import TableProPluginKit

extension PaginationCoordinator {
    // Fetch All's gate and driver read, capped and handed back rather than installed, for a reader such as Share
    // Result that needs more rows than the grid holds without changing what the grid shows.
    internal func readRows(
        tabId: UUID,
        query: String,
        parameters: [TypedParameterValue?]?,
        rowCap: Int,
        operationDescription: String
    ) async throws -> QueryResult {
        guard let tab = parent.tabManager.tabs.first(where: { $0.id == tabId }),
              let scope = parent.scope(for: tab)
        else { throw DatabaseError.notConnected }


        let workToken = parent.tabExecution.beginUnclaimedWork(for: tabId)
        defer { parent.tabExecution.endUnclaimedWork(workToken, for: tabId) }

        let decision = await parent.executionGate.authorize(OperationRequest(
            connectionId: scope.connectionId,
            databaseType: parent.connection.type,
            sql: query,
            kind: .readQuery,
            caller: .userInterface,
            capabilities: .interactiveUser,
            operationDescription: operationDescription,
            scope: scope
        ))
        if let denial = decision.denialError { throw denial }

        let isTableTab = tab.tabType == .table
        let unloadedLayout = isTableTab ? parent.unloadedValueLayout(for: tab, sql: query) : nil
        let safeModeIsReadOnly = parent.runsAtReadOnly
        let expectsFloats = parent.tableReadExpectsFloats(for: tab, sql: query)
        return try await parent.withExecutionDriver(scope: scope, isTableTab: isTableTab, lease: DriverLeaseOwner()) { driver in
            let values: [Any?]? = parameters.map { $0.map { $0 as Any? } } ?? (expectsFloats ? [] : nil)
            var result: QueryResult
            let context = driver.readOnlyRunContext(safeModeIsReadOnly: safeModeIsReadOnly)
                ?? (expectsFloats ? PluginStatementContext() : nil)
            if let context {
                result = try await driver.executeUserQuery(
                    query: query, rowCap: rowCap, parameters: values, context: context
                )
            } else {
                result = try await driver.executeUserQuery(query: query, rowCap: rowCap, parameters: values)
            }
            result.foldUnloadedValues(unloadedLayout)
            return result
        }
    }
}
