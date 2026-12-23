import SwiftUI
import TableProModels

struct ConnectionColorPicker: View {
    @Environment(\.colorScheme) private var colorScheme
    @Binding var selection: ConnectionColor

    var body: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 12) {
                ForEach(ConnectionColor.allCases) { color in
                    Button {
                        selection = color
                    } label: {
                        swatch(for: color)
                            .overlay {
                                if selection == color {
                                    Circle()
                                        .strokeBorder(Color.primary, lineWidth: 2)
                                        .padding(-5)
                                }
                            }
                            .frame(minWidth: 44, minHeight: 44)
                            .contentShape(Circle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel(Text(Self.accessibilityName(for: color)))
                    .accessibilityAddTraits(selection == color ? .isSelected : [])
                }
            }
            .padding(.vertical, 4)
        }
    }

    // None is the absence of a color, and a filled gray circle reads as Gray. The slash takes the checkmark's place, so
    // the ring says it is chosen.
    @ViewBuilder
    private func swatch(for color: ConnectionColor) -> some View {
        if color == .none {
            Image(systemName: "circle.slash")
                .resizable()
                .scaledToFit()
                .foregroundStyle(.secondary)
                .frame(width: 28, height: 28)
        } else {
            Circle()
                .fill(Self.swiftUIColor(for: color))
                .frame(width: 28, height: 28)
                .overlay {
                    if selection == color {
                        Image(systemName: "checkmark")
                            .font(.caption.bold())
                            .foregroundStyle(Self.needsDarkCheckmark(on: color, in: colorScheme) ? Color.black : Color.white)
                    }
                }
        }
    }

    // White stays under 3:1 on these. Gray is light only in light mode.
    static func needsDarkCheckmark(on color: ConnectionColor, in colorScheme: ColorScheme) -> Bool {
        switch color {
        case .yellow, .orange, .green: true
        case .gray: colorScheme == .light
        case .none, .red, .blue, .purple, .pink: false
        }
    }

    static func swiftUIColor(for color: ConnectionColor) -> Color {
        switch color {
        case .none: return .gray
        case .red: return .red
        case .orange: return .orange
        case .yellow: return .yellow
        case .green: return .green
        case .blue: return .blue
        case .purple: return .purple
        case .pink: return .pink
        case .gray: return Color(.systemGray3)
        }
    }

    private static func accessibilityName(for color: ConnectionColor) -> LocalizedStringResource {
        switch color {
        case .none: LocalizedStringResource("None")
        case .red: LocalizedStringResource("Red")
        case .orange: LocalizedStringResource("Orange")
        case .yellow: LocalizedStringResource("Yellow")
        case .green: LocalizedStringResource("Green")
        case .blue: LocalizedStringResource("Blue")
        case .purple: LocalizedStringResource("Purple")
        case .pink: LocalizedStringResource("Pink")
        case .gray: LocalizedStringResource("Gray")
        }
    }
}
