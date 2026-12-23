import SwiftUI

// Cache resolved preview images so hovering a tile doesn't query IconServices or the bundle again.
@MainActor
private enum DockIconPreviewCache {
    private static let systemImage = NSWorkspace.shared.icon(forFile: Bundle.main.bundlePath)
    private static let images: [DockIcon: NSImage] = Dictionary(
        uniqueKeysWithValues: DockIcon.allCases.map { icon in
            // NSApp.applicationIconImage already reflects the selection. Finder still knows the original.
            (icon, icon.overrideImage(in: .main) ?? systemImage)
        }
    )

    static func image(for icon: DockIcon) -> NSImage {
        images[icon] ?? systemImage
    }
}

struct DockIconPicker: View {
    @Binding var selection: DockIcon
    @State private var hovered: DockIcon?

    var body: some View {
        LazyVGrid(columns: Array(repeating: GridItem(.flexible()), count: 5), spacing: 8) {
            ForEach(DockIcon.allCases, id: \.self) { icon in
                let selected = selection == icon
                Button {
                    selection = icon
                } label: {
                    Image(nsImage: DockIconPreviewCache.image(for: icon))
                        .resizable()
                        .frame(width: 68, height: 68)
                        .background {
                            if selected || hovered == icon {
                                RoundedRectangle(cornerRadius: 16, style: .continuous)
                                    .fill(selected ? Color.accentColor.opacity(0.18) : Color.primary.opacity(0.07))
                            }
                        }
                        .overlay(alignment: .bottomTrailing) {
                            if selected {
                                Image(systemName: "checkmark.circle.fill")
                                    .font(.title3)
                                    .symbolRenderingMode(.palette)
                                    .foregroundStyle(.white, Color.accentColor)
                            }
                        }
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .onHover { inside in
                    if inside {
                        hovered = icon
                    } else if hovered == icon {
                        hovered = nil
                    }
                }
                .help(icon.title)
                .accessibilityLabel(icon.title)
                .accessibilityAddTraits(selected ? .isSelected : [])
                .accessibilityIdentifier("appearance-icon-\(icon.rawValue)")
            }
        }
    }
}
