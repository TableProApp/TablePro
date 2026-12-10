//
//  MainContentCoordinator+QueryParameters.swift
//  TablePro
//

import Foundation
import TableProPluginKit

extension MainContentCoordinator {
    func detectAndReconcileParameters(sql: String, existing: [QueryParameter]) -> [QueryParameter] {
        queryExecutionCoordinator.detectAndReconcileParameters(sql: sql, existing: existing)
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
