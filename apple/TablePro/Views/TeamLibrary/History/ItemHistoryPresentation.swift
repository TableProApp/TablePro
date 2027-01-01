//
//  ItemHistoryPresentation.swift
//  TablePro
//

import Foundation
import TableProFFI

// What follows an answer about an item's versions, besides its text.
internal enum ItemHistoryStep: Equatable {
    case none
    case accessAgain
    case loadAgain
    case review
    case conflict
    case signIn
    case approveDevice

    init(code: String) {
        switch code {
        case "sync.not_found", "sync.vault_role_required", "sync.team_library.not_writable": self = .accessAgain
        case "sync.changed", "sync.team_library.item_gone": self = .loadAgain
        case "sync.team_library.needs_approval": self = .review
        case "sync.team_library.in_conflict": self = .conflict
        case "sync.interactive_sign_in_required": self = .signIn
        case "sync.device_not_approved": self = .approveDevice
        default: self = .none
        }
    }

    // The sheet reads again on its own; the others are the person's to open.
    var button: String? {
        switch self {
        case .none, .accessAgain, .loadAgain: nil
        case .review: String(localized: "Review Changes…")
        case .conflict: String(localized: "Choose a Version…")
        case .signIn: String(localized: "Open Account Settings")
        case .approveDevice: String(localized: "Approve This Mac…")
        }
    }
}

internal struct ItemHistoryProblem: Equatable {
    let text: String
    let step: ItemHistoryStep
}

@MainActor
internal enum ItemHistoryPresentation {
    // MARK: - Names

    static func kindName(_ kind: TeamLibraryKindTag) -> String {
        switch kind {
        case .connection: String(localized: "Connection")
        case .query: String(localized: "Query")
        case .folder: String(localized: "Folder")
        }
    }

    static func symbolName(_ kind: TeamLibraryKindTag) -> String {
        switch kind {
        case .connection: "externaldrive"
        case .query: "text.alignleft"
        case .folder: "folder"
        }
    }

    static func recordKind(_ kind: TeamLibraryKindTag) -> String {
        switch kind {
        case .connection: "library_connection"
        case .query: "library_query"
        case .folder: "library_folder"
        }
    }

    static func name(of item: TeamLibraryItemInfo?) -> String? {
        guard let name = text("name", of: item)?.trimmingCharacters(in: .whitespacesAndNewlines), !name.isEmpty else { return nil }
        return TeamLibraryConflictText.name(name)
    }

    private static func text(_ member: String, of item: TeamLibraryItemInfo?) -> String? {
        members(of: item)?[member] as? String
    }

    private static func members(of item: TeamLibraryItemInfo?) -> [String: Any]? {
        item.flatMap { try? JSONSerialization.jsonObject(with: Data($0.fieldsJson.utf8)) as? [String: Any] }
    }

    // MARK: - A version

    static func date(of version: ItemVersionInfo) -> String {
        Date(timeIntervalSince1970: TimeInterval(version.writtenAtMs) / 1_000).formatted(date: .abbreviated, time: .shortened)
    }

    // The person comes last and the computer in quotes, so neither name reads as what the app says of this Mac.
    static func detail(of version: ItemVersionInfo) -> String {
        guard let person = version.writtenBy else { return String(localized: "Someone whose account was deleted") }
        let writer = TeamLibraryConflictText.name(VaultText.name(person))
        if version.thisDevice {
            return String(format: String(localized: "On this Mac, by %@", comment: "Who wrote a version"), writer)
        }
        guard let device = version.deviceName, !device.isEmpty else {
            return String(format: String(localized: "By %@", comment: "Who wrote a version"), writer)
        }
        return String(
            format: String(localized: "On “%1$@”, by %2$@", comment: "The name of a computer, then who wrote a version on it"),
            TeamLibraryConflictText.name(device),
            writer
        )
    }

    static func state(of version: ItemVersionInfo, isCurrent: Bool) -> String? {
        switch version.state {
        case .deleted: String(localized: "The item was deleted here.")
        case .unreadable: String(localized: "Can't be read on this Mac.")
        case .readable: isCurrent ? String(localized: "The vault has it like this now.") : nil
        }
    }

    // Instead of values, for a version that has none to show.
    static func explanation(of version: ItemVersionInfo) -> String? {
        switch version.state {
        case .deleted: String(localized: "Someone deleted the item at this point, and it came back later.")
        case .unreadable: String(localized: "This Mac has no key for this version, or a newer TablePro wrote it.")
        case .readable: nil
        }
    }

    // MARK: - What a restore changes

    // A deleted item comes back whole. So does a connection this Mac has no copy of: there is no address here to tell the
    // new one from.
    static func showsWhole(_ version: TeamLibraryItemInfo, current: TeamLibraryItemInfo?, isOnThisMac: Bool) -> Bool {
        current == nil || (version.kind == .connection && !isOnThisMac)
    }

    // An old copy of the vault's can't say what it has now.
    static func isCurrent(_ version: ItemVersionInfo, in read: ItemHistoryRead) -> Bool {
        guard !read.mayBeOld, let item = version.item, let current = read.info.current else { return false }
        return areAlike(current, restored(item, over: current))
    }

    // As the core puts a version back: what it doesn't know of the vault's copy stays when the version has none of it.
    private static func restored(_ version: TeamLibraryItemInfo, over current: TeamLibraryItemInfo?) -> TeamLibraryItemInfo {
        guard let held = members(of: current), var fields = members(of: version) else { return version }
        let known = TeamLibraryFieldConflictPresentation.knownOrder(of: recordKind(version.kind))
        let kept = held.filter { !known.contains($0.key) && fields[$0.key] == nil }
        guard !kept.isEmpty else { return version }
        fields.merge(kept) { own, _ in own }
        guard let data = try? JSONSerialization.data(withJSONObject: fields, options: [.sortedKeys, .withoutEscapingSlashes]),
              let json = String(bytes: data, encoding: .utf8)
        else { return version }
        var whole = version
        whole.fieldsJson = json
        return whole
    }

    static func areAlike(_ one: TeamLibraryItemInfo, _ other: TeamLibraryItemInfo) -> Bool {
        differences(one, other).isEmpty
    }

    private static func differences(_ one: TeamLibraryItemInfo, _ other: TeamLibraryItemInfo) -> [SyncApprovalItem.Row] {
        SyncApprovalPresentation.changes(
            kind: recordKind(other.kind), from: one.fieldsJson, to: other.fieldsJson, lookup: .none
        )
    }

    // Whether the question the person answered would read otherwise now.
    static func moved(from shown: ItemHistoryRead, to now: ItemHistoryRead, digest: String) -> Bool {
        switch (shown.info.current, now.info.current) {
        case (nil, nil): break
        case let (before?, after?) where areAlike(before, after): break
        default: return true
        }
        guard let version = now.info.versions.first(where: { $0.digest == digest }) else { return true }
        let askedPassword = shown.info.versions.first { $0.digest == digest }?.asksPassword == true
        return (now.info.unsentEdit && !shown.info.unsentEdit) || (version.asksPassword && !askedPassword)
    }

    static func heading(showsWhole: Bool) -> String {
        showsWhole ? String(localized: "What this version has") : String(localized: "What restoring changes")
    }

    // The review's own rows, so a restore asks about a connection in the same words and leaves nothing out. With
    // `everyField`, as the question asks, what a connection's version sets shows whether it changes or not.
    static func rows(
        _ version: TeamLibraryItemInfo,
        current: TeamLibraryItemInfo?,
        isOnThisMac: Bool,
        lookup: SyncApprovalLookup,
        everyField: Bool = false,
        nameOf: (TeamLibraryKindTag, String) -> String?
    ) -> [SyncApprovalItem.Row] {
        let whole = showsWhole(version, current: current, isOnThisMac: isOnThisMac)
        let kind = recordKind(version.kind)
        let rows = SyncApprovalPresentation.changes(
            kind: kind,
            from: whole ? nil : current?.fieldsJson,
            to: restored(version, over: current).fieldsJson,
            lookup: lookup,
            everyField: everyField && version.kind == .connection
        )
        guard version.kind != .connection else { return rows }
        return TeamLibraryFieldConflictPresentation.ordered(rows.map { String($0.id.dropFirst()) }, kind: kind)
            .compactMap { field in rows.first { $0.id == "/" + field }.map { (field, $0) } }
            .filter { field, _ in !whole || field != "sort_order" }
            .map { field, row in
                var row = field == "query"
                    ? SyncApprovalItem.Row(
                        id: row.id, label: row.label, from: whole ? nil : sql(of: current), to: sql(of: version)
                    )
                    : named(row, nameOf: nameOf)
                row.label = TeamLibraryFieldConflictPresentation.label(of: field, kind: kind)
                return row
            }
    }

    private static func sql(of item: TeamLibraryItemInfo?) -> SyncApprovalItem.Value {
        guard let text = text("query", of: item) else { return .notSet }
        return text.isEmpty ? .empty : .code(TeamLibraryConflictText.visible(text, keepingLineBreaks: true))
    }

    // An item whose folder is gone comes back at the top level. A query keeps the id of a connection that is gone.
    private static func named(
        _ row: SyncApprovalItem.Row,
        nameOf: (TeamLibraryKindTag, String) -> String?
    ) -> SyncApprovalItem.Row {
        let kind: TeamLibraryKindTag
        switch row.id {
        case "/folder_client_id", "/parent_client_id": kind = .folder
        case "/connection_client_id": kind = .connection
        default: return row
        }
        func shown(_ value: SyncApprovalItem.Value) -> SyncApprovalItem.Value {
            guard case .text(let id) = value else { return value }
            if let name = nameOf(kind, id) { return .text(TeamLibraryConflictText.name(name)) }
            return kind == .folder ? .notSet : value
        }
        let from = row.from.map(shown)
        let to = shown(row.to)
        return SyncApprovalItem.Row(
            id: row.id, label: row.label, from: from, to: to, changedOutOfSight: from == to, leavesOut: row.leavesOut
        )
    }

    // What the person reads before a restore, besides what it changes.
    static func notes(
        _ version: ItemVersionInfo,
        in read: ItemHistoryRead,
        vaultID: String,
        waiting: [RecordApprovalInfo]
    ) -> [String] {
        var notes: [String] = []
        if read.mayBeOld {
            notes.append(mayBeOld)
        }
        if version.asksPassword {
            notes.append(String(localized: "Its password doesn't come back with it. Someone has to type it again."))
        }
        if read.info.unsentEdit {
            notes.append(String(localized: "Your change on this Mac that isn't sent yet is dropped."))
        }
        if let item = version.item, keepsOwnValues(read) || waiting.contains(where: {
            $0.record.scope == vaultID && $0.record.kind == recordKind(item.kind)
                && $0.record.recordId.caseInsensitiveCompare(item.id) == .orderedSame
        }) {
            notes.append(String(localized: """
                Changes to this item wait for your approval, or this Mac kept its own values. Restoring answers only the ones it \
                changes: what this version has there applies on this Mac too.
                """))
        }
        return notes
    }

    // A value refused earlier is in no list, and only tells this Mac's copy from the vault's. An unsent edit does too, and
    // has its own note.
    private static func keepsOwnValues(_ read: ItemHistoryRead) -> Bool {
        guard let local = read.local, let current = read.info.current, !read.info.unsentEdit else { return false }
        return differences(current, local).contains { SyncApprovalPresentation.reachesThisMac($0.id) }
    }

    static var mayBeOld: String {
        String(localized: "The last sync didn't finish, so the vault's copy on this Mac may be out of date.")
    }

    static func question(name: String) -> String {
        String(format: String(localized: "Restore This Version of “%@”?"), name)
    }

    static func consequence(vault: String, isDeleted: Bool) -> String {
        isDeleted
            ? String(format: String(localized: "It comes back to %@ for everyone in it."), vault)
            : String(
                format: String(localized: "It replaces the one in %@ for everyone in it. The one there now stays in the history."),
                vault
            )
    }

    // Nil for a conflict, which goes on to its own question.
    static func outcome(of result: TeamLibraryPublishResult) -> String? {
        switch result {
        case .unchanged:
            return String(localized: "The vault already has it like this.")
        case .published, .publishedWithoutPasswords:
            return String(localized: "The version is restored.")
        case .queued(.offline):
            return String(localized: "The version is restored on this Mac. The vault gets it once this Mac is online.")
        case .queued(let failure):
            return String(
                format: String(localized: "The version is restored on this Mac, and the vault doesn't have it yet. %@"),
                TeamLibraryPublishing.failureText(failure)
            )
        case .conflicts:
            return nil
        }
    }

    // MARK: - Clearing

    static func clearQuestion(name: String) -> String {
        String(format: String(localized: "Clear the History of “%@”?"), name)
    }

    static func clearConsequence(of kind: TeamLibraryKindTag, isDeleted: Bool, vault: String) -> String {
        var parts = [
            String(
                format: String(localized: "Its earlier versions are deleted for everyone in %@. This can't be undone."),
                vault
            ),
            isDeleted
                ? String(localized: "The item stays deleted and can't come back. Computers that had it still keep its last version.")
                : String(localized: "The item itself stays as it is."),
        ]
        switch kind {
        case .query:
            parts.append(String(localized: """
                If a password was ever in the query, change that password too: someone may have copied it.
                """))
        case .connection:
            parts.append(String(localized: """
                If a password was ever typed into its URL or a command, change that password too: someone may have copied it.
                """))
        case .folder:
            break
        }
        return parts.joined(separator: " ")
    }

    static func clearVaultConsequence(vault: String) -> String {
        [
            String(
                format: String(localized: """
                    The earlier versions of every item in %@, deleted ones too, are deleted for everyone. This can't be undone.
                    """),
                vault
            ),
            String(localized: """
                The items stay as they are, and deleted ones can't come back. Computers that had a deleted item still keep its last \
                version.
                """),
            String(localized: """
                If a password was ever typed into a query, a URL or a command, change that password too: someone may have copied it.
                """),
        ].joined(separator: " ")
    }

    static var cleared: String { String(localized: "The history is cleared.") }

    // MARK: - Failures

    // Nil for a cancel, which shows nothing.
    static func problem(_ error: any Error) -> ItemHistoryProblem? {
        if let failure = error as? TeamLibraryFailure {
            return ItemHistoryProblem(text: TeamLibraryPublishing.failureText(failure), step: .none)
        }
        guard case .Failed(let info)? = error as? CoreError, StepUpChallenge(error) == nil else {
            return TeamKeysFailureText.message(error).map { ItemHistoryProblem(text: $0, step: .none) }
        }
        return ItemHistoryProblem(
            text: text(code: info.code) ?? TeamKeysFailureText.message(error) ?? TeamKeysFailureText.message(code: info.code),
            step: ItemHistoryStep(code: info.code)
        )
    }

    static func problem(_ refusal: TeamLibraryFailure) -> ItemHistoryProblem {
        let text = switch refusal {
        case .writeForbidden: notAllowed
        case .licenseExpired: String(localized: "The team's plan has ended, so nothing was restored.")
        default: TeamLibraryPublishing.failureText(refusal)
        }
        return ItemHistoryProblem(text: text, step: .none)
    }

    // The newest versions show by then, so there is nothing to load.
    static var changed: ItemHistoryProblem {
        ItemHistoryProblem(text: changedText, step: .none)
    }

    private static var changedText: String {
        String(localized: "This changed while you were deciding, so nothing was restored. Look again, then choose.")
    }

    private static var notAllowed: String {
        String(localized: "Your role in this vault doesn't allow this.")
    }

    private static func text(code: String) -> String? {
        switch code {
        case "sync.network":
            String(localized: "Version history needs a connection to the server. Try again once you're online.")
        case "sync.not_found":
            String(localized: "The server has no version history for this.")
        case "sync.changed":
            changedText
        case "sync.vault_role_required", "sync.team_library.not_writable":
            notAllowed
        case "sync.team_library.not_pulled":
            String(localized: "This Mac hasn't read the vault yet. Try again once it has synced.")
        case "sync.team_library.id_case_collision":
            String(localized: "The vault has two items under this id, so this version can't be restored.")
        default:
            teamLibraryText(code: code)
        }
    }

    // Codes the key texts don't know, and the library's do.
    private static func teamLibraryText(code: String) -> String? {
        let failure = TeamLibraryFailure(code: code)
        guard failure != .refused, ItemHistoryStep(code: code) == .none else { return nil }
        return TeamLibraryPublishing.failureText(failure)
    }
}
