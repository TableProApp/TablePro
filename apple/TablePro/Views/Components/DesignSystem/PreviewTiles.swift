import AppKit
import SwiftUI

// A choice between a few looks, as a row of pictures with their names below, the way System Settings > Appearance shows
// one. VoiceOver reads it as one group of selectable buttons.
struct PreviewTiles<Value: Hashable, Preview: View>: View {
    let label: String
    let choices: [Value]
    @Binding var selection: Value
    // Of the picture, so the ring around it stays even at the corners.
    let cornerRadius: CGFloat
    let title: (Value) -> String
    let identifier: (Value) -> String
    @ViewBuilder let preview: (Value) -> Preview

    @FocusState private var focused: Value?

    var body: some View {
        HStack(alignment: .top, spacing: 16) {
            ForEach(choices, id: \.self) { choice in
                tile(choice)
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel(label)
        .modifier(ArrowKeys(move: move))
    }

    private func tile(_ choice: Value) -> some View {
        let isSelected = selection == choice
        return Button {
            select(choice)
        } label: {
            Text(verbatim: title(choice))
        }
        .buttonStyle(PreviewTileStyle(preview: preview(choice), cornerRadius: cornerRadius, isSelected: isSelected))
        .focused($focused, equals: choice)
        .accessibilityAddTraits(isSelected ? .isSelected : [])
        .accessibilityIdentifier(identifier(choice))
    }

    private func select(_ choice: Value) {
        guard choice != selection else { return }
        selection = choice
    }

    private func move(_ direction: ArrowKeys.Direction) -> Bool {
        guard direction == .left || direction == .right else { return false }
        guard let index = choices.firstIndex(of: focused ?? selection) else { return false }
        let next = choices[min(max(index + (direction == .left ? -1 : 1), 0), choices.count - 1)]
        select(next)
        focused = next
        return true
    }
}

private struct PreviewTileStyle<Preview: View>: ButtonStyle {
    let preview: Preview
    let cornerRadius: CGFloat
    let isSelected: Bool

    func makeBody(configuration: Configuration) -> some View {
        PreviewTile(configuration: configuration, preview: preview, cornerRadius: cornerRadius, isSelected: isSelected)
    }
}

private struct PreviewTile<Preview: View>: View {
    let configuration: ButtonStyleConfiguration
    let preview: Preview
    let cornerRadius: CGFloat
    let isSelected: Bool

    @State private var isHovered = false

    private var ring: RoundedRectangle { RoundedRectangle(cornerRadius: cornerRadius + 3, style: .continuous) }

    var body: some View {
        VStack(spacing: 8) {
            preview
                .opacity(configuration.isPressed ? 0.85 : 1)
                .overlay {
                    ring
                        .strokeBorder(.tint, lineWidth: 3)
                        .padding(-4)
                        .opacity(isSelected ? 1 : 0)
                        .motionAnimation(.easeInOut(duration: 0.12), value: isSelected)
                }
                .overlay {
                    if isHovered, !isSelected {
                        ring
                            .strokeBorder(Color(nsColor: .separatorColor), lineWidth: 1)
                            .padding(-4)
                    }
                }
            configuration.label
                .font(isSelected ? .callout.weight(.semibold) : .callout)
        }
        .contentShape(Rectangle())
        .contentShape(.focusEffect, ring)
        .onHover { isHovered = $0 }
    }
}
