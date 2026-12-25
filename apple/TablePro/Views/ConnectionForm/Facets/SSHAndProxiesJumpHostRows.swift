//
//  SSHAndProxiesJumpHostRows.swift
//  TablePro
//

import SwiftUI
import TableProSSHConfig

struct SSHAndProxiesJumpHostSections: View {
    @ObservedObject var store: ConnectionEditorStore

    @FocusState private var focus: JumpHostFocus?

    var body: some View {
        JumpHostSections(
            hops: store.draft.ssh.jumpHosts,
            selection: $store.selectedJumpHosts,
            focus: $focus,
            identifier: "connection-form-jump-hosts",
            hop: { store.tracking(store.jumpHostBinding($0.id), row: .builtIn(.jumpHost($0.id))) },
            issue: issue,
            onAdd: {
                let id = store.addJumpHost()
                store.focus(facet: .sshAndProxies, row: .builtIn(.jumpHost(id)))
            },
            onRemove: { ids in store.removeJumpHosts(ids) },
            onMove: { store.moveJumpHosts(fromOffsets: $0, toOffset: $1) },
            chooseKeyFile: chooseKeyFile,
            hostRow: { id in
                JumpHostFocusRow(id: id, store: store) {
                    focus = JumpHostFocus(hop: id, field: store.missingJumpHostField(id) ?? .host)
                }
            }
        )
    }

    private func issue(_ id: UUID) -> JumpHostIssue? {
        guard let issue = store.revealedIssue(for: .builtIn(.jumpHost(id))) else { return nil }
        return JumpHostIssue(
            field: store.missingJumpHostField(id) ?? .host,
            message: issue.message,
            severity: issue.noticeSeverity
        )
    }

    private func chooseKeyFile(_ onChoose: @escaping @MainActor (String) -> Void) {
        Task {
            let message = String(localized: "Choose a private key file")
            guard let path = await TransportFilePanel.chooseSSHKey(message: message, store: store) else { return }
            onChoose(path)
        }
    }
}

// The pane scrolls to the hop's first field, which then hands the focus to the field the hop lacks.
private struct JumpHostFocusRow: ViewModifier {
    let id: UUID
    let store: ConnectionEditorStore
    let focusField: @MainActor () -> Void

    private var row: EditorRow { .builtIn(.jumpHost(id)) }

    func body(content: Content) -> some View {
        content
            .id(row)
            .onEditorFocusRequest(row, store: store, perform: focusField)
    }
}
