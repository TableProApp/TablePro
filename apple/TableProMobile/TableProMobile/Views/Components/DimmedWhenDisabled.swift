import SwiftUI

extension View {
    // A disabled list stops taking taps but draws its rows as before, so each row says it is unavailable itself.
    func dimmedWhenDisabled() -> some View {
        modifier(DimmedWhenDisabled())
    }
}

private struct DimmedWhenDisabled: ViewModifier {
    @Environment(\.isEnabled) private var isEnabled

    func body(content: Content) -> some View {
        content.opacity(isEnabled ? 1 : 0.5)
    }
}
