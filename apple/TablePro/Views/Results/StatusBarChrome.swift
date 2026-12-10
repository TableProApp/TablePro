import AppKit
import SwiftUI

// The one owner of what a bottom status bar looks like, so every bar has the same height and material.
enum StatusBarChrome {
    // Measured off Finder's own status bar through the accessibility API.
    static let height: CGFloat = 28
    static let horizontalPadding: CGFloat = 10
    static let clusterSpacing: CGFloat = 8
}

// A material, not a flat color: AppKit desaturates it when the window stops being key, and a `Color` never does.
private struct StatusBarMaterial: NSViewRepresentable {
    func makeNSView(context: Context) -> NSVisualEffectView {
        let view = NSVisualEffectView()
        view.material = .windowBackground
        view.blendingMode = .withinWindow
        view.state = .followsWindowActiveState
        return view
    }

    func updateNSView(_ nsView: NSVisualEffectView, context: Context) {}
}

// The material does not follow a custom window color, so over a themed backdrop the bar draws none.
private struct StatusBarChromeModifier: ViewModifier {
    @ObservedObject private var themeEngine = ThemeEngine.shared
    @Environment(\.colorSchemeContrast) private var contrast
    @Environment(\.isOnSplitItem) private var isOnSplitItem

    func body(content: Content) -> some View {
        let isThemed = ThemeBackdropState.isThemed(highContrast: contrast == .increased, onSplitItem: isOnSplitItem)
        return VStack(spacing: 0) {
            Divider()
            content
                .padding(.horizontal, StatusBarChrome.horizontalPadding)
                .frame(maxWidth: .infinity, alignment: .leading)
                .frame(height: StatusBarChrome.height)
        }
        .background {
            if !isThemed {
                StatusBarMaterial()
            }
        }
    }
}

extension View {
    func statusBarChrome() -> some View {
        modifier(StatusBarChromeModifier())
    }
}
