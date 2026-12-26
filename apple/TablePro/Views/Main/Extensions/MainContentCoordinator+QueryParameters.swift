//
//  MainContentCoordinator+QueryParameters.swift
//  TablePro
//

import Foundation
import TableProPluginKit
import TableProSQLGrammar

extension MainContentCoordinator {
    func detectAndReconcileParameters(sql: String, existing: [QueryParameter]) -> [QueryParameter] {
        queryExecutionCoordinator.detectAndReconcileParameters(sql: sql, existing: existing)
    }

    // Run in the parameter fields. A routine's call can be several statements, and its values are spread over them, so
    // the fields run all of it while the tab still holds the text Run Routine wrote.
    func runFromParameterFields(onTab tabId: UUID) {
        flushEditorText(forTab: tabId)
        guard let content = tabManager.tabs.first(where: { $0.id == tabId })?.content else { return }
        if content.holdsUnrepeatableCall {
            runAllStatements(onTab: tabId)
        } else {
            runQuery(onTab: tabId, viewport: .keepPlace)
        }
    }

    // Running one statement keeps the values the tab's other statements still name.
    func parametersShown(afterRunning ran: [QueryParameter], in tab: QueryTab) -> [QueryParameter] {
        let ranNames = Set(ran.map(\.name))
        let others = tab.content.queryParameters.filter { !ranNames.contains($0.name) }
        guard !others.isEmpty else { return ran }
        let statements = queryExecutionCoordinator.executionBatches(in: tab.content.query).flatMap(\.statements)
        let named = SQLParameterExtractor.extractParameters(
            from: SQLParameterExtractor.parameterSource(of: statements), grammar: lexicalGrammar
        )
        let held = Dictionary((ran + others).map { ($0.name, $0) }, uniquingKeysWith: { first, _ in first })
        return named.compactMap { held[$0] } + ran.filter { !named.contains($0.name) }
    }

    // The panel opens with String for every parameter; a parameter compared with a numeric, date or boolean column
    // takes that column's type once the columns are read, unless the query changed meanwhile.
    func inferParameterTypes(tabId: UUID, sql: String) {
        let compared = QueryParameterTypeInference.comparedColumns(in: sql)
        let tables = QueryParameterTypeInference.tableReferences(in: sql)
        guard !compared.isEmpty, !tables.isEmpty,
              let tab = tabManager.tabs.first(where: { $0.id == tabId }),
              let scope = scope(for: tab) else { return }
        let queryAtStart = tab.content.query
        let provider = SchemaProviderRegistry.shared.getOrCreate(for: scope)
        let classifier = ColumnTypeClassifier(family: SQLTypeFamily.of(connection.type))
        Task { @MainActor [weak self] in
            var columnTypes: [[String: ColumnType]] = []
            for table in tables {
                var columns: [String: ColumnType] = [:]
                for column in await provider.getColumns(for: table.name, schema: table.schema) {
                    columns[column.name.lowercased()] = classifier.classify(rawTypeName: column.typeNameForClassification)
                }
                columnTypes.append(columns)
            }
            let types = QueryParameterTypeInference.resolve(compared, tables: tables, columnTypes: columnTypes)
            guard !types.isEmpty, let self,
                  tabManager.tabs.first(where: { $0.id == tabId })?.content.query == queryAtStart else { return }
            tabManager.mutate(tabId: tabId) { tab in
                tab.content.queryParameters = QueryParameterTypeInference.applying(types, to: tab.content.queryParameters)
            }
        }
    }
}
