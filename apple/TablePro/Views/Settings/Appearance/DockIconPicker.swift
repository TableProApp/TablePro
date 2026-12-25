import AppKit
import SwiftUI

struct DockIconPicker: View {
    @Binding var selection: DockIcon

    // The app's own icon image is already the chosen one. Finder still has the original.
    private static let images = Dictionary(uniqueKeysWithValues: DockIcon.allCases.map { icon in
        (icon, icon.overrideImage(in: .main) ?? NSWorkspace.shared.icon(forFile: Bundle.main.bundlePath))
    })

    var body: some View {
        LabeledContent {
            PreviewTiles(
                label: SettingsRow.dockIcon.title,
                choices: DockIcon.allCases,
                selection: $selection,
                cornerRadius: 12,
                title: \.title,
                identifier: { "dock-icon-\($0.rawValue)" }
            ) { icon in
                if let image = Self.images[icon] {
                    Image(nsImage: image)
                        .resizable()
                        .frame(width: 64, height: 64)
                        // An icon file has an empty margin on each side.
                        .padding(-6)
                }
            }
            .foregroundStyle(.primary)
            .padding(.vertical, 4)
        } label: {
            SettingsRowLabel(.dockIcon)
        }
    }
}
