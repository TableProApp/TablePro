import SwiftUI
import TableProTheme

internal enum MaterialRole {
    case toolbar

    var solidFallback: Color {
        switch self {
        case .toolbar:
            Color(nsColor: .controlBackgroundColor)
        }
    }
}

// The one rule for both settings, so a view that answers them by hand cannot drift from `themeMaterial`.
internal enum SolidSurfacePreference {
    internal static func prefersSolid(reduceTransparency: Bool, contrast: ColorSchemeContrast) -> Bool {
        reduceTransparency || contrast == .increased
    }
}

private struct AccessibleMaterialBackground: ViewModifier {
    let role: MaterialRole
    let material: Material

    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency
    @Environment(\.colorSchemeContrast) private var contrast

    func body(content: Content) -> some View {
        if SolidSurfacePreference.prefersSolid(reduceTransparency: reduceTransparency, contrast: contrast) {
            content.background(role.solidFallback)
        } else {
            content.background(material)
        }
    }
}

private struct AccessibleMaterialBackgroundShape<S: Shape>: ViewModifier {
    let role: MaterialRole
    let material: Material
    let shape: S

    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency
    @Environment(\.colorSchemeContrast) private var contrast

    func body(content: Content) -> some View {
        if SolidSurfacePreference.prefersSolid(reduceTransparency: reduceTransparency, contrast: contrast) {
            content.background(role.solidFallback, in: shape)
        } else {
            content.background(material, in: shape)
        }
    }
}

internal extension View {
    func themeMaterial(_ role: MaterialRole, _ material: Material) -> some View {
        modifier(AccessibleMaterialBackground(role: role, material: material))
    }

    func themeMaterial<S: Shape>(_ role: MaterialRole, _ material: Material, in shape: S) -> some View {
        modifier(AccessibleMaterialBackgroundShape(role: role, material: material, shape: shape))
    }
}
