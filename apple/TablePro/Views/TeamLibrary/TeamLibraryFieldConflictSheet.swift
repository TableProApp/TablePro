//
//  TeamLibraryFieldConflictSheet.swift
//  TablePro
//

import Foundation
import SwiftUI
import TableProConnectionLibrary
import TableProFFI
import TableProPluginKit

// One team conflict as the sheet shows it: only the fields both sides changed, or, against a deletion, the fields the
// side that kept the item changed.
internal struct TeamLibraryFieldConflictPresentation: Equatable {
    enum Shape: Equatable {
        case bothChanged
        case youDeleted
        case teamDeleted
    }

    enum Value: Equatable {
        case text(String)
        case code(String)
        case empty
        case notSet
        case hidden
    }

    struct Row: Equatable, Identifiable {
        let field: String
        let label: String
        let mine: Value?
        let theirs: Value?
        // The two versions read alike because they differ only in a part the sheet never shows, such as a URL's password.
        var changedOutOfSight = false

        var id: String { field }
    }

    let shape: Shape
    // A personal record this Mac and its other devices both changed while its sync was off (core ADR 0104), not a team's.
    let personal: Bool
    let title: String
    let message: String
    let rows: [Row]
    // Who last changed or deleted the team's copy; none when the server names no one to this account.
    let writer: String?

    // `lookup` gives a team connection's driver fields the words its form uses, as the Review sheet shows them.
    @MainActor
    init(conflict: TeamConflictInfo, teamName: String?, writer: String? = nil, lookup: SyncApprovalLookup = .none) {
        let mine = conflict.mine.map(Self.members)
        let theirs = conflict.theirs.map(Self.members)
        let name = TeamLibraryConflictText.name(
            Self.text(mine?["name"]) ?? Self.text(theirs?["name"]) ?? conflict.record.recordId
        )
        let team = teamName.map(TeamLibraryConflictText.name) ?? String(localized: "your team")
        self.writer = writer
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .flatMap { $0.isEmpty ? nil : TeamLibraryConflictText.name($0) }
        let personal = conflict.record.scope == "personal"
        self.personal = personal
        switch (mine, theirs) {
        case (nil, _) where personal:
            shape = .youDeleted
            title = String(format: String(localized: "“%@” changed after you deleted it"), name)
            message = String(
                localized: """
                    You deleted this item on this Mac while sync was off, and it changed on your other devices. Keep Mine \
                    deletes it, and Keep Theirs keeps their version.
                    """
            )
        case (_, nil) where personal:
            shape = .teamDeleted
            title = String(format: String(localized: "“%@” was deleted on your other devices"), name)
            message = String(
                localized: """
                    Your other devices deleted this item while this Mac's sync was off, and you changed it here. Keep \
                    Mine puts it back with your changes, and Keep Theirs leaves it deleted.
                    """
            )
        case _ where personal:
            shape = .bothChanged
            title = String(format: String(localized: "“%@” changed since you last synced"), name)
            message = String(
                localized: """
                    You changed the same fields of this item on this Mac while sync was off and on your other devices. \
                    Choose the version to keep.
                    """
            )
        case (nil, _):
            shape = .youDeleted
            title = String(format: String(localized: "“%@” changed after you deleted it"), name)
            message = String(
                format: String(localized: "Someone in %@ changed this item after you deleted it. Keep Mine deletes it, and Keep Theirs keeps the team's version."),
                team
            )
        case (_, nil):
            shape = .teamDeleted
            title = String(format: String(localized: "“%@” was deleted from the team library"), name)
            message = String(
                format: String(localized: "Someone in %@ deleted this item after you changed it. Keep Mine puts it back with your changes, and Keep Theirs leaves it deleted."),
                team
            )
        default:
            shape = .bothChanged
            title = String(format: String(localized: "“%@” changed since you last synced"), name)
            message = String(
                format: String(localized: "You and someone in %@ changed the same fields of this item. Choose the version the team library keeps."),
                team
            )
        }
        let kind = conflict.record.kind
        let connection = Team(kind: kind, mine: mine, theirs: theirs, lookup: lookup)
        let compares = shape == .bothChanged
        rows = Self.ordered(conflict.fields, kind: kind).flatMap { field -> [Row] in
            if let connection, field == "additionalFields", let rows = connection.driverRows(compares: compares) {
                return rows
            }
            var row = Row(
                field: field,
                label: Self.label(of: field, kind: kind),
                mine: mine.map { Self.value(of: field, in: $0, kind: kind, team: connection, traits: connection?.mineTraits) },
                theirs: theirs.map {
                    Self.value(of: field, in: $0, kind: kind, team: connection, traits: connection?.theirsTraits)
                }
            )
            row.changedOutOfSight = compares && connection != nil && row.mine == row.theirs && Self.raw(mine?[field]) != Self.raw(theirs?[field])
            return [row]
        }
    }

    // What a team connection's values are read with: each side's driver form, from the type that side names, since a
    // conflict can change the type too.
    @MainActor
    private struct Team {
        let mine: [String: Any]?
        let theirs: [String: Any]?
        let mineTraits: ConnectionTypeTraits?
        let theirsTraits: ConnectionTypeTraits?

        init?(kind: String, mine: [String: Any]?, theirs: [String: Any]?, lookup: SyncApprovalLookup) {
            guard kind == "library_connection" else { return nil }
            self.mine = mine
            self.theirs = theirs
            mineTraits = TeamLibraryFieldConflictPresentation.text(mine?["type"]).flatMap(lookup.traits)
            theirsTraits = TeamLibraryFieldConflictPresentation.text(theirs?["type"]).flatMap(lookup.traits)
        }

        // One row per driver field the two versions hold differently, in the Review sheet's words, so no field reads as
        // JSON. Nil when a side holds them in a shape other than an object of strings, which then shows as code.
        func driverRows(compares: Bool) -> [Row]? {
            guard let mineFields = fields(mine), let theirsFields = fields(theirs) else { return nil }
            let ids = Set(mineFields?.keys.map { $0 } ?? []).union(theirsFields?.keys.map { $0 } ?? [])
            return ids.sorted().compactMap { id -> Row? in
                let left = mineFields?[id]
                let right = theirsFields?[id]
                if compares, left == right { return nil }
                var shown = (
                    mine: mine.map { _ in value(left, id: id, traits: mineTraits) },
                    theirs: theirs.map { _ in value(right, id: id, traits: theirsTraits) }
                )
                if compares, shown.mine == shown.theirs, shown.mine != .hidden {
                    // A field left unset reads at its default, which says nothing beside that same value.
                    if left == nil { shown.mine = .notSet }
                    if right == nil { shown.theirs = .notSet }
                }
                var row = Row(
                    field: "additionalFields/" + id,
                    label: SyncApprovalPresentation.driverLabel(id, traits: theirsTraits ?? mineTraits),
                    mine: shown.mine,
                    theirs: shown.theirs
                )
                row.changedOutOfSight = compares && row.mine == row.theirs
                return row
            }
        }

        // The outer optional is a shape this cannot read; the inner one a side that holds no driver fields.
        private func fields(_ side: [String: Any]?) -> [String: String]?? {
            guard let side, let value = side["additionalFields"], !(value is NSNull) else { return .some(nil) }
            guard let object = value as? [String: Any] else { return nil }
            var fields: [String: String] = [:]
            for (key, member) in object {
                guard let text = member as? String else { return nil }
                fields[key] = text
            }
            return .some(fields)
        }

        private func value(_ text: String?, id: String, traits: ConnectionTypeTraits?) -> Value {
            let given = text.flatMap { $0.isEmpty ? nil : $0 }
            switch SyncApprovalPresentation.driverValue(given, id: id, traits: traits) {
            case .text(let shown): return .text(shown)
            case .code(let shown): return .code(shown)
            case .lines(let lines): return .text(lines.joined(separator: "; "))
            case .empty: return .empty
            case .notSet: return .notSet
            case .hidden: return .hidden
            }
        }
    }

    // The value as JSON with its keys sorted, so two sides compare by what they hold.
    private static func raw(_ value: Any?) -> String? {
        guard let value, !(value is NSNull),
              let data = try? JSONSerialization.data(withJSONObject: value, options: [.sortedKeys, .fragmentsAllowed])
        else { return nil }
        return String(bytes: data, encoding: .utf8)
    }

    // The engine sends each side as the record's JSON object; anything else reads as an item with no fields.
    private static func members(_ json: String) -> [String: Any] {
        guard let data = json.data(using: .utf8),
              let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
        else { return [:] }
        return object
    }

    fileprivate static func text(_ value: Any?) -> String? {
        guard let text = value as? String, !text.isEmpty else { return nil }
        return text
    }

    // A team connection's server or URL reads as the Review sheet names it: no userinfo, query or fragment.
    @MainActor
    private static func value(
        of field: String,
        in members: [String: Any],
        kind: String,
        team: Team?,
        traits: ConnectionTypeTraits?
    ) -> Value {
        guard let value = members[field], !(value is NSNull) else { return .notSet }
        if let text = value as? String {
            if text.isEmpty { return .empty }
            if codeFields(of: kind).contains(field) {
                return .code(TeamLibraryConflictText.visible(text, keepingLineBreaks: true))
            }
            let shown: String = switch (team, field) {
            case (.some, "database") where traits?.connectionMode == .fileBased: ConnectionDestinationText.shownFile(text)
            case (.some, "host"): ConnectionDestinationText.shownHost(text)
            case (.some, "database"): ConnectionDestinationText.shownDatabase(text)
            default: text
            }
            return .text(TeamLibraryConflictText.visible(shown, keepingLineBreaks: false))
        }
        if team != nil, field == "sshConfig", let ssh = value as? [String: Any] {
            return code(withShownHosts(ssh))
        }
        if let number = value as? NSNumber {
            if CFGetTypeID(number) == CFBooleanGetTypeID() {
                return .text(number.boolValue ? String(localized: "Yes") : String(localized: "No"))
            }
            return .text(number.stringValue)
        }
        return code(value)
    }

    private static func code(_ value: Any) -> Value {
        guard JSONSerialization.isValidJSONObject(value),
              let data = try? JSONSerialization.data(withJSONObject: value, options: [.sortedKeys, .withoutEscapingSlashes]),
              let json = String(data: data, encoding: .utf8)
        else { return .notSet }
        return .code(TeamLibraryConflictText.visible(json, keepingLineBreaks: false))
    }

    // The SSH server and each jump host named without a user typed into the host.
    private static func withShownHosts(_ ssh: [String: Any]) -> [String: Any] {
        var shown = ssh
        if let host = ssh["host"] as? String {
            shown["host"] = ConnectionDestinationText.shownHost(host)
        }
        if let hops = ssh["jumpHosts"] as? [[String: Any]] {
            shown["jumpHosts"] = hops.map { hop in
                var hop = hop
                if let host = hop["host"] as? String {
                    hop["host"] = ConnectionDestinationText.shownHost(host)
                }
                return hop
            }
        }
        return shown
    }

    // Known fields in the order the item's editor shows them, then any field a newer build wrote, by name.
    static func ordered(_ fields: [String], kind: String) -> [String] {
        let known = knownOrder(of: kind)
        return fields.sorted { left, right in
            switch (known.firstIndex(of: left), known.firstIndex(of: right)) {
            case let (left?, right?): return left < right
            case (.some, nil): return true
            case (nil, .some): return false
            case (nil, nil): return left < right
            }
        }
    }

    // Every member the core knows of the kind.
    static func knownOrder(of kind: String) -> [String] {
        switch kind {
        case "library_connection":
            [
                "name", "type", "host", "port", "database", "username", "sshConfig", "sshProfileId", "sslConfig",
                "safeModeLevel", "aiPolicy", "connectTimeoutSeconds", "queryTimeoutSeconds", "redisDatabase",
                "additionalFields", "color", "iconName", "localOnly", "startupCommands", "tunnelCommand"
            ]
        case "library_folder":
            ["name", "parent_client_id", "sort_order"]
        case "library_query":
            ["name", "keyword", "query", "folder_client_id", "connection_client_id", "sort_order"]
        default:
            []
        }
    }

    private static func codeFields(of kind: String) -> Set<String> {
        switch kind {
        case "library_connection": ["startupCommands", "tunnelCommand"]
        case "library_query": ["query"]
        default: []
        }
    }

    // A field a newer build wrote keeps its wire name, which is a technical term.
    static func label(of field: String, kind: String) -> String {
        switch (kind, field) {
        case (_, "name"): String(localized: "Name")
        case ("library_connection", "type"): String(localized: "Type")
        case ("library_connection", "host"): String(localized: "Host")
        case ("library_connection", "port"): String(localized: "Port")
        case ("library_connection", "database"): String(localized: "Database")
        case ("library_connection", "username"): String(localized: "User")
        case ("library_connection", "sshConfig"): String(localized: "SSH")
        case ("library_connection", "sshProfileId"): String(localized: "SSH Profile")
        case ("library_connection", "sslConfig"): String(localized: "SSL/TLS")
        case ("library_connection", "safeModeLevel"): String(localized: "Safe Mode")
        case ("library_connection", "aiPolicy"): String(localized: "AI Policy")
        case ("library_connection", "connectTimeoutSeconds"): String(localized: "Connect Timeout")
        case ("library_connection", "queryTimeoutSeconds"): String(localized: "Query Timeout")
        case ("library_connection", "redisDatabase"): String(localized: "Database Index")
        case ("library_connection", "additionalFields"): String(localized: "Driver Options")
        case ("library_connection", "color"): String(localized: "Color")
        case ("library_connection", "iconName"): String(localized: "Icon")
        case ("library_connection", "localOnly"): String(localized: "Local Only")
        case ("library_connection", "startupCommands"): String(localized: "Startup Commands")
        case ("library_connection", "tunnelCommand"): String(localized: "Tunnel Command")
        case ("library_folder", "parent_client_id"), ("library_query", "folder_client_id"): String(localized: "Folder")
        case ("library_query", "connection_client_id"): String(localized: "Connection")
        case ("library_query", "keyword"): String(localized: "Keyword")
        case ("library_query", "query"): "SQL"
        case (_, "sort_order"): String(localized: "Position")
        default: TeamLibraryConflictText.name(field)
        }
    }
}

// What other members wrote, as text that shows every character it holds. A directional control reorders what a value
// shows (CVE-2021-42574, "Trojan Source"), and a line break or control in a name can push the sheet's buttons away.
internal enum TeamLibraryConflictText {
    static let nameLimit = 80

    static func visible(_ text: String, keepingLineBreaks: Bool) -> String {
        var shown = String.UnicodeScalarView()
        let scalars = Array(text.unicodeScalars)
        var follows = Joining.nothing
        for (index, scalar) in scalars.enumerated() {
            let isLineBreak = scalar == "\n" || scalar == "\r" || scalar == "\t"
            let keeps: Bool
            switch (follows, scalar) {
            // Between two pictures it makes one of them, and hides nothing.
            case (.picture, "\u{200D}"):
                keeps = index + 1 < scalars.count && Joining(scalars[index + 1]) != .nothing
                follows = .nothing
            // It turns a character drawn in the text's own color into a picture.
            case (.sign, "\u{FE0F}"):
                keeps = true
                follows = .picture
            default:
                keeps = keepingLineBreaks && isLineBreak
                follows = Joining(scalar)
            }
            if !keeps, isHidden(scalar) {
                shown.append(contentsOf: "<U+\(String(format: "%04X", scalar.value))>".unicodeScalars)
            } else {
                shown.append(scalar)
            }
        }
        return String(shown)
    }

    private enum Joining {
        case nothing
        case picture
        // Such as the heart in Dingbats, a picture only with U+FE0F after it.
        case sign

        init(_ scalar: Unicode.Scalar) {
            let properties = scalar.properties
            if !scalar.isASCII, properties.isEmojiPresentation || properties.isEmojiModifier {
                self = .picture
            } else if (0x2190 ... 0x2BFF).contains(scalar.value), properties.isEmoji {
                self = .sign
            } else {
                self = .nothing
            }
        }
    }

    // One line, cut at `nameLimit` characters.
    static func name(_ text: String) -> String {
        let shown = visible(text, keepingLineBreaks: false)
        guard shown.count > nameLimit else { return shown }
        return String(shown.prefix(nameLimit)) + "…"
    }

    private static func isHidden(_ scalar: Unicode.Scalar) -> Bool {
        switch scalar.properties.generalCategory {
        case .control, .format, .lineSeparator, .paragraphSeparator:
            return true
        case .spaceSeparator:
            return scalar != " "
        default:
            // Blank though Unicode calls them letters, marks or symbols: the joiner, the Hangul and Khmer fillers, the
            // Mongolian and other variation selectors, and the empty Braille cell.
            switch scalar.value {
            case 0x034F, 0x115F, 0x1160, 0x17B4, 0x17B5, 0x180B ... 0x180F, 0x2800, 0x3164, 0xFE00 ... 0xFE0F, 0xFFA0,
                 0xE0100 ... 0xE01EF:
                return true
            default:
                return false
            }
        }
    }
}

// Shown from the Team Library header, one conflict at a time, while the engine holds any.
internal struct TeamLibraryFieldConflictSheet: View {
    @ObservedObject var model: TeamLibraryConflictsModel
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        Group {
            if let conflict = model.conflicts.first {
                TeamLibraryFieldConflictContent(
                    presentation: TeamLibraryFieldConflictPresentation(
                        conflict: conflict,
                        teamName: model.teamName(of: conflict.record.scope),
                        writer: model.writer(of: conflict.record),
                        lookup: .live
                    ),
                    remaining: model.conflicts.count,
                    isResolving: model.resolving != nil,
                    failure: model.failure(for: conflict.record),
                    decideLater: { dismiss() },
                    keep: { choice in
                        Task { await model.resolve(conflict, keep: choice) }
                    }
                )
            } else {
                Color.clear
                    .frame(width: 1, height: 1)
                    .onAppear { dismiss() }
            }
        }
        .onValueChange(of: model.conflicts.isEmpty) { _, isEmpty in
            if isEmpty { dismiss() }
        }
    }
}

internal struct TeamLibraryFieldConflictContent: View {
    let presentation: TeamLibraryFieldConflictPresentation
    let remaining: Int
    let isResolving: Bool
    let failure: String?
    let decideLater: () -> Void
    let keep: (ConflictChoiceTag) -> Void

    // Both choices drop one version, so neither is prominent and Return picks neither (HIG Buttons, SV-9).
    var body: some View {
        DialogScaffold(presentation.title, lead: presentation.message) {
            VStack(alignment: .leading, spacing: 10) {
                TeamLibraryConflictFieldTable(presentation: presentation)
                    .frame(minHeight: 160, idealHeight: 260, maxHeight: 420)
                    .accessibilityElement(children: .contain)
                    .accessibilityIdentifier("team-library-conflict-fields")

                if let writer = presentation.writer {
                    LabeledContent(String(localized: "Changed By"), value: writer)
                        .font(.callout)
                        .foregroundStyle(.secondary)
                        .accessibilityIdentifier("team-library-conflict-writer")
                }

                if let failure {
                    NoticeLabel(failure, severity: .error)
                        .font(.callout)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityIdentifier("team-library-conflict-failure")
                }
            }
        } auxiliary: {
            Button(String(localized: "Decide Later"), action: decideLater)
                .secondaryActionStyle()
                .keyboardShortcut(.cancelAction)
                .accessibilityIdentifier("team-library-conflict-later")
            if remaining > 1 {
                Text(String(format: String(localized: "%d conflicts left"), remaining))
                    .font(.callout)
                    .foregroundStyle(.secondary)
            }
            if isResolving {
                ProgressView()
                    .controlSize(.small)
                    .accessibilityLabel(Text("Saving your choice"))
            }
        } actions: {
            Button(String(localized: "Keep Mine")) { keep(.keepMine) }
                .secondaryActionStyle()
                .accessibilityHint(Text(keepMineHint))
                .accessibilityIdentifier("team-library-conflict-keep-mine")
                .disabled(isResolving)
            Button(String(localized: "Keep Theirs")) { keep(.keepTheirs) }
                .secondaryActionStyle()
                .accessibilityHint(Text(keepTheirsHint))
                .accessibilityIdentifier("team-library-conflict-keep-theirs")
                .disabled(isResolving)
        }
        .fittedSheet(minWidth: 520, idealWidth: 640)
    }

    private var keepMineHint: String {
        switch (presentation.shape, presentation.personal) {
        case (.bothChanged, false): String(localized: "Replaces the team's version with yours")
        case (.bothChanged, true): String(localized: "Replaces your other devices' version with yours")
        case (.youDeleted, false): String(localized: "Deletes the item from the team library")
        case (.youDeleted, true): String(localized: "Deletes the item on your other devices")
        case (.teamDeleted, _): String(localized: "Puts the item back with your changes")
        }
    }

    private var keepTheirsHint: String {
        switch (presentation.shape, presentation.personal) {
        case (.bothChanged, false), (.youDeleted, false): String(localized: "Leaves the team's version as it is")
        case (.bothChanged, true), (.youDeleted, true): String(localized: "Leaves your other devices' version as it is")
        case (.teamDeleted, _): String(localized: "Leaves the item deleted")
        }
    }
}

// One row per field and a column for each side that still holds the item.
private struct TeamLibraryConflictFieldTable: View {
    let presentation: TeamLibraryFieldConflictPresentation

    private var theirsTitle: String {
        presentation.personal ? String(localized: "Other Devices' Version") : String(localized: "Team's Version")
    }

    // A table's columns are fixed by its declaration, so each shape declares its own.
    var body: some View {
        switch presentation.shape {
        case .bothChanged:
            Table(presentation.rows) {
                TableColumn(String(localized: "Field")) { row in fieldCell(row) }
                    .width(min: 100, ideal: 140, max: 200)
                TableColumn(String(localized: "Your Version")) { row in
                    cell(row.mine, column: "mine", title: String(localized: "Your Version"), row: row)
                }
                TableColumn(theirsTitle) { row in
                    cell(row.theirs, column: "theirs", title: theirsTitle, row: row)
                }
            }
            .accessibilityLabel(String(localized: "Fields"))
        case .youDeleted:
            Table(presentation.rows) {
                TableColumn(String(localized: "Field")) { row in fieldCell(row) }
                    .width(min: 100, ideal: 140, max: 200)
                TableColumn(theirsTitle) { row in
                    cell(row.theirs, column: "theirs", title: theirsTitle, row: row)
                }
            }
            .accessibilityLabel(String(localized: "Fields"))
        case .teamDeleted:
            Table(presentation.rows) {
                TableColumn(String(localized: "Field")) { row in fieldCell(row) }
                    .width(min: 100, ideal: 140, max: 200)
                TableColumn(String(localized: "Your Version")) { row in
                    cell(row.mine, column: "mine", title: String(localized: "Your Version"), row: row)
                }
            }
            .accessibilityLabel(String(localized: "Fields"))
        }
    }

    private func fieldCell(_ row: TeamLibraryFieldConflictPresentation.Row) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(row.label)
                .lineLimit(2)
            // Without it the two versions read alike and the choice seems to change nothing.
            if row.changedOutOfSight {
                Text(SyncApprovalPresentation.changedOutOfSightNote)
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    private func cell(
        _ value: TeamLibraryFieldConflictPresentation.Value?,
        column: String,
        title: String,
        row: TeamLibraryFieldConflictPresentation.Row
    ) -> some View {
        let shown = value ?? .notSet
        return TeamLibraryConflictValueCell(value: shown, isSQL: row.field == "query")
            .frame(maxWidth: .infinity, alignment: .leading)
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(Text(title) + Text(verbatim: ", ") + Text(verbatim: TeamLibraryConflictValueCell.spoken(shown)))
            .accessibilityIdentifier("team-library-conflict-\(column)-\(row.field)")
    }
}

private struct TeamLibraryConflictValueCell: View {
    let value: TeamLibraryFieldConflictPresentation.Value
    // Only SQL is cut: a cut connection value could hide where it goes.
    let isSQL: Bool

    static func spoken(_ value: TeamLibraryFieldConflictPresentation.Value) -> String {
        switch value {
        case .text(let text), .code(let text): text
        case .empty: String(localized: "Empty")
        case .notSet: String(localized: "Not set")
        case .hidden: String(localized: "Hidden")
        }
    }

    var body: some View {
        switch value {
        case .text(let text):
            Text(text)
                .lineLimit(nil)
                .textSelection(.enabled)
        case .code(let code):
            Text(code)
                .font(.system(.callout, design: .monospaced))
                .lineLimit(isSQL ? 4 : nil)
                .textSelection(.enabled)
                .help(code)
        case .empty, .notSet, .hidden:
            Text(Self.spoken(value))
                .foregroundStyle(.secondary)
                .italic(value == .hidden)
        }
    }
}
