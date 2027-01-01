//
//  SyncApprovalPresentation.swift
//  TablePro
//

import Foundation
import TableProConnectionLibrary
import TableProFFI
import TableProImport
import TableProPluginKit
import TableProSSHConfig

// What the Mac knows about the values a pulled Team Library record names: its SSH profiles, and each driver's traits as
// the connection form reads them.
internal struct SyncApprovalLookup {
    var sshProfileName: @MainActor (_ id: String) -> String?
    // Nil for a driver this Mac has no metadata for.
    var traits: @MainActor (_ type: String) -> ConnectionTypeTraits?
    // Nil while the library holds one vault, which needs no name.
    var vaultName: @MainActor (_ scope: String) -> String? = { _ in nil }

    static let none = SyncApprovalLookup(sshProfileName: { _ in nil }, traits: { _ in nil })

    @MainActor static var live: SyncApprovalLookup {
        SyncApprovalLookup(
            sshProfileName: { id in
                UUID(uuidString: id).flatMap { SSHProfileStorage.shared.profile(for: $0)?.name }
            },
            traits: { type in
                let databaseType = DatabaseType(rawValue: type)
                guard PluginMetadataRegistry.shared.snapshot(for: databaseType) != nil else { return nil }
                return ConnectionTypeTraits.live(for: databaseType, pluginManager: .shared)
            },
            vaultName: { scope in
                let library = TeamLibrary.shared
                return library.vaultScopes.count > 1 ? library.teamName(of: scope) : nil
            }
        )
    }
}

// One Team Library record waiting for the person, in the words the connection form uses. A value that signs in is
// never shown, though the core sends none: a driver field this Mac knows as secure reads as hidden.
internal struct SyncApprovalItem: Identifiable, Equatable {
    enum Value: Equatable {
        case text(String)
        case code(String)
        // A list of objects, one line per object with every member it holds, since the core approves the list whole.
        case lines([String])
        case empty
        case notSet
        case hidden
    }

    struct Row: Identifiable, Equatable {
        let id: String
        var label: String
        // Nil for a record new to this Mac, which has no value of its own.
        let from: Value?
        let to: Value
        // The two values read alike because what changed is a part the review never shows, such as a URL's password.
        var changedOutOfSight = false
        // `to` shows without a part of it, such as a URL's password.
        var leavesOut = false
    }

    let id: SyncRecordRef
    // The copy this item was built from, which a decision on it sends back.
    let record: RecordApprovalInfo
    let title: String
    let subtitle: String
    let symbolName: String
    let isNew: Bool
    let rows: [Row]
}

internal struct SyncApprovalSection: Identifiable, Equatable {
    let title: String
    let items: [SyncApprovalItem]

    var id: String { title }
}

@MainActor
internal enum SyncApprovalPresentation {
    static func items(_ records: [RecordApprovalInfo], lookup: SyncApprovalLookup) -> [SyncApprovalItem] {
        records.map { item($0, lookup: lookup) }
    }

    // Two copies of one team item told apart in the review's rows. Without a `from` they say what `to` sets, as for a new
    // record. `everyField` adds what `to` sets without changing it, as a row without a `from`: all but what no approval is
    // ever asked about.
    static func changes(
        kind: String,
        from: String?,
        to: String,
        lookup: SyncApprovalLookup,
        everyField: Bool = false
    ) -> [SyncApprovalItem.Row] {
        var fields: [FieldApprovalInfo] = []
        walk(from.flatMap(parse) as? [String: Any] ?? [:], parse(to) as? [String: Any] ?? [:], under: "", into: &fields)
        if from != nil, !everyField, fields.allSatisfy({ isUnchanged($0, at: path(of: $0.field)) }) { return [] }
        let record = RecordApprovalInfo(
            record: SyncRecordRef(scope: "", kind: kind, recordId: ""),
            name: nil,
            newRecord: from == nil,
            digest: "",
            fields: fields
        )
        return item(record, lookup: lookup, everyField: everyField).rows
    }

    // False for what a team's copy may hold and no Mac takes from it.
    static func reachesThisMac(_ pointer: String) -> Bool {
        ["\"1\"", "1", "true", "[]"].contains { teamCopyReads(pointer: pointer, value: $0) }
    }

    private static func isRead(_ pointer: String, _ json: String?) -> Bool {
        json.map { teamCopyReads(pointer: pointer, value: $0) } ?? true
    }

    private static func everWaits(_ path: [String]) -> Bool {
        !["name", "color", "icon_name", "connect_timeout_seconds", "query_timeout_seconds"].contains(path.first)
    }

    // As the core walks a record: into an object either copy holds, and any other value whole.
    private static func walk(
        _ left: [String: Any],
        _ right: [String: Any],
        under prefix: String,
        into fields: inout [FieldApprovalInfo]
    ) {
        for key in Set(left.keys).union(right.keys).sorted() {
            let (current, pulled) = (held(left[key]), held(right[key]))
            let pointer = prefix + "/" + escaped(key)
            let isObject = (current ?? pulled) != nil && [current, pulled].allSatisfy { $0 == nil || $0 is [String: Any] }
            if isObject {
                walk(current as? [String: Any] ?? [:], pulled as? [String: Any] ?? [:], under: pointer, into: &fields)
            } else {
                fields.append(FieldApprovalInfo(
                    field: pointer, current: current.flatMap(sortedJSON), pulled: pulled.flatMap(sortedJSON), digest: ""
                ))
            }
        }
    }

    // By vault once there are several, else the one list.
    static func sections(_ items: [SyncApprovalItem], lookup: SyncApprovalLookup) -> [SyncApprovalSection] {
        let groups = Dictionary(grouping: items) { lookup.vaultName($0.id.scope) ?? String(localized: "Team Library") }
        return groups
            .map { SyncApprovalSection(title: $0.key, items: $0.value) }
            .sorted { $0.title.localizedStandardCompare($1.title) == .orderedAscending }
    }

    static func item(_ record: RecordApprovalInfo, lookup: SyncApprovalLookup, everyField: Bool = false) -> SyncApprovalItem {
        let kind = record.record.kind
        let isConnection = kind == "library_connection"
        // The core sends the type with a new record or a changed type, so the driver is unknown for any other change.
        let type = isConnection ? pulled("/type", in: record) : nil
        let context = Context(traits: type.flatMap(lookup.traits), lookup: lookup, isConnection: isConnection)
        let named = record.fields.filter { !path(of: $0.field).isEmpty }
        // No rule of the form hides a row: an approval applies the value all the same, and a driver can read one its
        // form has no row for.
        let matter = named.filter { field in
            let parts = path(of: field.field)
            if record.newRecord { return setsSomething(field.pulled, at: parts) }
            return !isUnchanged(field, at: parts) || (everyField && everWaits(parts) && setsSomething(field.pulled, at: parts))
        }
        // A record that sets or changes nothing shows all it sent, since one with no rows can't be approved.
        var rows = (matter.isEmpty ? named : matter).map { field in
            let isStated = record.newRecord || (everyField && isUnchanged(field, at: path(of: field.field)))
            return row(field, isNew: isStated, context: context)
        }
        if isConnection, record.newRecord || everyField {
            let hasMode = pulled(sslMode, in: record)?.isEmpty == false
            let states = [
                tunnelOffRow(record, context: context) ?? (everyField ? directRow(record, context: context) : nil),
                unopenedTunnelRow(record, context: context),
                securityRow(record, type: type, hasMode: hasMode, context: context),
                everyField ? blankHostRow(record, context: context) : nil,
                everyField ? silentRow(record, context: context) : nil,
            ]
            for stated in states.compactMap(\.self) {
                if let index = rows.firstIndex(where: { $0.id == stated.id }) {
                    rows[index] = SyncApprovalItem.Row(id: stated.id, label: stated.label, from: rows[index].from, to: stated.to)
                } else {
                    rows.insert(stated, at: 0)
                }
            }
            if !record.newRecord {
                rows = sayingWhatItWas(rows, before: record, lookup: lookup)
            }
        }
        return SyncApprovalItem(
            id: record.record,
            record: record,
            title: title(of: record),
            subtitle: subtitle(kind: kind, isNew: record.newRecord, vault: lookup.vaultName(record.record.scope)),
            symbolName: isConnection ? "cylinder.split.1x2" : "doc",
            isNew: record.newRecord,
            rows: distinctLabels(order(rows))
        )
    }

    // What the copy being replaced does, worked out as `to` is: it may have no member either that says it.
    private static func sayingWhatItWas(
        _ rows: [SyncApprovalItem.Row],
        before record: RecordApprovalInfo,
        lookup: SyncApprovalLookup
    ) -> [SyncApprovalItem.Row] {
        let old = RecordApprovalInfo(
            record: record.record,
            name: nil,
            newRecord: true,
            digest: "",
            fields: record.fields.map { FieldApprovalInfo(field: $0.field, current: nil, pulled: $0.current, digest: "") }
        )
        let was = Dictionary(item(old, lookup: lookup, everyField: true).rows.map { ($0.id, $0.to) }) { first, _ in first }
        return rows.map { row in
            let isStated = [sslMode, tunnelSwitch, tunnelMethod, "/host", "/safeModeLevel", "/additionalFields/" + etcdTLSMode].contains(row.id)
            guard isStated, !row.changedOutOfSight else { return row }
            // Without a mode a row reads as Disabled, which an engine that decides TLS elsewhere never said.
            let from = was[row.id] ?? (row.id == sslMode ? nil : row.from)
            return SyncApprovalItem.Row(
                id: row.id, label: row.label, from: from == row.to ? nil : from, to: row.to, leavesOut: row.leavesOut
            )
        }
    }

    private static func row(_ field: FieldApprovalInfo, isNew: Bool, context: Context) -> SyncApprovalItem.Row {
        let parts = path(of: field.field)
        var from = isNew ? nil : value(field.current, of: field.field, context: context)
        var to = value(field.pulled, of: field.field, context: context)
        if from == to, to != .hidden {
            // A driver field left unset reads at its default, which says nothing beside that same value.
            if words(field.current.flatMap(parse)) == nil { from = .notSet }
            if words(field.pulled.flatMap(parse)) == nil { to = .notSet }
        }
        return SyncApprovalItem.Row(
            id: field.field,
            label: label(of: parts, context: context),
            from: from,
            to: to,
            changedOutOfSight: from == to,
            leavesOut: leavesOut(field.pulled, at: parts, context: context)
        )
    }

    private static let sslMode = "/sslConfig/mode"
    private static let tunnelSwitch = "/sshConfig/enabled"
    private static let tunnelMethod = "/tunnelCommand/method"
    private static let etcdTLSMode = "etcdTlsMode"
    // A switch of the driver's own that checks no certificate, whatever the mode.
    private static let skipCheckFields = [
        "Elasticsearch": "esSkipTLSVerify", "InfluxDB": "influxSkipTLSVerify", "SurrealDB": "sdbSkipTLSVerify",
        "Typesense": "typesenseSkipTLSVerify", "Weaviate": "wvSkipTLSVerify"
    ]

    // The core tunnels only on the JSON `true`, so an SSH server named without it is never used.
    private static func tunnelOffRow(_ record: RecordApprovalInfo, context: Context) -> SyncApprovalItem.Row? {
        let holdsTunnel = record.fields.contains { path(of: $0.field).first == "ssh_config" && held($0.pulled.flatMap(parse)) != nil }
        guard holdsTunnel, !isTrue(pulledValue(tunnelSwitch, in: record)) else { return nil }
        return stated(tunnelSwitch, .text(String(localized: "Off")), context: context)
    }

    // The core opens only a kubectl or AWS SSM preset, so its members without a method, or beside a target kind it has no
    // word for, leave the connection direct. Any other method's own row says so.
    private static func unopenedTunnelRow(_ record: RecordApprovalInfo, context: Context) -> SyncApprovalItem.Row? {
        let holdsTunnel = record.fields.contains { path(of: $0.field).first == "tunnel_command" && held($0.pulled.flatMap(parse)) != nil }
        guard holdsTunnel, !opensPreset(record) else { return nil }
        let given = pulledValue(tunnelMethod, in: record)
        let method = given as? String
        if given == nil || method == "" {
            return stated(tunnelMethod, .text(String(localized: "None")), context: context)
        }
        guard method == TunnelCommandMethod.awsSSM.rawValue else { return nil }
        return stated(tunnelMethod, .text(notUsed(TunnelCommandMethod.awsSSM.displayName)), context: context)
    }

    private static func opensPreset(_ record: RecordApprovalInfo) -> Bool {
        switch pulled(tunnelMethod, in: record).flatMap(TunnelCommandMethod.init(rawValue:)) {
        case .kubectl: return true
        case .awsSSM:
            // A target of no kind is an instance.
            guard let kind = pulledValue("/tunnelCommand/awsTargetKind", in: record) else { return true }
            return (kind as? String).flatMap(SSMTargetKind.init(rawValue:)) != nil
        case .custom, nil: return false
        }
    }

    private static func opensTunnel(_ record: RecordApprovalInfo) -> Bool {
        isTrue(pulledValue(tunnelSwitch, in: record)) || opensPreset(record)
    }

    // A connection with no tunnel at all has no member to say it with.
    private static func directRow(_ record: RecordApprovalInfo, context: Context) -> SyncApprovalItem.Row? {
        let tunnels = record.fields.contains { field in
            ["ssh_config", "tunnel_command"].contains(path(of: field.field).first) && held(field.pulled.flatMap(parse)) != nil
        }
        guard !tunnels, context.traits?.supportsSSH != false, isNetwork(context) else { return nil }
        return stated(tunnelSwitch, .text(String(localized: "Off")), context: context)
    }

    // The core saves a team's missing or blank host as localhost. MongoDB and Elasticsearch read no host beside a list of
    // them; Kafka adds it to its list.
    private static func blankHostRow(_ record: RecordApprovalInfo, context: Context) -> SyncApprovalItem.Row? {
        let host = pulled("/host", in: record)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        let fields = driverFields(of: record)
        let isListed = ["mongoHosts", "esHosts"].contains { id in
            fields[id]?.split(separator: ",").contains { !$0.trimmingCharacters(in: .whitespaces).isEmpty } == true
        }
        guard host.isEmpty, !isListed, isNetwork(context) else { return nil }
        return stated("/host", .text(String(localized: "localhost, since no host is set")), context: context)
    }

    // A team's copy leaves the mode out while it is Silent.
    private static func silentRow(_ record: RecordApprovalInfo, context: Context) -> SyncApprovalItem.Row? {
        let isSet = record.fields.contains { $0.field == "/safeModeLevel" && held($0.pulled.flatMap(parse)) != nil }
        return isSet ? nil : stated("/safeModeLevel", .text(SafeModeLevel.silent.displayName), context: context)
    }

    private static func isNetwork(_ context: Context) -> Bool {
        context.traits.map { $0.connectionMode == .network } ?? true
    }

    // What a new connection does about SSL/TLS when the row of its mode doesn't say it: a team's copy leaves SSL/TLS out
    // while it is off, and some drivers decide it from another field.
    private static func securityRow(
        _ record: RecordApprovalInfo,
        type: String?,
        hasMode: Bool,
        context: Context
    ) -> SyncApprovalItem.Row? {
        let disabled = stated(sslMode, .text(SSLMode.disabled.displayLabel), context: context)
        let fields = driverFields(of: record)
        let engine = context.traits?.pluginTypeId ?? type
        // libSQL takes it from its URL, whatever the copy says.
        if engine == DatabaseType.libsql.rawValue || engine == DatabaseType.turso.rawValue {
            let url = fields["databaseUrl"]?.trimmingCharacters(in: .whitespaces).lowercased()
            return fields["libsqlMode"] != "local" && url?.hasPrefix("http:") == true ? disabled : nil
        }
        // etcd has a field of its own for it, and runs without TLS when a team's copy has no text there.
        if let field = context.traits?.field(etcdTLSMode) {
            guard fields[field.id] == nil else { return nil }
            let id = "/additionalFields/" + field.id
            let isHeld = record.fields.contains { $0.field == id && held($0.pulled.flatMap(parse)) != nil }
            return isHeld ? disabled : stated(id, driverValue(nil, id: field.id, traits: context.traits), context: context)
        }
        guard context.traits?.supportsSSL != false else { return nil }
        let given = givenMode(of: record)
        var used = usedMode(
            given,
            engine: engine,
            type: type,
            host: pulled("/host", in: record) ?? "",
            fields: fields,
            tunneled: opensTunnel(record),
            overSSH: isTrue(pulledValue(tunnelSwitch, in: record))
        )
        if [.verifyCa, .verifyIdentity].contains(used), engine.flatMap({ skipCheckFields[$0] }).flatMap({ fields[$0] }) == "true" {
            used = .required
        }
        return hasMode && used == given ? nil : stated(sslMode, .text(used.displayLabel), context: context)
    }

    private static func stated(_ id: String, _ value: SyncApprovalItem.Value, context: Context) -> SyncApprovalItem.Row {
        SyncApprovalItem.Row(id: id, label: label(of: path(of: id), context: context), from: nil, to: value)
    }

    // As the core reads it: off without SSL/TLS settings, and a mode missing from them or unknown checks the certificate.
    private static func givenMode(of record: RecordApprovalInfo) -> SSLMode {
        let holdsSSL = record.fields.contains { field in
            (field.field == "/sslConfig" || field.field.hasPrefix("/sslConfig/")) && held(field.pulled.flatMap(parse)) != nil
        }
        guard holdsSSL else { return .disabled }
        return pulled(sslMode, in: record).flatMap(PortableSSLMode.init(carrying:)).map { SSLMode($0) } ?? .verifyIdentity
    }

    // The mode the driver connects with.
    private static func usedMode(
        _ given: SSLMode,
        engine: String?,
        type: String?,
        host: String,
        fields: [String: String],
        tunneled: Bool,
        overSSH: Bool
    ) -> SSLMode {
        var connection = DatabaseConnection(name: "", host: host, type: DatabaseType(rawValue: type ?? ""))
        connection.sslConfig.mode = given
        connection.additionalFields = fields
        // The port only stands for one: the mode doesn't depend on it.
        let dialed = tunneled ? DatabaseManager.shared.tunneledConnection(
            from: connection,
            localPort: 1,
            forwardsToUnixSocket: overSSH && connection.sshForwardUnixSocketPath != nil
        ) : connection
        switch engine {
        case "Kafka":
            return KafkaSecurityProtocol(fieldValue: fields[KafkaSecurityProtocol.fieldID])
                .mode(dialed.sslConfig.mode, off: .disabled, strictest: .verifyIdentity)
        case "MongoDB" where given == .disabled && connection.usesMongoSrv:
            return .required
        case "Elasticsearch" where given == .disabled && !tunneled:
            let nodes = ElasticsearchNodes.nodes(
                hostList: fields[ElasticsearchNodes.hostsField], host: host, port: 0, useTLS: false
            )
            return !nodes.isEmpty && nodes.allSatisfy(\.usesTLS) ? .verifyIdentity : .disabled
        default:
            return dialed.transportSSLConfiguration.mode
        }
    }

    // The driver fields the core takes from a team's copy.
    private static func driverFields(of record: RecordApprovalInfo) -> [String: String] {
        var fields: [String: String] = [:]
        for field in record.fields {
            let parts = path(of: field.field)
            guard parts.count == 2, parts[0] == "additional_fields",
                  let text = field.pulled.flatMap(parse) as? String, isRead(field.field, field.pulled)
            else { continue }
            fields[parts[1]] = text
        }
        return fields
    }

    private static func pulled(_ pointer: String, in record: RecordApprovalInfo) -> String? {
        pulledValue(pointer, in: record) as? String
    }

    private static func pulledValue(_ pointer: String, in record: RecordApprovalInfo) -> Any? {
        held(record.fields.first { $0.field == pointer }?.pulled.flatMap(parse))
    }

    // MARK: - Record

    private static func title(of record: RecordApprovalInfo) -> String {
        guard let name = record.name?.trimmingCharacters(in: .whitespacesAndNewlines), !name.isEmpty else {
            return String(localized: "Unnamed")
        }
        return TeamLibraryConflictText.name(name)
    }

    static func subtitle(kind: String, isNew: Bool, vault: String? = nil) -> String {
        if let vault {
            let format = switch (kind, isNew) {
            case ("library_connection", true): String(localized: "New connection in %@", comment: "A vault")
            case ("library_connection", false): String(localized: "Changed connection in %@", comment: "A vault")
            case (_, true): String(localized: "New item in %@", comment: "A vault")
            case (_, false): String(localized: "Changed item in %@", comment: "A vault")
            }
            return String(format: format, vault)
        }
        return switch (kind, isNew) {
        case ("library_connection", true): String(localized: "New Team Library connection")
        case ("library_connection", false): String(localized: "Changed Team Library connection")
        case (_, true): String(localized: "New item")
        case (_, false): String(localized: "Changed item")
        }
    }

    // MARK: - Fields

    private struct Context {
        let traits: ConnectionTypeTraits?
        let lookup: SyncApprovalLookup
        let isConnection: Bool
    }

    // A JSON Pointer (RFC 6901) in snake case, the words the labels and the form's rules use. A driver field's id stays
    // as written.
    static func path(of pointer: String) -> [String] {
        var parts = pointer.split(separator: "/", omittingEmptySubsequences: false).dropFirst().map { part in
            part.replacingOccurrences(of: "~1", with: "/").replacingOccurrences(of: "~0", with: "~")
        }
        for index in parts.indices {
            if index > 0, parts[index - 1] == "additional_fields" { break }
            parts[index] = snakeCase(parts[index])
        }
        return parts
    }

    private static func escaped(_ key: String) -> String {
        key.replacingOccurrences(of: "~", with: "~0").replacingOccurrences(of: "/", with: "~1")
    }

    private static func snakeCase(_ key: String) -> String {
        var out = ""
        for character in key {
            if character.isUppercase {
                out += "_" + character.lowercased()
            } else {
                out.append(character)
            }
        }
        return out
    }

    private static func label(of path: [String], context: Context) -> String {
        guard !path.isEmpty else { return String(localized: "Unnamed") }
        let sub = path.count > 1 ? path[1] : nil
        switch path[0] {
        case "type": return String(localized: "Type")
        case "host": return String(localized: "Host")
        case "port": return String(localized: "Port")
        // A file driver keeps its path there, which its form calls File Path.
        case "database":
            return context.traits?.connectionMode == .fileBased ? String(localized: "File Path") : String(localized: "Database")
        case "username": return String(localized: "Username")
        case "safe_mode_level": return String(localized: "Safe Mode")
        case "ai_policy": return String(localized: "AI Policy")
        case "redis_database": return String(localized: "Database Index")
        case "ssh_profile_id": return String(localized: "SSH Profile")
        case "ssh_config":
            switch sub {
            case "enabled": return String(localized: "SSH Tunnel")
            case "host": return String(localized: "SSH Host")
            case "port": return String(localized: "SSH Port")
            case "username": return String(localized: "SSH User")
            case "auth_method": return String(localized: "SSH Authentication")
            case "private_key_path": return String(localized: "Private Key")
            case "agent_socket_path": return String(localized: "Agent Socket")
            case "jump_hosts": return String(localized: "Jump Hosts")
            case "remote_file_access": return String(localized: "Remote File Access")
            case "remote_file_path": return String(localized: "Remote File")
            default: return String(localized: "SSH Tunnel")
            }
        case "ssl_config":
            switch sub {
            case "mode": return String(localized: "SSL Mode")
            case "ca_certificate_path": return String(localized: "CA Certificate")
            case "client_certificate_path": return String(localized: "Client Certificate")
            case "client_key_path": return String(localized: "Client Key")
            default: return String(localized: "SSL/TLS")
            }
        case "tunnel_command":
            return tunnelLabel(sub) ?? verbatim(path)
        case "additional_fields":
            guard let id = sub else { return verbatim(path) }
            return driverLabel(id, traits: context.traits)
        default:
            return verbatim(path)
        }
    }

    private static func tunnelLabel(_ member: String?) -> String? {
        switch member {
        case nil: String(localized: "Tunnel Command")
        case "method": String(localized: "Tunnel Method")
        case "kubernetes_resource": String(localized: "Kubernetes Resource")
        case "kubernetes_namespace": String(localized: "Kubernetes Namespace")
        case "kubernetes_context": String(localized: "Kubernetes Context")
        case "aws_target_kind": String(localized: "Target Kind")
        case "aws_target": String(localized: "SSM Target")
        case "aws_tag_key": String(localized: "Target Tag Key")
        case "aws_tag_value": String(localized: "Target Tag Value")
        case "aws_profile": String(localized: "AWS Profile")
        case "aws_region": String(localized: "AWS Region")
        default: nil
        }
    }

    // Two rows of a record never read alike: a label that repeats also names each row's member, a technical name.
    private static func distinctLabels(_ rows: [SyncApprovalItem.Row]) -> [SyncApprovalItem.Row] {
        let named = relabeled(rows) { row, _ in TeamLibraryConflictText.name(path(of: row.id).last ?? row.id) }
        // Two long names can be cut to the same text, so a number tells those apart.
        return relabeled(named) { _, place in String(place) }
    }

    private static func relabeled(
        _ rows: [SyncApprovalItem.Row],
        with mark: (SyncApprovalItem.Row, Int) -> String
    ) -> [SyncApprovalItem.Row] {
        let counts = Dictionary(rows.map { ($0.label, 1) }, uniquingKeysWith: +)
        var places: [String: Int] = [:]
        return rows.map { row in
            guard counts[row.label, default: 0] > 1 else { return row }
            places[row.label, default: 0] += 1
            var named = row
            named.label = String(format: String(localized: "%1$@ (%2$@)"), row.label, mark(row, places[row.label, default: 1]))
            return named
        }
    }

    // A key the Mac has no words for came from the pull, so it shows every character it holds, as a value does.
    private static func verbatim(_ path: [String]) -> String {
        TeamLibraryConflictText.name(path.joined(separator: "."))
    }

    // Destination first, then how it signs in, then what AI may do, as the connection form orders them. The tunnel
    // command's members follow its method, in the form's order.
    private static func order(_ rows: [SyncApprovalItem.Row]) -> [SyncApprovalItem.Row] {
        let known = [
            "type", "host", "port", "database", "username", "redis_database", "additional_fields", "ssh_profile_id",
            "ssh_config", "tunnel_command", "ssl_config", "safe_mode_level", "ai_policy"
        ]
        let tunnelMembers = [
            "method", "kubernetes_resource", "kubernetes_namespace", "kubernetes_context", "aws_target_kind",
            "aws_target", "aws_tag_key", "aws_tag_value", "aws_profile", "aws_region"
        ]
        func rank(_ row: SyncApprovalItem.Row) -> (Int, Int) {
            let parts = path(of: row.id)
            let head = parts.first.flatMap { known.firstIndex(of: $0) } ?? known.count
            guard parts.first == "tunnel_command" else { return (head, 0) }
            return (head, parts.count > 1 ? tunnelMembers.firstIndex(of: parts[1]) ?? tunnelMembers.count : -1)
        }
        return rows.enumerated().sorted { left, right in
            let (leftRank, rightRank) = (rank(left.element), rank(right.element))
            return leftRank == rightRank ? left.offset < right.offset : leftRank < rightRank
        }.map(\.element)
    }

    // MARK: - Values

    // Nothing to show for a new record: no value, or an empty one. A switch left off still shows.
    private static func setsSomething(_ json: String?, at path: [String]) -> Bool {
        if path.first == "additional_fields", path.count == 2 {
            return words(json.flatMap(parse))?.isEmpty == false
        }
        guard let value = json.flatMap(parse) else { return false }
        switch value {
        case is NSNull: return false
        case let text as String: return !text.isEmpty
        case let list as [Any]: return !list.isEmpty
        case let object as [String: Any]: return !object.isEmpty
        default: return true
        }
    }

    // The same JSON, member order aside, never the same words: two profiles can read alike.
    private static func isUnchanged(_ field: FieldApprovalInfo, at path: [String]) -> Bool {
        if field.current == field.pulled { return true }
        var sides: [Any?] = []
        for json in [field.current, field.pulled] {
            let parsed = json.flatMap(parse)
            guard json == nil || parsed != nil else { return false }
            sides.append(held(parsed))
        }
        switch (sides[0], sides[1]) {
        case (nil, nil): return true
        case let (left?, right?): return sortedJSON(left) == sortedJSON(right)
        default: return false
        }
    }

    // A null member is one the record does not hold, as a merge patch reads it.
    private static func held(_ value: Any?) -> Any? {
        value is NSNull ? nil : value
    }

    // A driver field's text, or the JSON of anything else there.
    private static func words(_ value: Any?) -> String? {
        guard let given = held(value) else { return nil }
        return given as? String ?? sortedJSON(given)
    }

    private static func isTrue(_ value: Any?) -> Bool {
        guard let number = value as? NSNumber else { return false }
        return isBool(number) && number.boolValue
    }

    private static func sortedJSON(_ value: Any) -> String? {
        let options: JSONSerialization.WritingOptions = [.sortedKeys, .withoutEscapingSlashes, .fragmentsAllowed]
        return (try? JSONSerialization.data(withJSONObject: value, options: options))
            .flatMap { String(bytes: $0, encoding: .utf8) }
    }

    private static func parse(_ json: String) -> Any? {
        try? JSONSerialization.jsonObject(with: Data(json.utf8), options: [.fragmentsAllowed])
    }

    private static func isBool(_ number: NSNumber) -> Bool {
        CFGetTypeID(number) == CFBooleanGetTypeID()
    }

    private static func value(_ json: String?, of pointer: String, context: Context) -> SyncApprovalItem.Value {
        let path = path(of: pointer)
        if path.first == "additional_fields", path.count == 2 {
            return driverValue(json, of: pointer, id: path[1], context: context)
        }
        let key = path.joined(separator: "/")
        if key == "ssh_config/enabled" {
            return .text(isTrue(json.flatMap(parse)) ? String(localized: "On") : String(localized: "Off"))
        }
        guard let json, let parsed = parse(json), !(parsed is NSNull) else {
            // A team's copy leaves SSL/TLS out while it is off.
            return key == "ssl_config/mode" ? .text(SSLMode.disabled.displayLabel) : .notSet
        }
        let shown = value(parsed, key: key, context: context)
        if context.isConnection, !isRead(pointer, json) {
            return marked(shown) { notUsed($0) }
        }
        if key == "ssl_config/mode", let traits = context.traits, !traits.supportsSSL, shown != .text(SSLMode.disabled.displayLabel) {
            return marked(shown) { String(format: String(localized: "%1$@ (not used by %2$@)"), $0, visible(traits.displayName)) }
        }
        return shown
    }

    private static func notUsed(_ shown: String) -> String {
        String(format: String(localized: "%@ (not used from a team)"), shown)
    }

    private static func marked(_ value: SyncApprovalItem.Value, _ mark: (String) -> String) -> SyncApprovalItem.Value {
        switch value {
        case .text(let text): .text(mark(text))
        case .code(let code): .code(mark(code))
        case .lines(let lines): .lines(lines.map(mark))
        case .empty, .notSet, .hidden: value
        }
    }

    private static func value(_ parsed: Any, key: String, context: Context) -> SyncApprovalItem.Value {
        switch parsed {
        case let number as NSNumber where isBool(number):
            return .text(number.boolValue ? String(localized: "On") : String(localized: "Off"))
        case let number as NSNumber:
            return .text(number.stringValue)
        case let text as String:
            return text.isEmpty ? .empty : textValue(text, key: key, context: context)
        case let list as [Any]:
            return listValue(list, key: key)
        default:
            return code(parsed)
        }
    }

    private static func driverValue(_ json: String?, of pointer: String, id: String, context: Context) -> SyncApprovalItem.Value {
        let parsed = json.flatMap(parse)
        guard let given = words(parsed) else { return driverValue(nil, id: id, traits: context.traits) }
        // The core takes only text from a team. A list or an object can hold a URL's password, so it isn't shown.
        guard parsed is String else {
            guard !isSecret(id, value: given, field: context.traits?.field(id)) else { return .hidden }
            return .text(notUsed(parsed is NSNumber ? visible(given) : String(localized: "Not text")))
        }
        let shown = driverValue(given, id: id, traits: context.traits)
        if given.isEmpty { return shown == .hidden ? .hidden : .empty }
        return isRead(pointer, json) ? shown : marked(shown) { notUsed($0) }
    }

    // A driver field by the label its form gives it; a field this Mac's driver does not declare by its id.
    static func driverLabel(_ id: String, traits: ConnectionTypeTraits?) -> String {
        traits?.field(id)?.label ?? TeamLibraryConflictText.name(id)
    }

    // In the words the form shows it in: a choice by its label, a switch On or Off, and a field left unset at the
    // driver's default, which is what the form shows and the connection uses. A server or URL reads as the consent
    // prompts name it.
    static func driverValue(_ given: String?, id: String, traits: ConnectionTypeTraits?) -> SyncApprovalItem.Value {
        let field = traits?.field(id)
        if isSecret(id, value: given ?? "", field: field) {
            return .hidden
        }
        guard let text = given ?? field?.defaultValue, !text.isEmpty else { return .notSet }
        switch field?.fieldType {
        case .dropdown(let options)?:
            return .text(options.first { $0.value == text }.map { visible($0.label) } ?? notRecognized(text))
        case .toggle?:
            switch text {
            case "true": return .text(String(localized: "On"))
            case "false": return .text(String(localized: "Off"))
            default: return .text(notRecognized(text))
            }
        default:
            return .text(visible(driverText(text, id: id, traits: traits).shown))
        }
    }

    // A value TablePro has no word for never reads as one of its own words, since it runs as something else.
    private static func notRecognized(_ text: String) -> String {
        String(format: String(localized: "“%@” (not recognized)"), visible(text))
    }

    private typealias Named = (shown: String, leavesOut: Bool)

    private static func named(_ text: String, _ shown: (String) -> String) -> Named {
        let name = shown(text)
        return (name, ConnectionDestinationText.leavesOut(text, shownAs: name))
    }

    private static func named(each texts: [String]) -> Named {
        let names = texts.map { named($0, ConnectionDestinationText.shownHost) }
        return (names.map(\.shown).filter { !$0.isEmpty }.joined(separator: ", "), names.contains(where: \.leavesOut))
    }

    // A field named a path is a file, and one that names a destination or holds a URL is a server.
    private static func driverText(_ text: String, id: String, traits: ConnectionTypeTraits?) -> Named {
        let isDestination = namesDestination(["additional_fields", id])
        if case .hostList? = traits?.field(id)?.fieldType, isDestination || text.contains("://") {
            return named(each: text.split(separator: ",").map { $0.trimmingCharacters(in: .whitespaces) })
        }
        if id.hasSuffix("Path") || traits?.localFilePathField == .additionalField(id) {
            return named(text, ConnectionDestinationText.shownFile)
        }
        // A field the catalog does not know, such as one a newer build added, can still hold a URL.
        guard isDestination || text.contains("://") else { return (text, false) }
        return named(text, ConnectionDestinationText.shownHost)
    }

    private static func named(_ text: String, key: String, context: Context) -> Named {
        switch key {
        case "host", "ssh_config/host":
            return named(text, ConnectionDestinationText.shownHost)
        // A file driver keeps a path there, which may name a file with a `#` or `@` in it.
        case "database" where context.traits?.connectionMode == .fileBased:
            return named(text, ConnectionDestinationText.shownFile)
        case "database":
            return named(text, ConnectionDestinationText.shownDatabase)
        default:
            return (text, false)
        }
    }

    private static func leavesOut(_ json: String?, at path: [String], context: Context) -> Bool {
        let parsed = json.flatMap(parse)
        if path.first == "additional_fields", path.count == 2 {
            guard let text = parsed as? String,
                  !isSecret(path[1], value: text, field: context.traits?.field(path[1]))
            else { return false }
            return driverText(text, id: path[1], traits: context.traits).leavesOut
        }
        let key = path.joined(separator: "/")
        switch parsed {
        case let text as String:
            return named(text, key: key, context: context).leavesOut
        case let texts as [String] where key == "network_options/more_hosts":
            return named(each: texts).leavesOut
        case let objects as [[String: Any]]:
            return objects.compactMap { $0["host"] as? String }.contains {
                named($0, ConnectionDestinationText.shownHost).leavesOut
            }
        default:
            return false
        }
    }

    // A value that names a server or a URL, which a team member may have typed with a password or token in it, or that
    // picks where a tunnel command's session goes and whose credentials it runs with.
    static func namesDestination(_ path: [String]) -> Bool {
        switch path.joined(separator: "/") {
        case "host", "database", "ssh_config/host", "ssh_config/jump_hosts", "network_options/more_hosts":
            return true
        case _ where path.count == 2 && path[0] == "tunnel_command":
            return true
        default:
            // Attached databases are a JSON list of files, not one destination.
            guard path.count == 2, path[0] == "additional_fields", path[1] != AttachedDatabaseList.fieldId else {
                return false
            }
            return ConnectionFieldCatalog.trust(of: path[1]) == .destination
        }
    }

    private static func isSecret(_ id: String, value: String, field: ConnectionField?) -> Bool {
        ConnectionFieldCatalog.trust(of: id) == .secret
            || ConnectionSecretOptions.isSecret(key: id, value: value)
            || field?.isSecure == true
    }

    private static func textValue(_ text: String, key: String, context: Context) -> SyncApprovalItem.Value {
        switch key {
        case "safe_mode_level":
            let isKnown = SafeModeLevel(rawValue: text) != nil || ["off", "confirmWrites"].contains(text)
            return .text(isKnown ? SafeModeLevel(wireValue: text, isReadOnly: false).displayName : notRecognized(text))
        case "ai_policy":
            return .text(AIConnectionPolicy(rawValue: text)?.displayName ?? notRecognized(text))
        case "ssh_config/auth_method":
            return .text(sshMethod(text) ?? notRecognized(text))
        case "ssl_config/mode":
            return .text(PortableSSLMode(carrying: text).map { SSLMode($0).displayLabel } ?? notRecognized(text))
        case "ssh_profile_id":
            return .text(
                context.lookup.sshProfileName(text).map(TeamLibraryConflictText.name)
                    ?? String(localized: "A profile not on this Mac")
            )
        case "tunnel_command/method":
            return .text(tunnelMethod(text))
        case "tunnel_command/aws_target_kind":
            switch text {
            case SSMTargetKind.instance.rawValue: return .text(String(localized: "Instance ID"))
            case SSMTargetKind.tag.rawValue: return .text(String(localized: "Tag"))
            default: return .text(notRecognized(text))
            }
        default:
            return .text(visible(named(text, key: key, context: context).shown))
        }
    }

    // This Mac takes any other spelling for a password, and for the agent on a jump host.
    private static func sshMethod(_ wire: String) -> String? {
        let method = SSHAuthMethod(carrying: wire)
        return method != .password || ["Password", "password"].contains(wire) ? method.displayName : nil
    }

    private static func jumpMethod(_ wire: String) -> String? {
        let method = SSHJumpAuthMethod(carrying: wire)
        return method != .sshAgent || SSHAuthMethod(carrying: wire) == .sshAgent ? method.displayName : nil
    }

    // The core reads only a kubectl or AWS SSM preset from a team, so any other method runs nothing on this Mac.
    private static func tunnelMethod(_ wire: String) -> String {
        guard let method = TunnelCommandMethod(rawValue: wire) else {
            return notUsed(visible(wire))
        }
        switch method {
        case .kubectl, .awsSSM: return method.displayName
        case .custom: return String(localized: "Custom Command (not used from a team)")
        }
    }

    private static func listValue(_ list: [Any], key: String) -> SyncApprovalItem.Value {
        if list.isEmpty {
            return .text(String(localized: "None"))
        }
        if let texts = list as? [String] {
            return .text(visible(key == "network_options/more_hosts" ? named(each: texts).shown : texts.joined(separator: ", ")))
        }
        guard let objects = list as? [[String: Any]] else { return code(list) }
        return .lines(objects.map { object in members(of: object, key: key) })
    }

    // Every member but the item's own id, known ones first in the words their editor uses, so a change to any of them
    // shows: the core applies the list whole.
    private static func members(of object: [String: Any], key: String) -> String {
        let known: [(key: String, label: String)] = key == "ssh_config/jump_hosts"
            ? [
                ("username", String(localized: "Username")),
                ("host", String(localized: "Host")),
                ("port", String(localized: "Port")),
                ("authMethod", String(localized: "Authentication")),
                ("privateKeyPath", String(localized: "Private Key"))
            ]
            : []
        let rest = object.keys.filter { name in name != "id" && !known.contains { $0.key == name } }.sorted()
        func shown(_ value: Any, _ name: String) -> String {
            let words = member(value, key: name)
            guard key == "ssh_config/jump_hosts", !(value is NSNull), value as? String != "" else { return words }
            return isRead("/sshConfig/jumpHosts/0/" + escaped(name), sortedJSON(value)) ? words : notUsed(words)
        }
        let pairs = known.compactMap { entry in object[entry.key].map { (entry.label, shown($0, entry.key)) } }
            + rest.map { name in (visible(name), shown(object[name] as Any, name)) }
        return pairs.map { String(format: String(localized: "%1$@: %2$@"), $0.0, $0.1) }.joined(separator: ", ")
    }

    private static func member(_ value: Any, key: String) -> String {
        switch value {
        case is NSNull:
            return String(localized: "Not set")
        case let number as NSNumber where isBool(number):
            return number.boolValue ? String(localized: "On") : String(localized: "Off")
        case let number as NSNumber:
            return number.stringValue
        case let text as String where key == "authMethod":
            return text.isEmpty ? String(localized: "Empty") : jumpMethod(text) ?? notRecognized(text)
        case let text as String where key == "host" && !text.isEmpty:
            return visible(ConnectionDestinationText.shownHost(text))
        case let text as String:
            return text.isEmpty ? String(localized: "Empty") : visible(text)
        default:
            guard JSONSerialization.isValidJSONObject(value),
                  let data = try? JSONSerialization.data(withJSONObject: value, options: [.sortedKeys, .withoutEscapingSlashes])
            else { return String(localized: "Not set") }
            return String(bytes: data, encoding: .utf8).map(visible) ?? String(localized: "Not set")
        }
    }

    private static func code(_ value: Any) -> SyncApprovalItem.Value {
        guard JSONSerialization.isValidJSONObject(value),
              let data = try? JSONSerialization.data(withJSONObject: value, options: [.sortedKeys, .withoutEscapingSlashes])
        else { return .notSet }
        guard let json = String(bytes: data, encoding: .utf8) else { return .notSet }
        return .code(TeamLibraryConflictText.visible(json, keepingLineBreaks: false))
    }

    private static func visible(_ text: String) -> String {
        TeamLibraryConflictText.visible(text, keepingLineBreaks: false)
    }

    // MARK: - Intro

    // A team record's pull, never the person's own devices: their changes apply with no approval (core ADR 0114). Who in
    // the team made the change is not known here.
    nonisolated static var intro: String {
        String(
            localized: """
                These changes came from your team. They can change where a Team Library connection signs in, its \
                Safe Mode, or its AI policy, so nothing here applies on this Mac until you approve it.
                """
        )
    }

    // MARK: - Counts

    // The status line, the Welcome window and the sheet say it the same way. Two keys rather than inflection markup,
    // which reads verbatim when a catalog lacks it.
    nonisolated static func waitingLine(_ count: Int) -> String {
        count == 1
            ? String(localized: "1 change needs your approval")
            : String.localizedStringWithFormat(String(localized: "%lld changes need your approval"), Int64(count))
    }

    nonisolated static func approvingLine(_ count: Int) -> String {
        count == 1
            ? String(localized: "Approving 1 change…")
            : String.localizedStringWithFormat(String(localized: "Approving %lld changes…"), Int64(count))
    }

    // MARK: - Spoken

    static func spoken(_ value: SyncApprovalItem.Value) -> String {
        switch value {
        case .text(let text), .code(let text): text
        case .lines(let lines): lines.joined(separator: "; ")
        case .empty: String(localized: "Empty")
        case .notSet: String(localized: "Not set")
        case .hidden: String(localized: "Hidden")
        }
    }

    // What VoiceOver reads for one field: its label and the change, never only the new value.
    static func spoken(_ row: SyncApprovalItem.Row) -> String {
        let change = row.from.map { from in
            String(format: String(localized: "%1$@, from %2$@ to %3$@"), row.label, spoken(from), spoken(row.to))
        } ?? String(format: String(localized: "%1$@: %2$@"), row.label, spoken(row.to))
        if row.changedOutOfSight {
            return String(format: String(localized: "%@, changed in a part not shown"), change)
        }
        return row.leavesOut ? String(format: String(localized: "%@, part not shown"), change) : change
    }

    // Why a row may not say all: two values that read alike seem to change nothing, and a part left out may matter.
    static func note(of row: SyncApprovalItem.Row) -> String? {
        if row.changedOutOfSight { return changedOutOfSightNote }
        return row.leavesOut ? String(localized: "(part not shown)") : nil
    }

    static var changedOutOfSightNote: String {
        String(localized: "(changed in a part not shown)")
    }

    static var nothingShown: String {
        String(localized: "This version of TablePro can't show what changed here. Update TablePro to review it.")
    }
}
