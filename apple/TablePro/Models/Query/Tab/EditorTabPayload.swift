//
//  EditorTabPayload.swift
//  TablePro
//
//  Payload for identifying the content of a native window tab.
//  Used with WindowGroup(for:) to create native macOS window tabs.
//

import Foundation
import TableProUtilities

/// Declares the intent behind creating a new window tab.
internal enum TabIntent: String, Codable, Hashable {
    /// Open a specific tab with content (table, query with SQL, create-table, etc.)
    case openContent
    /// Create a new empty query tab (Cmd+T, native "+" button, toolbar "+")
    case newEmptyTab
    /// First window for a connection — restore tabs from disk or create default
    case restoreOrDefault
}

/// Payload passed to each native window tab to identify what content it should display.
/// Each window-tab receives this at creation time via `openWindow(id:value:)`.
internal struct EditorTabPayload: Codable, Hashable {
    /// Unique identifier for this window-tab (ensures openWindow always creates a new window)
    internal let id: UUID
    /// The connection this tab belongs to
    internal let connectionId: UUID
    /// What type of content to display
    internal let tabType: TabType
    /// Table name (for .table tabs)
    internal let tableName: String?
    /// Database context (for multi-database connections)
    internal let databaseName: String?
    /// Schema context (for multi-schema connections, e.g. PostgreSQL)
    internal let schemaName: String?
    /// Initial SQL query (for .query tabs opened from files)
    internal let initialQuery: String?
    /// Whether this tab displays a database view (read-only)
    internal let isView: Bool
    /// The object's own kind, which decides which structure edits the tab may offer. Carried beside
    /// `isView` because that Bool cannot say which of seven kinds the object is. (#2726)
    internal let objectType: TableInfo.TableType?
    internal let isTemporary: Bool
    /// Whether to show the structure view instead of data (for "Show Structure" context menu)
    internal let showStructure: Bool
    /// Whether to skip automatic query execution (used for restored tabs that should lazy-load)
    internal let skipAutoExecute: Bool
    /// Whether this tab is a preview (temporary) tab
    internal let isPreview: Bool
    /// Whether this open must get a tab of its own, even when the table already has one.
    /// Carries "Open in New Tab" all the way to tab creation, which re-checks for a duplicate.
    internal let forcesNewTab: Bool
    /// Initial filter state (for FK navigation — pre-applies a WHERE filter)
    internal let initialFilterState: TabFilterState?
    /// Source file URL for .sql files opened from disk (used for deduplication)
    internal let sourceFileURL: URL?
    internal let sourceFileStamp: FileStamp?
    internal let sourceFileEncoding: FileTextEncoding?
    internal let teamOrigin: TeamQueryOrigin?
    /// Schema key for ER diagram tabs
    internal let erDiagramSchemaKey: String?
    /// The routine or trigger a .objectSource tab shows
    internal let objectRef: DatabaseObjectRef?
    internal let versionHistorySubject: VersionHistorySubject?
    /// Tab title (for restoring persisted tabs with their original names)
    internal let tabTitle: String?
    /// The intent behind creating this tab
    internal let intent: TabIntent

    private enum CodingKeys: String, CodingKey {
        case id, connectionId, tabType, tableName, databaseName, schemaName
        case initialQuery, isView, objectType, isTemporary, showStructure, skipAutoExecute, isPreview
        case forcesNewTab
        case tabTitle
        case initialFilterState, sourceFileURL, sourceFileStamp, sourceFileEncoding, teamOrigin
        case erDiagramSchemaKey, objectRef, versionHistorySubject, intent
        // Legacy key for backward decoding only
        case isNewTab
    }

    internal init(
        id: UUID = UUID(),
        connectionId: UUID,
        tabType: TabType = .query,
        tableName: String? = nil,
        databaseName: String? = nil,
        schemaName: String? = nil,
        initialQuery: String? = nil,
        isView: Bool = false,
        objectType: TableInfo.TableType? = nil,
        isTemporary: Bool = false,
        showStructure: Bool = false,
        skipAutoExecute: Bool = false,
        isPreview: Bool = false,
        forcesNewTab: Bool = false,
        initialFilterState: TabFilterState? = nil,
        sourceFileURL: URL? = nil,
        sourceFileStamp: FileStamp? = nil,
        sourceFileEncoding: FileTextEncoding? = nil,
        teamOrigin: TeamQueryOrigin? = nil,
        erDiagramSchemaKey: String? = nil,
        objectRef: DatabaseObjectRef? = nil,
        versionHistorySubject: VersionHistorySubject? = nil,
        tabTitle: String? = nil,
        intent: TabIntent = .openContent
    ) {
        self.id = id
        self.connectionId = connectionId
        self.tabType = tabType
        self.tableName = tableName
        self.databaseName = databaseName
        self.schemaName = schemaName
        self.initialQuery = initialQuery
        self.isView = isView
        self.objectType = objectType
        self.isTemporary = isTemporary
        self.showStructure = showStructure
        self.skipAutoExecute = skipAutoExecute
        self.isPreview = isPreview
        self.forcesNewTab = forcesNewTab
        self.initialFilterState = initialFilterState
        self.sourceFileURL = sourceFileURL
        self.sourceFileStamp = sourceFileStamp
        self.sourceFileEncoding = sourceFileEncoding
        self.teamOrigin = teamOrigin
        self.erDiagramSchemaKey = erDiagramSchemaKey
        self.objectRef = objectRef
        self.versionHistorySubject = versionHistorySubject
        self.tabTitle = tabTitle
        self.intent = intent
    }

    internal init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        id = try container.decode(UUID.self, forKey: .id)
        connectionId = try container.decode(UUID.self, forKey: .connectionId)
        tabType = try container.decode(TabType.self, forKey: .tabType)
        tableName = try container.decodeIfPresent(String.self, forKey: .tableName)
        databaseName = try container.decodeIfPresent(String.self, forKey: .databaseName)
        schemaName = try container.decodeIfPresent(String.self, forKey: .schemaName)
        initialQuery = try container.decodeIfPresent(String.self, forKey: .initialQuery)
        isView = try container.decodeIfPresent(Bool.self, forKey: .isView) ?? false
        /// A raw String, so a spelling a newer build invents decodes to nil rather than throwing and
        /// losing the whole payload.
        objectType = try container.decodeIfPresent(String.self, forKey: .objectType)
            .flatMap(TableInfo.TableType.init(rawValue:))
        isTemporary = try container.decodeIfPresent(Bool.self, forKey: .isTemporary) ?? false
        showStructure = try container.decodeIfPresent(Bool.self, forKey: .showStructure) ?? false
        skipAutoExecute = try container.decodeIfPresent(Bool.self, forKey: .skipAutoExecute) ?? false
        isPreview = try container.decodeIfPresent(Bool.self, forKey: .isPreview) ?? false
        forcesNewTab = try container.decodeIfPresent(Bool.self, forKey: .forcesNewTab) ?? false
        initialFilterState = try container.decodeIfPresent(TabFilterState.self, forKey: .initialFilterState)
        sourceFileURL = try container.decodeIfPresent(URL.self, forKey: .sourceFileURL)
        sourceFileStamp = try container.decodeIfPresent(FileStamp.self, forKey: .sourceFileStamp)
        sourceFileEncoding = try container.decodeIfPresent(FileTextEncoding.self, forKey: .sourceFileEncoding)
        teamOrigin = try container.decodeIfPresent(TeamQueryOrigin.self, forKey: .teamOrigin)
        erDiagramSchemaKey = try container.decodeIfPresent(String.self, forKey: .erDiagramSchemaKey)
        objectRef = try container.decodeIfPresent(DatabaseObjectRef.self, forKey: .objectRef)
        versionHistorySubject = try container.decodeIfPresent(VersionHistorySubject.self, forKey: .versionHistorySubject)
        tabTitle = try container.decodeIfPresent(String.self, forKey: .tabTitle)
        if let decodedIntent = try container.decodeIfPresent(TabIntent.self, forKey: .intent) {
            intent = decodedIntent
        } else {
            let legacyNewTab = try container.decodeIfPresent(Bool.self, forKey: .isNewTab) ?? false
            intent = legacyNewTab ? .newEmptyTab : .openContent
        }
    }

    internal func encode(to encoder: Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encode(id, forKey: .id)
        try container.encode(connectionId, forKey: .connectionId)
        try container.encode(tabType, forKey: .tabType)
        try container.encodeIfPresent(tableName, forKey: .tableName)
        try container.encodeIfPresent(databaseName, forKey: .databaseName)
        try container.encodeIfPresent(schemaName, forKey: .schemaName)
        try container.encodeIfPresent(initialQuery, forKey: .initialQuery)
        try container.encode(isView, forKey: .isView)
        try container.encodeIfPresent(objectType?.rawValue, forKey: .objectType)
        try container.encode(isTemporary, forKey: .isTemporary)
        try container.encode(showStructure, forKey: .showStructure)
        try container.encode(skipAutoExecute, forKey: .skipAutoExecute)
        try container.encode(isPreview, forKey: .isPreview)
        try container.encode(forcesNewTab, forKey: .forcesNewTab)
        try container.encodeIfPresent(initialFilterState, forKey: .initialFilterState)
        try container.encodeIfPresent(sourceFileURL, forKey: .sourceFileURL)
        try container.encodeIfPresent(sourceFileStamp, forKey: .sourceFileStamp)
        try container.encodeIfPresent(sourceFileEncoding, forKey: .sourceFileEncoding)
        try container.encodeIfPresent(teamOrigin, forKey: .teamOrigin)
        try container.encodeIfPresent(erDiagramSchemaKey, forKey: .erDiagramSchemaKey)
        try container.encodeIfPresent(objectRef, forKey: .objectRef)
        try container.encodeIfPresent(versionHistorySubject, forKey: .versionHistorySubject)
        try container.encodeIfPresent(tabTitle, forKey: .tabTitle)
        try container.encode(intent, forKey: .intent)
    }

    /// Create a payload from a persisted QueryTab for restoration
    internal init(from tab: QueryTab, connectionId: UUID, skipAutoExecute: Bool = false) {
        self.id = UUID()
        self.connectionId = connectionId
        self.tabType = tab.tabType
        self.tableName = tab.tableContext.tableName
        self.databaseName = tab.tableContext.databaseName
        self.schemaName = tab.tableContext.schemaName
        self.initialQuery = tab.content.query
        self.isView = tab.tableContext.isView
        self.objectType = tab.tableContext.objectType
        self.isTemporary = tab.tableContext.isTemporary
        self.showStructure = tab.display.resultsViewMode == .structure
        self.skipAutoExecute = skipAutoExecute
        self.isPreview = false
        self.forcesNewTab = false
        self.initialFilterState = nil
        self.sourceFileURL = tab.content.sourceFileURL
        self.sourceFileStamp = nil
        self.sourceFileEncoding = nil
        self.teamOrigin = tab.content.teamOrigin
        self.erDiagramSchemaKey = tab.display.erDiagramSchemaKey
        self.objectRef = tab.display.objectRef
        self.versionHistorySubject = tab.display.versionHistorySubject
        self.tabTitle = tab.title
        self.intent = .openContent
    }
}
