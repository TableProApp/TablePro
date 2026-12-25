//
//  JumpHostSections.swift
//  TablePro
//

import SwiftUI
import TableProSSHConfig

struct JumpHostFocus: Hashable {
    let hop: UUID
    let field: JumpHostField
}

// What a hop still lacks and the field to fix it in.
struct JumpHostIssue: Equatable {
    let field: JumpHostField
    let message: String
    let severity: NoticeSeverity
}

// The jump hosts of a connection or an SSH profile: the hops as an ordered list, then the selected hop's fields in a
// card of their own. `hostRow` is what the connection editor hangs its focus requests on.
struct JumpHostSections<HostRow: ViewModifier>: View {
    let hops: [SSHJumpHost]
    @Binding var selection: Set<UUID>
    @FocusState.Binding var focus: JumpHostFocus?
    let identifier: String
    let hop: (SSHJumpHost) -> Binding<SSHJumpHost>
    var issue: (UUID) -> JumpHostIssue? = { _ in nil }
    let onAdd: () -> Void
    let onRemove: (Set<UUID>) -> Void
    let onMove: (IndexSet, Int) -> Void
    let chooseKeyFile: (@escaping @MainActor (String) -> Void) -> Void
    let hostRow: (UUID) -> HostRow

    var body: some View {
        Section {
            list
        } header: {
            Text(String(localized: "Jump Hosts"))
        } footer: {
            FormFooter {
                Text(String(localized: """
                    TablePro connects through the jump hosts in order, then the SSH server. \
                    A jump host signs in with a key file or the SSH agent.
                    """))
            }
        }
        // Keyed by the hop, so another hop's fields are new ones and never keep the last hop's focus.
        ForEach(JumpHostSelection.edited(in: hops, selection: selection)) { edited in
            JumpHostFields(
                number: number(of: edited.id),
                hop: hop(edited),
                focus: $focus,
                identifier: "\(identifier)-\(number(of: edited.id))",
                issue: issue(edited.id),
                chooseKeyFile: chooseKeyFile,
                hostRow: hostRow(edited.id)
            )
        }
    }

    private var list: some View {
        EditorOrderedList(
            entries: hops,
            selection: $selection,
            identifier: identifier,
            accessibilityLabel: String(localized: "Jump Hosts"),
            addHelp: String(localized: "Add Jump Host"),
            removeHelp: String(localized: "Remove the selected jump hosts"),
            onAdd: onAdd,
            onRemove: onRemove,
            onMove: onMove,
            onPrimaryAction: { focus = JumpHostFocus(hop: $0, field: .host) }
        ) { entry, index in
            JumpHostListRow(hop: entry, number: index + 1, issue: issue(entry.id))
        } menu: { ids in
            if ids.count == 1, let index = hops.firstIndex(where: { ids.contains($0.id) }) {
                if index > 0 {
                    Button(String(localized: "Move Up")) { onMove(IndexSet(integer: index), index - 1) }
                }
                if index < hops.count - 1 {
                    Button(String(localized: "Move Down")) { onMove(IndexSet(integer: index), index + 2) }
                }
                if hops.count > 1 {
                    Divider()
                }
            }
            if !ids.isEmpty {
                Button(String(localized: "Remove")) { onRemove(ids) }
            }
        }
        .onAppear { settleSelection(in: hops.map(\.id)) }
        .onValueChange(of: hops.map(\.id)) { _, ids in settleSelection(in: ids) }
    }

    private func settleSelection(in ids: [UUID]) {
        let settled = JumpHostSelection.settled(selection, in: ids)
        guard settled != selection else { return }
        selection = settled
    }

    private func number(of id: UUID) -> Int {
        (hops.firstIndex { $0.id == id } ?? 0) + 1
    }
}

enum JumpHostSelection {
    // The fields belong to one hop: none show while several are selected, for a command that takes them all.
    static func edited(in hops: [SSHJumpHost], selection: Set<UUID>) -> [SSHJumpHost] {
        guard selection.count == 1 else { return [] }
        return hops.filter { selection.contains($0.id) }
    }

    // A list with hops opens on one, and a hop that is gone leaves the selection, so the fields are never lost to view.
    static func settled(_ selection: Set<UUID>, in ids: [UUID]) -> Set<UUID> {
        let kept = selection.intersection(ids)
        guard kept.isEmpty, let first = ids.first else { return kept }
        return [first]
    }
}

// The number is the one an issue names the hop by, and the order TablePro connects in.
private struct JumpHostListRow: View {
    let hop: SSHJumpHost
    let number: Int
    let issue: JumpHostIssue?

    private var signIn: String {
        guard hop.authMethod == .privateKey, !hop.privateKeyPath.isEmpty else { return hop.authMethod.displayName }
        return (hop.privateKeyPath as NSString).abbreviatingWithTildeInPath
    }

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Text(number, format: .number)
                .monospacedDigit()
                .foregroundStyle(.secondary)
            VStack(alignment: .leading, spacing: 2) {
                if hop.address.isEmpty {
                    Text(String(localized: "No Address"))
                        .foregroundStyle(.secondary)
                } else {
                    Text(verbatim: hop.address)
                        .lineLimit(1)
                        .truncationMode(.middle)
                        .help(hop.address)
                }
                Text(verbatim: signIn)
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                    .truncationMode(.middle)
            }
            Spacer(minLength: 8)
            if let issue {
                Image(systemName: issue.severity.symbolName)
                    .foregroundStyle(issue.severity.tint)
                    .help(issue.message)
                    .accessibilityLabel(issue.message)
            }
        }
    }
}

private struct JumpHostFields<HostRow: ViewModifier>: View {
    let number: Int
    @Binding var hop: SSHJumpHost
    @FocusState.Binding var focus: JumpHostFocus?
    let identifier: String
    let issue: JumpHostIssue?
    let chooseKeyFile: (@escaping @MainActor (String) -> Void) -> Void
    let hostRow: HostRow

    var body: some View {
        Section {
            TextField(text: $hop.host, prompt: Text(verbatim: "bastion.example.com")) {
                label(String(localized: "Host"), for: .host)
            }
            .autocorrectionDisabled()
            .focused($focus, equals: JumpHostFocus(hop: hop.id, field: .host))
            .accessibilityIdentifier("\(identifier)-host")
            .modifier(hostRow)

            TextField(text: portText, prompt: Text(verbatim: "22")) {
                label(String(localized: "Port"), for: .port)
            }
            .focused($focus, equals: JumpHostFocus(hop: hop.id, field: .port))
            .accessibilityIdentifier("\(identifier)-port")

            TextField(text: $hop.username, prompt: Text(verbatim: "admin")) {
                Text(String(localized: "Username"))
            }
            .autocorrectionDisabled()
            .accessibilityIdentifier("\(identifier)-username")

            Picker(selection: $hop.authMethod) {
                ForEach(SSHJumpAuthMethod.allCases) { method in
                    Text(method.displayName).tag(method)
                }
            } label: {
                Text(String(localized: "Method"))
            }
            .accessibilityIdentifier("\(identifier)-auth-method")

            if hop.authMethod == .privateKey {
                keyFileRow
            }
        } header: {
            Text(verbatim: String(format: String(localized: "Jump Host %lld"), Int64(number)))
        }
    }

    private var keyFileRow: some View {
        LabeledContent {
            HStack(spacing: 8) {
                TextField(
                    String(localized: "Key File"),
                    text: $hop.privateKeyPath,
                    prompt: Text(verbatim: "~/.ssh/id_ed25519")
                )
                .labelsHidden()
                .autocorrectionDisabled()
                .editorPathField(hop.privateKeyPath)
                .focused($focus, equals: JumpHostFocus(hop: hop.id, field: .keyFile))
                .accessibilityIdentifier("\(identifier)-key-file")
                Button(String(localized: "Choose…")) {
                    chooseKeyFile { hop.privateKeyPath = $0 }
                }
                .accessibilityIdentifier("\(identifier)-key-file-choose")
            }
        } label: {
            label(String(localized: "Key File"), for: .keyFile)
        }
    }

    // The hop's one issue sits under the field it is about.
    @ViewBuilder
    private func label(_ title: String, for field: JumpHostField) -> some View {
        Text(verbatim: title)
        if let issue, issue.field == field {
            NoticeLabel(issue.message, severity: issue.severity)
        }
    }

    // Digits only, so a stray letter never wipes the port the field shows.
    private var portText: Binding<String> {
        Binding(
            get: { hop.port.map(String.init) ?? "" },
            set: { text in
                let digits = String(text.filter { ("0"..."9").contains($0) }.prefix(5))
                hop.port = Int(digits)
            }
        )
    }
}
