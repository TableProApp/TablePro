//
//  PluginStatementContext.swift
//  TableProPluginKit
//

import Foundation

// Not `@frozen`, and every field is a `var` with a default, so a later field is additive.
public struct PluginStatementContext: Sendable, Equatable {
    // From an external origin, a driver that declares `PluginCapabilities.readOnlyStatements` runs the statement in
    // the engine's read-only mode and throws when the session state does not allow it. A scripting driver refuses
    // every write whatever the origin. A SQL driver runs an app statement marked this way as it is, a catalog read
    // among them: Safe Mode's Read-Only level is `enforcesReadOnly`.
    public var readOnly = false

    public var origin: PluginStatementOrigin = .app

    // The host already cut the text into the statement it approved, so the driver must not split it again.
    public var hostSplit = false

    // False when the approval did not cover dropping or emptying data.
    public var allowsDestructive = true

    // False when the statement may not run code on the server or reach its files.
    public var allowsServerCode = true

    // The host wrote it against the engine's own catalogs, so `execute(query:context:)` may run it where only built-in
    // functions, operators and relations resolve. Honoured for the app's own statements only.
    public var readsCatalog = false

    // How the engine lexes this session's text, so the driver binds and quotes as the server reads. Nil from a host
    // that does not say.
    public var lexicalFeatures: SQLLexicalFeatures?

    // The type the user gave each parameter, by position: `.text` and `.other` are written as strings, `.integer` and
    // `.decimal` as numbers, `.boolean` as TRUE or FALSE. Nil, or a nil entry, where none was given.
    public var parameterKinds: [PluginColumnKind?]?

    // The type of the column each parameter is written to or compared with, by position, as the target's driver names
    // it. Nil, or a nil entry, where the host does not know it.
    public var parameterTypeNames: [String?]?

    // Safe Mode is Read-Only for the connection. A driver that declares `PluginCapabilities.enforcesReadOnlyMode` runs
    // the statement in the engine's read-only mode whatever the origin, or throws.
    public var enforcesReadOnly = false

    // False when the host read the statement and found no call off the engine's built-in function list. At
    // `enforcesReadOnly`, a driver whose session holds a transaction or a lock the read-only mode would end runs such a
    // statement in it as it is, which Safe Mode's function check allows, and refuses any other.
    public var callsUnlistedFunction = true

    // Stop reading rows once the decoded rows pass this many bytes, keeping the row that crossed it, so the host sees
    // the limit was reached. Nil for no limit. The host sets it on reads only, since stopping a write cancels it.
    public var resultByteLimit: Int?

    // A statement the user wrote and can stop. A driver holds it back when a Stop lands before it starts. Cleanup the
    // host runs after a Stop never sets it, so it reaches the server whatever the task's cancellation.
    public var isUserStatement = false

    // The person typed the text, so its names mean what their session makes of them. The app writes its own from what the
    // catalog listed.
    public var isTyped = false

    // The host's own cleanup, such as the statements that put a session back after a write or a rollback to a
    // savepoint. A driver never aborts or holds it back for a Stop, even one that reaches it late.
    public var isHostCleanup = false

    // Files and folders the host itself picked for this statement, such as a backup's target. A driver that keeps its
    // engine from other files lets the statement reach these.
    public var hostChosenPaths: [String] = []

    // The grid tab whose rows this read fills, the id `buildBrowseQuery(...browse:)` was given for it. The host sets it
    // on that tab's own reads only, so a driver that keeps paging state per browse leaves it alone for the same text run
    // anywhere else: a query tab, History, an export, MCP. Nil for every such read.
    public var browse: UUID?

    // Set on a stream whose reader takes `PluginStreamHeader.valueTypeColumns`. Every other reader would take the added
    // columns for the statement's own.
    public var addsValueTypeColumns = false

    // Kept at its published signature: a defaulted parameter would replace its mangled symbol.
    @_disfavoredOverload
    public init() {}

    public init(enforcesReadOnly: Bool = false, resultByteLimit: Int? = nil) {
        self.enforcesReadOnly = enforcesReadOnly
        self.resultByteLimit = resultByteLimit
    }
}

public enum PluginStatementOrigin: Sendable, Equatable {
    case app
    // An MCP client, the AI assistant, AppleScript or Shortcuts.
    case external
}
