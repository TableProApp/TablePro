import AppKit
import SwiftUI

// The icon the app shows in the Dock, redrawn when someone picks another one.
struct AppIconImage: View {
    let size: CGFloat
    @ObservedObject private var dockIcon = AppSettingsManager.shared.dockIconSlice

    init(size: CGFloat) {
        self.size = size
    }

    var body: some View {
        Image(nsImage: dockIcon.value.overrideImage(in: .main) ?? NSApp.applicationIconImage)
            .resizable()
            .interpolation(.high)
            .frame(width: size, height: size)
            .accessibilityHidden(true)
    }
}
