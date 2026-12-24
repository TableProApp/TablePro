import SwiftUI

// A borderless or plain button is only as big as its label, so a bare glyph measures 10 to 17 pt a side. This gives it the
// 20 pt a pointer needs, around the same glyph.
internal enum IconControlMetrics {
    internal static let minimumSide: CGFloat = 20
}

internal extension View {
    // For the image that is a whole button's label.
    func iconControlArea() -> some View {
        frame(minWidth: IconControlMetrics.minimumSide, minHeight: IconControlMetrics.minimumSide)
            .contentShape(Rectangle())
    }
}

internal struct IconControlLabelStyle: LabelStyle {
    internal func makeBody(configuration: Configuration) -> some View {
        Label(configuration)
            .labelStyle(.iconOnly)
            .iconControlArea()
    }
}

internal extension LabelStyle where Self == IconControlLabelStyle {
    // `.iconOnly` for a button with no bezel of its own.
    static var iconControl: IconControlLabelStyle { IconControlLabelStyle() }
}
