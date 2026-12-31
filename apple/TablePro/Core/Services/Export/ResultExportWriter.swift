import Foundation

// Writes the rows chosen in the export sheet to one file, whichever kind of result they come from.
@MainActor
struct ResultExportWriter {
    let mode: ExportMode
    let choiceId: String?
    let config: ExportConfiguration
    // Hands over the service that does the work, for its progress and its Stop.
    let onStart: @MainActor (ExportService) -> Void

    func write(to url: URL) async throws {
        switch mode {
        case .tables:
            throw ExportError.noTablesSelected
        case .dataSource(let request):
            guard let scope = request.scope(withId: choiceId) else { throw ExportError.noTablesSelected }
            let service = ExportService()
            onStart(service)
            try await service.export(dataSource: scope.makeDataSource(), config: config, to: url)
        case .queryResult(let request):
            guard let scope = request.scope(withId: choiceId) else { throw ExportError.noTablesSelected }
            try await write(maskedSource(scope.source, of: request), of: request, to: url)
        }
    }

    // The sheet can stay open while a masking rule is saved in the connection form.
    private func maskedSource(_ source: QueryResultExportSource, of request: QueryResultExportRequest) -> QueryResultExportSource {
        guard !request.revealsMaskedValues else { return source }
        let connection = DatabaseManager.shared.session(for: request.connection.id)?.connection ?? request.connection
        return source.masked(by: connection.maskingPolicy, table: request.table)
    }

    private func write(_ source: QueryResultExportSource, of request: QueryResultExportRequest, to url: URL) async throws {
        switch source {
        case .rows(let rows, let selected, let fillUnloaded):
            try await heldRowsService(for: request).exportQueryResults(
                tableRows: rows, fillUnloaded: fillUnloaded, selectedRowIDs: selected, config: config, to: url
            )
        case .resultSets(let sets):
            try await heldRowsService(for: request).exportQueryResultSets(sets, config: config, to: url)
        case .streamingQuery(let query, let maskedAs, let generatedColumns):
            guard let scope = request.executionScope else { throw ExportError.notConnected }
            try await DatabaseManager.shared.withScopedDriver(
                scope: scope,
                route: DatabaseManager.shared.executionRoute(for: scope),
                workload: .bulk,
                cancellation: .untracked
            ) { driver in
                try await stream(
                    query, on: driver, databaseType: request.connection.type, maskedAs: maskedAs,
                    generatedColumns: generatedColumns, to: url
                )
            }
        }
    }

    private func stream(
        _ query: String,
        on driver: DatabaseDriver,
        databaseType: DatabaseType,
        maskedAs: [String?],
        generatedColumns: Set<String>,
        to url: URL
    ) async throws {
        let service = ExportService(driver: driver, databaseType: databaseType)
        onStart(service)
        try await service.exportStreamingQuery(
            query: query, maskedAs: maskedAs, generatedColumns: generatedColumns, config: config, to: url
        )
    }

    private func heldRowsService(for request: QueryResultExportRequest) -> ExportService {
        let service = ExportService(
            queryResultsDriver: DatabaseManager.shared.driver(for: request.connection.id),
            databaseType: request.connection.type
        )
        onStart(service)
        return service
    }
}
