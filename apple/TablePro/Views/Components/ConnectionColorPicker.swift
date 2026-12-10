//
//  ConnectionColorPicker.swift
//  TablePro
//

import SwiftUI

// One color control for connections, groups and tags: a pop-up with a tinted symbol per color, so arrow keys,
// type-select and VoiceOver's color names come from the system.
struct ConnectionColorPicker<Label: View>: View {
    @Binding var selection: ConnectionColor
    var includesNone = true
    var symbolName = "app.fill"
    @ViewBuilder let label: () -> Label

    var body: some View {
        Picker(selection: $selection) {
            if includesNone {
                item(.none)
                Divider()
            }
            ForEach(ConnectionColor.allCases.filter { !$0.isDefault }) { color in
                item(color)
            }
        } label: {
            label()
        }
    }

    @ViewBuilder
    private func item(_ color: ConnectionColor) -> some View {
        if let image = ConnectionLibrarySymbols.image(systemName: color.isDefault ? "app.dashed" : symbolName, color: color) {
            SwiftUI.Label {
                Text(verbatim: color.displayName)
            } icon: {
                Image(nsImage: image)
            }
            .tag(color)
        } else {
            Text(verbatim: color.displayName).tag(color)
        }
    }
}
