import SwiftUI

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
                    // NSApp.applicationIconImage already reflects the selection. Finder still knows the original.
                    Image(nsImage: icon.overrideImage(in: .main) ?? NSWorkspace.shared.icon(forFile: Bundle.main.bundlePath))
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
                .onHover { inside in hovered = inside ? icon : nil }
                .help(icon.title)
                .accessibilityLabel(icon.title)
                .accessibilityAddTraits(selected ? .isSelected : [])
                .accessibilityIdentifier("appearance-icon-\(icon.rawValue)")
            }
        }
    }
}
