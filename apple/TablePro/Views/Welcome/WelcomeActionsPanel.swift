import SwiftUI
import TableProFFI

internal struct WelcomeActions {
    let newConnection: () -> Void
    let openSampleDatabase: () -> Void
    let runImport: (ImportCommand) -> Void
}

// The one place the app introduces itself: its icon, name and version over the three ways to start.
struct WelcomeActionsPanel: View {
    @ObservedObject private var general = AppSettingsManager.shared.generalSlice
    let actions: WelcomeActions

    var body: some View {
        VStack(spacing: 0) {
            Spacer(minLength: 24)
            identity
                .layoutPriority(1)
            Spacer(minLength: 28)
            buttons
            Spacer(minLength: 24)
            // Xcode's Welcome window sets its launch checkbox at small size too.
            Toggle(String(localized: "Show this window when TablePro opens"), isOn: showsAtLaunch)
                .controlSize(.small)
                .accessibilityIdentifier("welcome-shows-at-launch")
        }
        .padding(.horizontal, 24)
        .padding(.bottom, 20)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    // A short window takes a smaller icon, then none, so the buttons and the launch checkbox stay in view. Only the icon
    // changes, so the controls keep their identity and keyboard focus while the window resizes.
    private var identity: some View {
        VStack(spacing: 6) {
            ViewThatFits(in: .vertical) {
                appIcon(size: 128)
                appIcon(size: 64)
                Color.clear.frame(width: 0, height: 0)
            }
            Text(verbatim: "TablePro")
                .font(.largeTitle.bold())
            Text(String(format: String(localized: "Version %@"), Bundle.main.displayVersion))
                .font(.title3)
                .foregroundStyle(.secondary)
                .accessibilityIdentifier("welcome-version-line")
            SupportPromptLink(referrer: .welcome)
                .font(.callout)
        }
    }

    private func appIcon(size: CGFloat) -> some View {
        Image(nsImage: NSApp.applicationIconImage)
            .resizable()
            .frame(width: size, height: size)
            .accessibilityHidden(true)
    }

    private var buttons: some View {
        VStack(spacing: 10) {
            Button(action: actions.newConnection) {
                Label(String(localized: "New Connection…"), systemImage: "plus")
                    .frame(maxWidth: .infinity)
            }
            .primaryActionStyle()
            .accessibilityIdentifier("welcome-new-connection")

            Button(action: actions.openSampleDatabase) {
                Label(String(localized: "Open Sample Database"), systemImage: "shippingbox")
                    .frame(maxWidth: .infinity)
            }
            .secondaryActionStyle()
            .accessibilityIdentifier("welcome-open-sample")

            Menu {
                ForEach(Array(ImportCommand.groups.enumerated()), id: \.offset) { index, group in
                    if index > 0 {
                        Divider()
                    }
                    ForEach(group, id: \.self) { command in
                        Button(command.title) { actions.runImport(command) }
                    }
                }
            } label: {
                Label(String(localized: "Import Connections…"), systemImage: "square.and.arrow.down")
                    .frame(maxWidth: .infinity)
            }
            .menuStyle(.button)
            .secondaryActionStyle()
            .accessibilityIdentifier("welcome-import-menu")
            .menuAccessibilityLabel(String(localized: "Import Connections…"))
        }
        .flexibleButtonSizing()
        .heroControlSize()
    }

    private var showsAtLaunch: Binding<Bool> {
        Binding(
            get: { general.value.startupBehavior == .showWelcome },
            set: { general.value.startupBehavior = $0 ? .showWelcome : .reopenLast }
        )
    }
}
