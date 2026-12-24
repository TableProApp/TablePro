import SwiftUI

struct LockScreenView: View {
    @Environment(AppLockState.self) private var lockState
    @State private var isAuthenticating = false
    @State private var didFail = false
    @ScaledMetric(relativeTo: .largeTitle) private var symbolSize: CGFloat = 56

    var body: some View {
        ZStack {
            Rectangle()
                .fill(.regularMaterial)
                .ignoresSafeArea()

            // Scrolls once the largest text sizes or a short window leave no room for the button.
            ScrollView {
                VStack(spacing: 24) {
                    Image(systemName: "lock.fill")
                        .font(.system(size: symbolSize))
                        .foregroundStyle(.tint)
                        .symbolRenderingMode(.hierarchical)
                        .accessibilityHidden(true)

                    VStack(spacing: 6) {
                        Text("TablePro Is Locked")
                            .font(.title2.weight(.semibold))
                            .accessibilityAddTraits(.isHeader)
                        Text("Authenticate to access your database connections.")
                            .font(.subheadline)
                            .foregroundStyle(.secondary)
                    }
                    .multilineTextAlignment(.center)

                    Button {
                        Task { await unlock() }
                    } label: {
                        Label(buttonTitle, systemImage: biometrySymbol)
                    }
                    .mainActionButton()
                    .disabled(isAuthenticating)
                }
                .padding(.horizontal, 32)
                .padding(.vertical, 24)
                .frame(maxWidth: .infinity)
            }
            .defaultScrollAnchor(.center, for: .alignment)
            .scrollBounceBehavior(.basedOnSize)
        }
        .task { await unlock() }
    }

    private var buttonTitle: String {
        didFail ? String(localized: "Try Again") : String(localized: "Unlock")
    }

    private var biometrySymbol: String {
        switch lockState.biometry {
        case .faceID: "faceid"
        case .touchID: "touchid"
        case .opticID: "opticid"
        case .unavailable: "lock.open"
        }
    }

    private func unlock() async {
        guard !isAuthenticating, lockState.isLocked else { return }
        isAuthenticating = true
        defer { isAuthenticating = false }
        didFail = !(await lockState.unlock())
    }
}

struct PrivacyCoverView: View {
    @ScaledMetric(relativeTo: .largeTitle) private var symbolSize: CGFloat = 44

    var body: some View {
        Rectangle()
            .fill(.regularMaterial)
            .ignoresSafeArea()
            .overlay {
                Image(systemName: "lock.fill")
                    .font(.system(size: symbolSize))
                    .foregroundStyle(.secondary)
                    .accessibilityHidden(true)
            }
    }
}
