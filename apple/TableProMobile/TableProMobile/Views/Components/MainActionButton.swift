import SwiftUI

extension View {
    // The one main action of a first run page or of an empty, failed or locked screen. Only a page's own bottom bar
    // has a width to fill.
    func mainActionButton(fillsWidth: Bool = false) -> some View {
        modifier(MainActionButton(fillsWidth: fillsWidth))
    }

    // Beside a main action, so the two differ in style and not in size.
    func secondaryActionButton() -> some View {
        modifier(SecondaryActionButton())
    }
}

private struct MainActionButton: ViewModifier {
    let fillsWidth: Bool

    func body(content: Content) -> some View {
        if #available(iOS 26.0, *) {
            content
                .buttonStyle(.glassProminent)
                .buttonSizing(fillsWidth ? .flexible : .automatic)
                .controlSize(.extraLarge)
        } else if fillsWidth {
            content
                .buttonStyle(FullWidthProminentButtonStyle())
                .controlSize(.large)
        } else {
            content
                .buttonStyle(.borderedProminent)
                .controlSize(.large)
        }
    }
}

private struct SecondaryActionButton: ViewModifier {
    func body(content: Content) -> some View {
        if #available(iOS 26.0, *) {
            content
                .buttonStyle(.bordered)
                .controlSize(.extraLarge)
        } else {
            content
                .buttonStyle(.bordered)
                .controlSize(.large)
        }
    }
}

// The bordered bezel sizes to its label, so the full width has to go on the label, not the button.
private struct FullWidthProminentButtonStyle: PrimitiveButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        Button(role: configuration.role, action: configuration.trigger) {
            configuration.label
                .frame(maxWidth: .infinity)
        }
        .buttonStyle(.borderedProminent)
    }
}
