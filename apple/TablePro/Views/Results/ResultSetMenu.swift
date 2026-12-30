//
//  ResultSetMenu.swift
//  TablePro
//

import SwiftUI

struct ResultSetActions {
    let activate: (UUID) -> Void
    let togglePin: (UUID) -> Void
    let compare: (UUID) -> Void
    let close: (UUID) -> Void
    let closeOthers: (UUID) -> Void
    let closeAll: () -> Void
    let export: (() -> Void)?

    init(
        activate: @escaping (UUID) -> Void,
        togglePin: @escaping (UUID) -> Void,
        compare: @escaping (UUID) -> Void,
        close: @escaping (UUID) -> Void,
        closeOthers: @escaping (UUID) -> Void,
        closeAll: @escaping () -> Void,
        export: (() -> Void)? = nil
    ) {
        self.activate = activate
        self.togglePin = togglePin
        self.compare = compare
        self.close = close
        self.closeOthers = closeOthers
        self.closeAll = closeAll
        self.export = export
    }

    static var none: ResultSetActions {
        ResultSetActions(
            activate: { _ in },
            togglePin: { _ in },
            compare: { _ in },
            close: { _ in },
            closeOthers: { _ in },
            closeAll: {},
            export: nil
        )
    }
}

// Lists every result and acts on the current one. A tab row cannot do the second: no stock control tells which segment was right-clicked.
struct ResultSetMenu: View {
    let model: ResultSetMenuModel
    let isSpelledOut: Bool
    let actions: ResultSetActions

    var body: some View {
        Menu {
            // An inline picker draws the system checkmark on the result the pane shows (HIG Menus).
            Picker(String(localized: "Results"), selection: activeSelection) {
                ForEach(model.entries) { entry in
                    Text(model.displayLabel(of: entry)).tag(Optional(entry.id))
                }
            }
            .pickerStyle(.inline)
            .labelsHidden()

            if let active = model.activeEntry {
                Divider()

                Toggle(String(localized: "Pin Result"), isOn: Binding(
                    get: { active.isPinned },
                    set: { _ in actions.togglePin(active.id) }
                ))

                if let export = actions.export {
                    Button(String(localized: "Export Result…")) { export() }
                        .disabled(!model.canExport(active))
                }

                Button(String(localized: "Compare Result With…")) { actions.compare(active.id) }
                    .disabled(!model.canCompare(active))

                Button(String(localized: "Close Result")) { actions.close(active.id) }
                    .disabled(!model.canClose(active))

                Button(String(localized: "Close Other Results")) { actions.closeOthers(active.id) }
                    .disabled(!model.canCloseOthers(active))

                Button(String(localized: "Close All Results")) { actions.closeAll() }
                    .disabled(!model.canCloseAll)
            }
        } label: {
            HStack(spacing: 4) {
                if model.activeEntry?.isPinned == true {
                    Image(systemName: "pin.fill")
                        .imageScale(.small)
                }
                Text(isSpelledOut ? model.title : model.compactTitle)
            }
            .accessibilityLabel(model.title)
        }
        .menuStyle(.button)
        .accessoryBarStyle()
        .controlSize(.small)
        .fixedSize()
        .help(String(localized: "Choose which result this pane shows"))
        .accessibilityIdentifier("result-set-menu")
    }

    private var activeSelection: Binding<UUID?> {
        Binding(
            get: { model.activeEntry?.id },
            set: { id in
                if let id {
                    actions.activate(id)
                }
            }
        )
    }
}
