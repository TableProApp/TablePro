import os
import SwiftUI
import TableProDatabase
import TableProModels

struct StructureView: View {
    @Environment(ConnectionCoordinator.self) private var coordinator
    let table: TableInfo
    let databaseType: DatabaseType
    let schema: String?
    let database: String?

    private static let logger = Logger(subsystem: "com.TablePro", category: "StructureView")

    enum Tab: String, CaseIterable {
        case columns = "Columns"
        case indexes = "Indexes"
        case foreignKeys = "Foreign Keys"

        var displayName: LocalizedStringResource {
            switch self {
            case .columns: LocalizedStringResource("Columns")
            case .indexes: LocalizedStringResource("Indexes")
            case .foreignKeys: LocalizedStringResource("Foreign Keys")
            }
        }
    }

    @State private var selectedTab: Tab = .columns
    @State private var columns: [ColumnInfo] = []
    @State private var indexes: [IndexInfo] = []
    @State private var foreignKeys: [ForeignKeyRow] = []
    @State private var isLoading = true
    @State private var appError: AppError?

    var body: some View {
        Group {
            if isLoading {
                ProgressView("Loading structure...")
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else if let appError {
                // Over a lost session the banner has the way back.
                ErrorView(error: appError, onRetry: coordinator.isLost ? nil : { await loadStructure() })
            } else {
                switch selectedTab {
                case .columns:
                    columnsTab
                case .indexes:
                    indexesTab
                case .foreignKeys:
                    foreignKeysTab
                }
            }
        }
        .topSafeAreaBar(spacing: nil) {
            Picker("Section", selection: $selectedTab) {
                ForEach(Tab.allCases, id: \.self) { tab in
                    Text(tab.displayName).tag(tab)
                }
            }
            .pickerStyle(.segmented)
            .padding(.horizontal)
            .padding(.vertical, 8)
        }
        .navigationTitle(table.name)
        .navigationBarTitleDisplayMode(.inline)
        .refreshable {
            // A lost session keeps what was read, and the one its redial lands reads again.
            if coordinator.isLost {
                await coordinator.reconnect()
            } else {
                await loadStructure()
            }
        }
        .task { await loadStructure() }
        .onChange(of: coordinator.session.map { ObjectIdentifier($0.driver) }) { _, driver in
            guard driver != nil else { return }
            Task { await loadStructure() }
        }
    }

    // MARK: - Columns Tab

    private var columnsTab: some View {
        Group {
            if columns.isEmpty {
                ContentUnavailableView(
                    "No Columns",
                    systemImage: "rectangle.split.3x1",
                    description: Text("This table has no columns to show.")
                )
            } else {
                columnList
            }
        }
    }

    private var columnList: some View {
        List {
            ForEach(columns) { column in
                VStack(alignment: .leading, spacing: 6) {
                    HStack {
                        Text(column.name)
                            .font(.body)
                            .fontWeight(.semibold)

                        Spacer()

                        MetadataBadge(column.typeName)
                    }

                    HStack(spacing: 8) {
                        if column.isPrimaryKey {
                            HStack(spacing: 3) {
                                Image(systemName: "key.fill")
                                    .font(.caption2)
                                    .foregroundStyle(.orange)
                                Text("Primary Key")
                                    .font(.caption2)
                                    .foregroundStyle(.orange)
                            }
                        }

                        if column.isNullable {
                            Text("Nullable")
                                .font(.caption2)
                                .foregroundStyle(.secondary)
                        }

                        if let defaultValue = column.defaultValue {
                            Text("Default: \(defaultValue)")
                                .font(.caption2)
                                .foregroundStyle(.secondary)
                        }
                    }
                }
                .padding(.vertical, 2)
            }
        }
        .listStyle(.insetGrouped)
    }

    // MARK: - Indexes Tab

    private var indexesTab: some View {
        Group {
            if indexes.isEmpty {
                ContentUnavailableView(
                    "No Indexes",
                    systemImage: "list.number",
                    description: Text("This table has no indexes.")
                )
            } else {
                List {
                    ForEach(indexes, id: \.name) { index in
                        VStack(alignment: .leading, spacing: 6) {
                            HStack {
                                Text(index.name)
                                    .font(.body)
                                    .fontWeight(.semibold)

                                Spacer()

                                if index.isPrimary {
                                    MetadataBadge(String(localized: "Primary"))
                                }

                                if index.isUnique && !index.isPrimary {
                                    MetadataBadge(String(localized: "Unique"))
                                }

                                if !index.type.isEmpty {
                                    MetadataBadge(index.type)
                                }
                            }

                            Text(index.columns.joined(separator: ", "))
                                .font(.caption)
                                .foregroundStyle(.secondary)

                            if !index.includedColumns.isEmpty {
                                Text(verbatim: "INCLUDE (\(index.includedColumns.joined(separator: ", ")))")
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                            }

                            if let whereClause = index.whereClause, !whereClause.isEmpty {
                                Text(verbatim: "WHERE \(whereClause)")
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                            }
                        }
                        .padding(.vertical, 2)
                    }
                }
                .listStyle(.insetGrouped)
            }
        }
    }

    // MARK: - Foreign Keys Tab

    private var foreignKeysTab: some View {
        Group {
            if foreignKeys.isEmpty {
                ContentUnavailableView(
                    "No Foreign Keys",
                    systemImage: "arrow.triangle.branch",
                    description: Text("This table has no foreign key relationships.")
                )
            } else {
                List {
                    ForEach(foreignKeys) { key in
                        let fk = key.pairs[0]
                        VStack(alignment: .leading, spacing: 6) {
                            Text(fk.name)
                                .font(.body)
                                .fontWeight(.semibold)

                            Text(verbatim: key.reference)
                                .font(.subheadline)
                                .foregroundStyle(.secondary)

                            HStack(spacing: 12) {
                                if !fk.onDelete.isEmpty,
                                   fk.onDelete.uppercased() != "NO ACTION"
                                {
                                    Text("ON DELETE \(fk.onDelete)")
                                        .font(.caption2)
                                        .foregroundStyle(.secondary)
                                }

                                if !fk.onUpdate.isEmpty,
                                   fk.onUpdate.uppercased() != "NO ACTION"
                                {
                                    Text("ON UPDATE \(fk.onUpdate)")
                                        .font(.caption2)
                                        .foregroundStyle(.secondary)
                                }
                            }
                        }
                        .padding(.vertical, 2)
                    }
                }
                .listStyle(.insetGrouped)
            }
        }
    }

    // MARK: - Data Loading

    private func loadStructure() async {
        guard let session = coordinator.session else {
            appError = AppError(
                category: .config,
                title: String(localized: "Not Connected"),
                message: String(localized: "No active database session."),
                recovery: String(localized: "Reconnect and try again."),
                underlying: nil
            )
            isLoading = false
            return
        }

        isLoading = true
        appError = nil

        do {
            async let fetchedColumns = session.driver.fetchColumns(table: table.name, schema: schema, database: database)
            async let fetchedIndexes = session.driver.fetchIndexes(table: table.name, schema: schema, database: database)
            async let fetchedForeignKeys = session.driver.fetchForeignKeys(
                table: table.name, schema: schema, database: database
            )

            self.columns = try await fetchedColumns
            self.indexes = try await fetchedIndexes
            self.foreignKeys = ForeignKeyReference.keys(in: try await fetchedForeignKeys).map(ForeignKeyRow.init)

            Self.logger.debug("Loaded structure for \(table.name, privacy: .private(mask: .hash)): \(columns.count) columns, \(indexes.count) indexes, \(foreignKeys.count) foreign keys")
        } catch {
            let context = ErrorContext(
                operation: "loadStructure",
                databaseType: databaseType
            )
            appError = ErrorClassifier.classify(error, context: context)
        }

        isLoading = false
        // With autocommit off, a MySQL read opens a transaction.
        await coordinator.refreshTransaction()
    }

    // Drivers report a composite key as one row per column pair, all under the key's name.
    nonisolated struct ForeignKeyRow: Identifiable {
        let pairs: [ForeignKeyInfo]

        var id: [String?] { [pairs[0].referencedSchema, pairs[0].referencedTable, pairs[0].name] }

        var reference: String {
            let first = pairs[0]
            guard pairs.count > 1 else {
                return "\(first.column) \u{2192} \(first.referencedTable).\(first.referencedColumn)"
            }
            let columns = pairs.map(\.column).joined(separator: ", ")
            let referenced = pairs.map(\.referencedColumn).joined(separator: ", ")
            return "\(columns) \u{2192} \(first.referencedTable) (\(referenced))"
        }
    }
}
