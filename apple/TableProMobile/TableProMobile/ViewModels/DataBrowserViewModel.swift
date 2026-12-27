import Foundation
import os
import TableProDatabase
import TableProModels
import TableProOracleCore
import TableProQuery

@MainActor
@Observable
final class DataBrowserViewModel {
    enum Phase: Sendable {
        case idle
        case loading
        case loaded
        case truncated(reason: TruncationReason)
        case error(AppError)
    }

    private static let logger = Logger(subsystem: "com.TablePro", category: "DataBrowserViewModel")

    private let buffer: StreamingResultBuffer
    private let textBudgetBytes: @MainActor () -> Int
    private(set) var totalRows: Int?
    private(set) var phase: Phase = .idle
    private(set) var executionTime: TimeInterval = 0

    var columns: [ColumnInfo] { buffer.columns }
    var window: RowWindow { buffer.window }
    var rowsAffected: Int? { buffer.rowsAffected }
    var statusMessage: String? { buffer.statusMessage }

    private(set) var columnDetails: [ColumnInfo] = []
    private(set) var foreignKeys: [ForeignKeyInfo] = []
    private(set) var pagination: PaginationState
    var sortState = SortState()
    var filters: [TableFilter] = []
    var filterLogicMode: FilterLogicMode = .and
    private(set) var activeSearchText = ""
    private(set) var loadError: AppError?
    // The last load was refused because an import holds the session; the browser loads again once it ends.
    private(set) var waitsForImport = false
    var operationError: AppError?
    private(set) var isLoading = true
    private(set) var isPageLoading = false
    var memoryWarning: String?
    var selection = RowSelection()

    @ObservationIgnored private var session: ConnectionSession?
    @ObservationIgnored private var table: TableInfo?
    @ObservationIgnored private var databaseType: DatabaseType = .mysql
    // The schema and database the rows on screen came from. Every statement reads them, so an edit cannot target
    // another schema or database.
    private(set) var schema: String?
    private(set) var database: String?
    @ObservationIgnored private var host: String = ""
    @ObservationIgnored private var trackRead: SessionReadTracker?
    @ObservationIgnored private var pageEndedOnItsOwn = false
    @ObservationIgnored private var pageWasTrimmed = false
    @ObservationIgnored private var fetchTask: Task<Void, Never>?
    @ObservationIgnored private var searchTask: Task<Void, Never>?
    @ObservationIgnored private var keyReadTask: Task<KeyContentsPage, Error>?
    @ObservationIgnored private var loadGeneration = 0
    @ObservationIgnored private var hasSeededFilters = false
    @ObservationIgnored private var foreignKeysRead = false
    // Bumped when what the count counts changes; a page turn, a sort or a page size change leaves it.
    @ObservationIgnored private var countEpoch = 0
    @ObservationIgnored private var countingEpoch: Int?
    private var singleRowMatch = SingleRowMatch.inactive

    private enum SingleRowMatch {
        case inactive
        case awaitingFirstLoad
        case found
    }

    init(
        windowCapacity: Int = 1_000,
        textBudgetBytes: @escaping @MainActor () -> Int = { MemoryPressureMonitor.shared.textBudgetBytes() }
    ) {
        self.buffer = StreamingResultBuffer(capacity: windowCapacity)
        self.textBudgetBytes = textBudgetBytes
        self.pagination = PaginationState(pageSize: AppPreferences.defaultPageSize, currentPage: 0)
    }

    // MARK: - Computed

    var hasActiveSearch: Bool { !activeSearchText.isEmpty }
    var hasActiveFilters: Bool { filters.contains { $0.isEnabled && $0.isValid } }
    var emptyRowsState: EmptyRowsState {
        .resolve(searchText: activeSearchText, hasActiveFilters: hasActiveFilters)
    }
    var activeFilterCount: Int { filters.filter { $0.isEnabled && $0.isValid }.count }
    var hasPrimaryKeys: Bool { columnDetails.contains(where: \.isPrimaryKey) }

    var canLocateRows: Bool {
        RowLocator.canLocate(
            identity: rowIdentity, columns: columns, columnDetails: columnDetails, databaseType: databaseType
        )
    }

    private var rowIdentity: RowIdentity { RowLocator.identity(of: session?.driver) }

    var showsPaginationBar: Bool {
        !buffer.isEmpty || hasActiveSearch || hasActiveFilters || isPageLoading || pagination.currentPage > 0
    }

    var canGoToPreviousPage: Bool { pagination.currentPage > 0 && !isLoading }
    var canGoToNextPage: Bool { pagination.hasNextPage && !isLoading && !isPastTheEnd }

    // Changes with each page that finished loading. Nil while one is read and after one failed.
    var settledPage: Int? {
        isLoading || isPageLoading || loadError != nil ? nil : window.clears
    }

    // An empty page after the first: Next or Go to Page went past the last row before the count said where it was.
    var isPastTheEnd: Bool { buffer.isEmpty && pagination.currentPage > 0 }

    var pageRange: PageNumberRange {
        PageNumberRange(totalRows: pagination.totalRows, pageSize: pagination.pageSize)
    }

    // A memory trim drops rows from the head of the page, so this is the first row still held.
    var firstRowNumber: Int { pagination.currentOffset + window.firstAbsoluteIndex + 1 }

    var paginationLabel: String {
        guard !buffer.isEmpty else { return "" }
        let start = firstRowNumber
        let end = start + buffer.count - 1
        guard let total = pagination.totalRows else { return "\(start)-\(end)" }
        return Self.pageRangeLabel(start: start, end: end, total: total)
    }

    nonisolated static func pageRangeLabel(start: Int, end: Int, total: Int, bundle: Bundle = .main) -> String {
        String.localizedStringWithFormat(String(localized: "%1$lld-%2$lld of %3$lld", bundle: bundle), start, end, total)
    }

    // MARK: - Attach

    typealias SessionReadTracker = @MainActor (_ read: () async -> Void) async throws -> Void

    // `trackRead` marks the session busy for the whole load, so Commit and Roll Back cannot end a page mid-stream.
    func attach(
        session: ConnectionSession?,
        table: TableInfo,
        databaseType: DatabaseType,
        host: String,
        schema: String? = nil,
        database: String? = nil,
        trackRead: SessionReadTracker? = nil
    ) {
        // Another session, schema or database holds other rows, so neither the total nor a count still running applies.
        let movesSource = session?.driver !== self.session?.driver || schema != self.schema || database != self.database
            || table.name != self.table?.name
        self.session = session
        self.table = table
        self.databaseType = databaseType
        self.host = host
        self.schema = schema
        self.database = database
        self.trackRead = trackRead
        if movesSource {
            resetTotal()
            selection.clearRows()
        }
    }

    // Only the first call counts, so filters the user changed afterwards survive the view's task running again.
    func seedFilters(_ seeded: [TableFilter]) {
        guard !hasSeededFilters else { return }
        hasSeededFilters = true
        filters = seeded
        filterLogicMode = .and
        singleRowMatch = hasActiveFilters ? .awaitingFirstLoad : .inactive
    }

    var hasSingleRowMatch: Bool {
        if case .found = singleRowMatch { return true }
        return false
    }

    func takeSingleRowMatch() -> Bool {
        guard case .found = singleRowMatch else { return false }
        singleRowMatch = .inactive
        return true
    }

    // MARK: - Load

    // `keepsRows` is for reading the same page again, so the rows on screen stay until the new ones arrive.
    func load(isInitial: Bool = false, keepsRows: Bool = false) async {
        loadGeneration += 1
        let generation = loadGeneration
        selection.clearRows()

        guard let session, let table else {
            loadError = AppError(
                category: .config,
                title: String(localized: "Not Connected"),
                message: String(localized: "No active database session."),
                recovery: String(localized: "Reconnect and try again."),
                underlying: nil
            )
            finishLoad()
            return
        }

        if (isInitial && !keepsRows) || buffer.isEmpty {
            isLoading = true
        } else {
            isPageLoading = true
        }
        loadError = nil
        waitsForImport = false

        do {
            try await tracked {
                if let reader = TableBrowseMode.keyContentsReader(of: session.driver) {
                    await loadKeyContents(reader: reader, key: table.name, generation: generation)
                } else {
                    await loadRows(
                        session: session, table: table, isInitial: isInitial, keepsRows: keepsRows, generation: generation
                    )
                }
            }
        } catch {
            guard isCurrent(generation) else { return }
            loadError = (error as? SessionHeldByImport)?.appError
                ?? ErrorClassifier.classify(error, context: ErrorContext(operation: "loadRows", databaseType: databaseType))
            waitsForImport = error is SessionHeldByImport
        }
        guard isCurrent(generation) else { return }
        finishLoad()
    }

    private func tracked(_ read: () async -> Void) async throws {
        guard let trackRead else {
            await read()
            return
        }
        try await trackRead(read)
    }

    private func isCurrent(_ generation: Int) -> Bool {
        generation == loadGeneration
    }

    private func finishLoad() {
        isLoading = false
        isPageLoading = false
        guard case .awaitingFirstLoad = singleRowMatch else { return }
        singleRowMatch = loadError == nil && buffer.count == 1 ? .found : .inactive
    }

    private func loadRows(
        session: ConnectionSession, table: TableInfo, isInitial: Bool, keepsRows: Bool, generation: Int
    ) async {
        do {
            if columnDetails.isEmpty || isInitial {
                let fetched = try await session.driver.fetchColumns(table: table.name, schema: schema, database: database)
                guard isCurrent(generation) else { return }
                columnDetails = fetched
            }

            // A full value read by key would return another row's value where the key is not unique.
            let readsByKey = rowIdentity == .keyColumns
                && RowLocator.keyIdentifiesRows(columnDetails, databaseType: databaseType)
            let pkColumns = readsByKey ? columnDetails.filter(\.isPrimaryKey).map(\.name) : []
            let lazyContext = pkColumns.isEmpty ? nil : LazyContext(table: table.name, primaryKeyColumns: pkColumns)
            let driver = session.driver
            let builder = driver as? any DriverQueryBuilding
            let query = builder.map { builder in
                builder.pageQuery(readRequest(table: table), limit: pagination.pageSize, offset: pagination.currentOffset)
            } ?? buildSelectQuery(table: table)

            await loadPage(
                options: pageOptions(lazyContext: lazyContext), startedAt: Date(), keepsRows: keepsRows, generation: generation
            ) { options in
                builder?.pageRows(query, options: options) ?? driver.executeStreaming(query: query, options: options)
            }
            guard isCurrent(generation) else { return }

            if case .error(let err) = phase {
                loadError = err
                return
            }
            settleTotalRowsFromShortPage()
            // The page is on screen and takes taps; the key links and the pager's total fill in after it.
            finishLoad()

            if !foreignKeysRead || isInitial {
                do {
                    let fetched = try await session.driver.fetchForeignKeys(
                        table: table.name, schema: schema, database: database
                    )
                    guard isCurrent(generation) else { return }
                    foreignKeys = fetched
                    foreignKeysRead = true
                } catch {
                    Self.logger.warning("Failed to fetch foreign keys: \(error.localizedDescription, privacy: .private)")
                }
            }

            // A count already running for the same rows lands for this page too, so a page turn neither drops it nor
            // starts another behind it.
            if isCurrent(generation), pagination.totalRows == nil, countingEpoch != countEpoch {
                await fetchTotalRows(session: session, table: table)
            }
        } catch {
            guard isCurrent(generation) else { return }
            loadError = ErrorClassifier.classify(
                error,
                context: ErrorContext(operation: "loadData", databaseType: databaseType, host: host)
            )
        }
    }

    private func loadKeyContents(reader: any KeyContentsBrowsing, key: String, generation: Int) async {
        let start = Date()
        let limit = pagination.pageSize
        let offset = pagination.currentOffset
        keyReadTask?.cancel()
        let read = Task { try await reader.keyContentsPage(ofKey: key, limit: limit, offset: offset) }
        keyReadTask = read
        do {
            let page = try await read.value
            guard keyReadTask == read, !read.isCancelled, isCurrent(generation) else { return }
            columnDetails = page.result.columns
            foreignKeys = []
            pagination.totalRows = page.totalCount

            let result = page.result
            // A key's values have no key of their own to be read again by, so they stay whole within a budget.
            let keyOptions = pageOptions(lazyContext: nil, textBudget: TextBudget(bytes: textBudgetBytes()))
            await loadPage(options: keyOptions, startedAt: start, generation: generation) { options in
                QueryResultStreaming.stream(options: options) { result }
            }
            guard isCurrent(generation) else { return }

            if case .error(let err) = phase {
                loadError = err
                return
            }
            settleTotalRowsFromShortPage()
        } catch {
            guard keyReadTask == read, !read.isCancelled, isCurrent(generation) else { return }
            loadError = ErrorClassifier.classify(
                error,
                context: ErrorContext(operation: "loadKeyContents", databaseType: databaseType, host: host)
            )
        }
    }

    // A page cut short by Stop, a closed screen or another statement says nothing about where the table ends, and an
    // empty page after the first says only that it ends before it.
    private func settleTotalRowsFromShortPage() {
        guard pageEndedOnItsOwn, buffer.count < pagination.pageSize, pagination.totalRows == nil, !isPastTheEnd else {
            return
        }
        pagination.totalRows = pagination.currentOffset + buffer.count
    }

    private func pageOptions(lazyContext: LazyContext?, textBudget: TextBudget? = nil) -> StreamOptions {
        StreamOptions(
            textTruncationBytes: 4_096,
            inlineBinary: false,
            maxRows: pagination.pageSize,
            lazyContext: lazyContext,
            textBudget: textBudget
        )
    }

    private func buildSelectQuery(table: TableInfo) -> String {
        let activeSort = effectiveSortState()
        let oracleRelease = SQLBuilder.oracleRelease(of: session?.driver)
        if hasActiveSearch {
            return SQLBuilder.buildSearchSelect(
                table: table.name, schema: schema, database: database, type: databaseType,
                searchText: activeSearchText, searchColumns: searchableColumns(),
                filters: filters, logicMode: filterLogicMode, columns: columnDetails,
                session: session?.driver.settledLexicalFacts,
                oracleRelease: oracleRelease,
                sortState: activeSort,
                limit: pagination.pageSize, offset: pagination.currentOffset
            )
        }
        if hasActiveFilters {
            return SQLBuilder.buildFilteredSelect(
                table: table.name, schema: schema, database: database, type: databaseType,
                filters: filters, logicMode: filterLogicMode, columns: columnDetails,
                session: session?.driver.settledLexicalFacts,
                oracleRelease: oracleRelease,
                sortState: activeSort,
                limit: pagination.pageSize, offset: pagination.currentOffset
            )
        }
        if activeSort.isSorting {
            return SQLBuilder.buildSelect(
                table: table.name, schema: schema, database: database, type: databaseType,
                columns: columnDetails, oracleRelease: oracleRelease,
                sortState: activeSort,
                limit: pagination.pageSize, offset: pagination.currentOffset
            )
        }
        return SQLBuilder.buildSelect(
            table: table.name, schema: schema, database: database, type: databaseType,
            columns: columnDetails, oracleRelease: oracleRelease,
            limit: pagination.pageSize, offset: pagination.currentOffset
        )
    }

    // The whole key orders the page, after the user's sort as its tiebreak. PostgreSQL and ClickHouse return an
    // unpredictable subset for LIMIT and OFFSET without an order, so Next Page repeats and skips rows; a ClickHouse key
    // need not be unique, so rows that share one can still trade places. SQL Server's `OFFSET FETCH` needs an ORDER BY,
    // so a keyless table there sorts by its first column, and so does a keyless Oracle table whose first column Oracle
    // can sort: ORDER BY a LOB or XMLTYPE fails on every release. Redshift keys are not enforced and its sort is a full
    // sort, so it pages as it scans.
    private func effectiveSortState() -> SortState {
        guard Self.keyOrderedPaging.contains(databaseType) else { return sortState }
        var keyColumns = columnDetails.filter(\.isPrimaryKey).map(\.name)
        if keyColumns.isEmpty, !sortState.isSorting, let first = columnDetails.first,
           databaseType == .mssql || (databaseType == .oracle && OracleScalarType.contains(first.typeName)) {
            keyColumns = [first.name]
        }
        let tiebreak = keyColumns.filter { key in !sortState.columns.contains { $0.name == key } }
        guard !tiebreak.isEmpty else { return sortState }
        return SortState(columns: sortState.columns + tiebreak.map { SortColumn(name: $0, ascending: true) })
    }

    private static let keyOrderedPaging: Set<DatabaseType> = [.postgresql, .clickhouse, .mssql, .oracle]

    private func readRequest(table: TableInfo) -> TableReadRequest {
        TableReadRequest(
            table: table.name,
            schema: schema,
            filters: filters.filter { $0.isEnabled && $0.isValid },
            logicMode: filterLogicMode,
            searchText: hasActiveSearch ? activeSearchText : nil,
            searchColumns: searchableColumns().map(\.name),
            sortState: sortState
        )
    }

    private func searchableColumns() -> [ColumnInfo] {
        columns.filter { !Cell.holdsBytes(typeName: $0.typeName) }
    }

    private func fetchTotalRows(session: ConnectionSession, table: TableInfo) async {
        let epoch = countEpoch
        countingEpoch = epoch
        defer {
            if countingEpoch == epoch { countingEpoch = nil }
        }
        do {
            if let builder = session.driver as? any DriverQueryBuilding {
                let total = try await builder.rowCount(readRequest(table: table))
                guard epoch == countEpoch else { return }
                pagination.totalRows = total
                return
            }
            let countQuery: String
            if hasActiveSearch {
                countQuery = SQLBuilder.buildSearchCount(
                    table: table.name, schema: schema, database: database, type: databaseType,
                    searchText: activeSearchText, searchColumns: searchableColumns(),
                    filters: filters, logicMode: filterLogicMode, columns: columnDetails,
                    session: session.driver.settledLexicalFacts
                )
            } else if hasActiveFilters {
                countQuery = SQLBuilder.buildFilteredCount(
                    table: table.name, schema: schema, database: database, type: databaseType,
                    filters: filters, logicMode: filterLogicMode, columns: columnDetails,
                    session: session.driver.settledLexicalFacts
                )
            } else {
                countQuery = SQLBuilder.buildCount(
                    table: table.name, schema: schema, database: database, type: databaseType
                )
            }
            let countResult = try await session.driver.execute(query: countQuery)
            guard epoch == countEpoch else { return }
            if let firstRow = countResult.rows.first, let firstCol = firstRow.first {
                pagination.totalRows = Int(firstCol ?? "0")
            }
        } catch {
            Self.logger.warning("Failed to fetch row count: \(error.localizedDescription, privacy: .private)")
        }
    }

    // MARK: - Pagination

    func goToNextPage() async {
        guard pagination.hasNextPage else { return }
        pagination.currentPage += 1
        await navigatePage()
    }

    func goToPreviousPage() async {
        guard pagination.currentPage > 0 else { return }
        pagination.currentPage -= 1
        await navigatePage()
    }

    func goToPage(_ page: Int) async {
        pagination.currentPage = pageRange.clamped(page) - 1
        await navigatePage()
    }

    // The page size and the order cannot change how many rows there are, so the total stays.
    func changePageSize(_ size: Int) async {
        pagination.pageSize = size
        pagination.currentPage = 0
        await navigatePage()
    }

    private func navigatePage() async {
        await load()
    }

    // MARK: - Sort / Filter / Search

    func applySort() async {
        pagination.currentPage = 0
        await load()
    }

    func applySearch(_ text: String) async {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        activeSearchText = trimmed
        guard !trimmed.isEmpty, !columns.isEmpty else { return }
        pagination.currentPage = 0
        resetTotal()
        searchTask?.cancel()
        let task = Task { [weak self] in
            guard let self else { return }
            await self.load()
        }
        searchTask = task
        await task.value
    }

    func clearSearch() async {
        activeSearchText = ""
        pagination.currentPage = 0
        resetTotal()
        searchTask?.cancel()
        let task = Task { [weak self] in
            guard let self else { return }
            await self.load()
        }
        searchTask = task
        await task.value
    }

    func applyFilters() async {
        pagination.currentPage = 0
        resetTotal()
        await load()
    }

    func clearFilters() async {
        filters.removeAll()
        pagination.currentPage = 0
        resetTotal()
        await load()
    }

    private func resetTotal() {
        pagination.totalRows = nil
        countEpoch += 1
    }

    // MARK: - Row Operations

    private static var rowNotDeleted: AppError {
        AppError(
            category: .query,
            title: String(localized: "Row Not Deleted"),
            message: String(localized: "The row is still in the table. A trigger, rule or row security policy may have stopped the delete."),
            recovery: nil,
            underlying: nil
        )
    }

    // Where the rows on screen were read. Another window's switch re-attaches the browser to another schema or
    // database, where the same key names another row.
    struct RowSource: Equatable {
        let driver: ObjectIdentifier?
        let schema: String?
        let database: String?
    }

    var rowSource: RowSource {
        RowSource(driver: session.map { ObjectIdentifier($0.driver) }, schema: schema, database: database)
    }

    func refusesDelete(raisedOn source: RowSource) -> Bool {
        guard source != rowSource else { return false }
        operationError = AppError(
            category: .query,
            title: String(localized: "Row Not Deleted"),
            message: String(localized: "The connection moved to another database or schema. Choose the row again."),
            recovery: nil,
            underlying: nil
        )
        return true
    }

    func deleteRow(_ locator: RowLocator) async -> Bool {
        await deleteRows([locator]) == 1
    }

    // Stops at the first row that fails and reloads once, so a page of selected rows is not read back row by row.
    // Identical every-column rows selected together are deleted as one group so ClickHouse's row-count guard allows them.
    func deleteRows(_ locators: [RowLocator]) async -> Int {
        var deletedCount = 0
        var reloads = false
        let groups = RowWriteBatch.groupedForDelete(
            locators, columns: columns, usesDriverWrites: session?.driver is any DriverRowWriting
        )
        for group in groups {
            if group.count > 1, let writer = session?.driver as? any DriverRowWriting {
                let outcome = await deleteIdenticalGroup(group, writer: writer)
                reloads = reloads || outcome.reloads
                deletedCount += outcome.deletedCount
                guard outcome.deletedCount == group.count else { break }
            } else if let locator = group.first {
                let outcome = await deleteOne(locator)
                reloads = reloads || outcome.reloads
                guard outcome.deleted else { break }
                deletedCount += 1
            }
        }
        if reloads {
            await load()
        }
        return deletedCount
    }

    private func deleteIdenticalGroup(
        _ group: [RowLocator],
        writer: any DriverRowWriting
    ) async -> (deletedCount: Int, reloads: Bool) {
        guard let table, let first = group.first else { return (0, false) }
        let schema = schema
        let columnNames = first.columnNames(of: columns)
        if let identical = await SharedRowKey.identicalRowsError(
            writer: writer, table: table.name, schema: schema, locator: first,
            columns: columnNames, columnDetails: columnDetails, type: databaseType,
            isUpdate: false, expectedCount: group.count
        ) {
            operationError = identical
            return (0, false)
        }
        do {
            guard let batch = try RowWriteBatch.deleteGroup(
                table: table.name,
                schema: schema,
                columns: columnNames,
                columnDetails: columnDetails,
                locators: group,
                writer: writer
            ) else { return (0, false) }
            let deleted = try await batch.run()
            var isGone = deleted > 0
            if !isGone {
                isGone = try await writer.matchingRowCount(
                    table: table.name,
                    schema: schema,
                    columns: columnNames,
                    columnTypes: RowWriteBatch.columnTypes(from: columnDetails),
                    row: first.row
                ) == 0
            }
            guard isGone else {
                operationError = Self.rowNotDeleted
                return (0, true)
            }
            return (group.count, true)
        } catch RowChangeRefusal.notApplied {
            operationError = Self.rowNotDeleted
            return (0, true)
        } catch let refusal as RowChangeRefusal {
            operationError = SharedRowKey.error(for: refusal)
            return (0, refusal == .rowNotFound)
        } catch {
            operationError = ErrorClassifier.classify(
                error,
                context: ErrorContext(operation: "deleteRow", databaseType: databaseType, host: host)
            )
            return (0, false)
        }
    }

    private func deleteOne(_ locator: RowLocator) async -> (deleted: Bool, reloads: Bool) {
        guard let session, let table else { return (false, false) }
        let schema = schema
        let database = database
        if let keys = locator.keyValues, let unreadable = SharedRowKey.unreadableKeyError(key: keys, type: databaseType) {
            operationError = unreadable
            return (false, false)
        }
        if let keys = locator.keyValues, let shared = await SharedRowKey.error(
            table: table.name, schema: schema, key: keys,
            columns: columnDetails, type: databaseType, driver: session.driver
        ) {
            operationError = shared
            return (false, false)
        }
        let writer = session.driver as? any DriverRowWriting
        if let writer, let identical = await SharedRowKey.identicalRowsError(
            writer: writer, table: table.name, schema: schema, locator: locator,
            columns: locator.columnNames(of: columns), columnDetails: columnDetails, type: databaseType, isUpdate: false
        ) {
            operationError = identical
            return (false, false)
        }
        do {
            guard let batch = try RowWriteBatch.delete(
                table: table.name,
                schema: schema,
                database: database,
                type: databaseType,
                driver: session.driver,
                columns: locator.columnNames(of: columns),
                columnDetails: columnDetails,
                locator: locator
            ) else { return (false, false) }
            let deleted = try await batch.run()
            // SQL Server under SET NOCOUNT ON reports 0 for every delete, so a zero is checked against the table.
            // A ClickHouse mutation reports no count, so the row is looked for by every value it held.
            var isGone = deleted > 0
            if !isGone, let keys = locator.keyValues, !keys.isEmpty {
                isGone = try await !rowExists(
                    table: table.name, schema: schema, database: database, primaryKey: keys,
                    locator: locator.documentLocator, driver: session.driver
                )
            } else if !isGone, let writer {
                isGone = try await writer.matchingRowCount(
                    table: table.name,
                    schema: schema,
                    columns: locator.columnNames(of: columns),
                    columnTypes: RowWriteBatch.columnTypes(from: columnDetails),
                    row: locator.row
                ) == 0
            }
            guard isGone else {
                operationError = Self.rowNotDeleted
                return (false, true)
            }
            return (true, true)
        } catch RowChangeRefusal.rowNotFound {
            return (true, true)
        } catch RowChangeRefusal.notApplied {
            operationError = Self.rowNotDeleted
            return (false, true)
        } catch let refusal as RowChangeRefusal {
            operationError = SharedRowKey.error(for: refusal)
            return (false, false)
        } catch {
            operationError = ErrorClassifier.classify(
                error,
                context: ErrorContext(operation: "deleteRow", databaseType: databaseType, host: host)
            )
            return (false, false)
        }
    }

    func rowLocators(at indices: [Int]) -> [RowLocator]? {
        let located = indices.compactMap(rowLocator(forRowAt:))
        return located.count == indices.count ? located : nil
    }

    // MARK: - Export Sources

    var narrowsRows: Bool { hasActiveSearch || hasActiveFilters || sortState.isSorting }

    // Every row the browser's search, filter and sort pick, without the page's LIMIT. A driver that builds its own
    // reads has no SQL to re-run, so it exports the whole table instead. The literals are written for the export's own
    // connection when it runs.
    func exportSelect() -> ExportSelect? {
        guard let table, let current = session?.driver, !(current is any DriverQueryBuilding) else { return nil }
        let name = table.name
        let schema = schema
        let database = database
        let type = databaseType
        let filters = filters
        let logicMode = filterLogicMode
        let columns = columnDetails
        let searchText = hasActiveSearch ? activeSearchText : nil
        let searchColumns = searchableColumns()
        let sortState = sortState
        return ExportSelect(relation: ExportRelation(table: name, schema: schema)) { driver, added in
            SQLBuilder.buildExportSelect(
                table: name, schema: schema, database: database, type: type,
                filters: filters, logicMode: logicMode, columns: columns,
                session: driver.settledLexicalFacts,
                searchText: searchText, searchColumns: searchColumns,
                sortState: sortState, adding: added
            )
        }
    }

    // Rows with a key are read again in full, bytes and long values included; the rest export what the page holds. So
    // do all of them while the session holds a transaction: the export's own connection cannot see its changes.
    func selectedRowsExportSource(
        _ indices: [Int],
        readsAgain: Bool = true
    ) throws(ClipboardExporter.IncompleteValues) -> ExportScopeOption.Source {
        if readsAgain, let table, let driver = session?.driver, databaseType.speaksSQL, !(driver is any DriverQueryBuilding),
           let locators = rowLocators(at: indices) {
            let keys = locators.compactMap(\.keyValues).filter { !$0.isEmpty }
            if !keys.isEmpty, keys.count == locators.count,
               keys.allSatisfy({ SharedRowKey.unreadableKeyError(key: $0, type: databaseType) == nil }) {
                return .query(Self.rowsSelect(
                    table: table.name, schema: schema, database: database, type: databaseType,
                    keys: keys, columns: columnDetails
                ))
            }
        }
        let picked = indices.map(row(at:))
        return .rows(try ExportRowSet(columns: columns, cells: picked.map(\.cells), valueTypes: picked.map(\.valueTypes)))
    }

    // Each key's literal is written with the escaping of the connection that runs the read, so a key like `a\b` names
    // the same row there whatever the window's session reads backslashes as.
    nonisolated static func rowsSelect(
        table: String,
        schema: String?,
        database: String?,
        type: DatabaseType,
        keys: [[(column: String, value: String)]],
        columns: [ColumnInfo]
    ) -> ExportSelect {
        ExportSelect(relation: ExportRelation(table: table, schema: schema)) { driver, added in
            SQLBuilder.buildRowsSelect(
                table: table, schema: schema, database: database, type: type, keys: keys, columns: columns, driver: driver,
                adding: added
            )
        }
    }

    func cells(at index: Int) -> [Cell] {
        row(at: index).cells
    }

    func row(at index: Int) -> Row {
        let rows = window.rows
        return rows.indices.contains(index) ? rows[index] : Row(cells: [])
    }

    func rowLocator(forRowAt index: Int) -> RowLocator? {
        let rows = window.rows
        guard rows.indices.contains(index) else { return nil }
        return RowLocator.locate(
            cells: rows[index].cells, columns: columns, columnDetails: columnDetails, identity: rowIdentity,
            databaseType: databaseType, documentLocator: rows[index].locator
        )
    }

    // Where an open row is on the page that replaced the one it was opened from. A table without a key gives it no
    // locator, so there it is found by its values. The same key in another schema or database names another row.
    func index(ofRowIn detail: RowDetailViewModel) -> Int? {
        guard detail.schema == schema, detail.database == database else { return nil }
        let rows = window.rows
        if let locator = detail.currentLocator {
            return rows.indices.first { rowLocator(forRowAt: $0)?.locatesSameRow(as: locator) == true }
        }
        guard detail.rows.indices.contains(detail.currentIndex) else { return nil }
        let values = detail.rows[detail.currentIndex].legacyValues
        return rows.firstIndex { $0.legacyValues == values }
    }

    // MARK: - Lazy Cell Loading

    private func rowExists(
        table: String,
        schema: String?,
        database: String?,
        primaryKey: [(column: String, value: String)],
        locator: String?,
        driver: any DatabaseDriver
    ) async throws -> Bool {
        let components = primaryKey.map { PrimaryKeyComponent(column: $0.column, value: $0.value) }
        let ref = CellRef(table: table, column: components[0].column, primaryKey: components, locator: locator)
        do {
            _ = try await readValue(
                driver: driver, ref: ref, databaseType: databaseType, schema: schema, database: database, ofOneRow: false
            )
            return true
        } catch CellLookupError.rowNotFound {
            return false
        }
    }

    // The caller passes the schema and database its rows came from: a switch while a read is in flight must not move it.
    func loadFullValue(
        driver: DatabaseDriver, ref: CellRef, databaseType: DatabaseType, schema: String?, database: String? = nil
    ) async throws -> String? {
        try await readValue(
            driver: driver, ref: ref, databaseType: databaseType, schema: schema, database: database, ofOneRow: true
        )
    }

    // A full value is read only from a key that names one row; whether a deleted row is still there is not.
    private func readValue(
        driver: DatabaseDriver, ref: CellRef, databaseType: DatabaseType, schema: String?, database: String?,
        ofOneRow: Bool
    ) async throws -> String? {
        let key = ref.primaryKey.map { (column: $0.column, value: $0.value) }
        if let unreadable = SharedRowKey.unreadableKeyError(key: key, type: databaseType) {
            throw unreadable
        }
        if let builder = driver as? any DriverQueryBuilding {
            return try await builder.storedValue(
                table: ref.table,
                schema: schema,
                column: ref.column,
                key: key,
                locator: ref.locator
            )
        }
        let table = SQLBuilder.qualifiedIdentifier(table: ref.table, schema: schema, database: database, for: databaseType)
        let predicate = SQLBuilder.keyPredicate(
            key,
            columns: columnDetails,
            type: databaseType,
            driver: driver,
            uniqueIn: ofOneRow ? table : nil
        )
        let column = SQLBuilder.quoteIdentifier(ref.column, for: databaseType)
        let query: String
        switch databaseType {
        case .mssql:
            query = "SELECT TOP 1 \(column) FROM \(table) WHERE \(predicate)"
        case .oracle:
            query = SQLBuilder.leadingRows(
                "SELECT \(column) FROM \(table) WHERE \(predicate)", limit: 1, type: .oracle,
                oracleRelease: SQLBuilder.oracleRelease(of: driver)
            )
        default:
            query = "SELECT \(column) FROM \(table) WHERE \(predicate) LIMIT 1"
        }

        let result = try await driver.execute(query: query)
        guard let row = result.rows.first else { throw CellLookupError.rowNotFound }
        return row.first ?? nil
    }

    nonisolated static func canComplete(_ cells: [Cell]) -> Bool {
        cells.allSatisfy { cell in
            switch cell {
            case .null, .text: true
            case .truncatedText(_, _, let ref): ref != nil
            case .binary: false
            }
        }
    }

    func completeRows(_ rows: [[Cell]], driver: any DatabaseDriver) async throws -> [[Cell]] {
        let pendingBytes = rows.joined().reduce(0) { total, cell in
            guard case .truncatedText(_, let bytes, _?) = cell else { return total }
            return total + bytes
        }
        guard Self.exportFits(
            pendingBytes: pendingBytes,
            availableBytes: MemoryPressureMonitor.shared.availableMemoryBytes()
        ) else {
            throw ClipboardExporter.TooLarge()
        }
        let schema = schema
        let database = database
        var complete: [[Cell]] = []
        complete.reserveCapacity(rows.count)
        for cells in rows {
            var row = cells
            for (index, cell) in cells.enumerated() {
                guard case .truncatedText(_, _, let ref?) = cell else { continue }
                try Task.checkCancellation()
                let value = try await loadFullValue(
                    driver: driver, ref: ref, databaseType: databaseType, schema: schema, database: database
                )
                row[index] = value.map(Cell.text) ?? .null
            }
            complete.append(row)
        }
        return complete
    }

    // The full values, the export text and the pasteboard's copy of it are all held at once.
    nonisolated static func exportFits(pendingBytes: Int, availableBytes: Int) -> Bool {
        guard pendingBytes > 0, availableBytes > 0 else { return true }
        let (copies, overflow) = pendingBytes.multipliedReportingOverflow(by: 4)
        return !overflow && availableBytes - exportMemoryMarginBytes > copies
    }

    private nonisolated static let exportMemoryMarginBytes = 64 * 1_024 * 1_024

    // MARK: - Memory Pressure

    nonisolated func handlePressure(_ level: MemoryPressureMonitor.Level) async {
        await MainActor.run {
            switch level {
            case .normal:
                break
            case .warning:
                Self.logger.warning("Memory pressure warning: shrinking window to 100 rows")
                self.buffer.shrink(to: 100)
                self.selection.clearRows()
                self.pageWasTrimmed = true
                if !self.buffer.isEmpty {
                    self.memoryWarning = String(localized: "Results trimmed due to memory pressure.")
                }
            case .critical:
                Self.logger.error("Memory pressure critical: shrinking window to 50 rows and cancelling")
                self.buffer.shrink(to: 50)
                self.selection.clearRows()
                self.pageWasTrimmed = true
                self.fetchTask?.cancel()
                self.memoryWarning = String(localized: "Results trimmed due to memory pressure.")
            }
        }
    }

    func handleSystemMemoryWarning() async {
        guard !buffer.isEmpty else { return }
        Self.logger.warning("System memory warning: shrinking window from \(self.buffer.count) rows")
        await handlePressure(.warning)
    }

    func dismissMemoryWarning() {
        memoryWarning = nil
    }

    // MARK: - Streaming (Internal)

    private func loadPage(
        options: StreamOptions,
        startedAt start: Date,
        keepsRows: Bool = false,
        generation: Int,
        stream makeStream: @escaping @Sendable (StreamOptions) -> AsyncThrowingStream<StreamElement, Error>
    ) async {
        fetchTask?.cancel()
        phase = .loading
        if keepsRows {
            buffer.beginReplacing()
        } else {
            buffer.reset()
        }
        pageEndedOnItsOwn = false
        pageWasTrimmed = false
        // The notice belongs to the page that was trimmed, not to the empty result of a later load.
        memoryWarning = nil

        let task = Task { [weak self] in
            guard let self else { return }
            do {
                for try await element in makeStream(options) {
                    if Task.isCancelled { break }
                    self.buffer.apply(element)
                }
                guard self.isCurrent(generation) else { return }
                self.buffer.flush()
                // Stopped before a row came, it says nothing about the rows on screen.
                if !Task.isCancelled { self.buffer.finishReplacing() }
                self.executionTime = Date().timeIntervalSince(start)
                self.pageEndedOnItsOwn = !Task.isCancelled && self.buffer.truncation == nil && !self.pageWasTrimmed
                if let reason = self.buffer.truncation {
                    self.phase = .truncated(reason: reason)
                } else if case .loading = self.phase {
                    self.phase = .loaded
                }
            } catch {
                guard self.isCurrent(generation) else { return }
                self.buffer.flush()
                self.phase = .error(self.classify(error: error))
            }
        }
        fetchTask = task
        await task.value
    }

    func cancel() {
        keyReadTask?.cancel()
        fetchTask?.cancel()
        buffer.cancelFlush()
        searchTask?.cancel()
        searchTask = nil
    }

    private func classify(error: Error) -> AppError {
        let context = ErrorContext(operation: "loadPage", databaseType: databaseType)
        return ErrorClassifier.classify(error, context: context)
    }
}
