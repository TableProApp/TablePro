import SwiftUI
import TableProOracleCore

struct ConnectionTestBar: View {
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    let viewModel: ConnectionFormViewModel
    let runTest: () -> Void

    @State private var resultHeight: CGFloat = 0

    // A server's own message can run long, and the bar must leave the form in reach.
    private static let maximumResultHeight: CGFloat = 160

    var body: some View {
        VStack(spacing: 8) {
            if let result = viewModel.testResult {
                HStack(alignment: .top, spacing: 8) {
                    ScrollView {
                        resultText(result)
                            .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { resultHeight = $0 }
                    }
                    .scrollBounceBehavior(.basedOnSize)
                    .frame(height: min(resultHeight, Self.maximumResultHeight))
                    dismissButton
                }
            }
            testButton
        }
        .padding(.horizontal)
        .padding(.vertical, 8)
        // Twice the usual size, as far as text has to grow: larger, the bar covers the form it tests.
        .dynamicTypeSize(...DynamicTypeSize.accessibility3)
    }

    private var testButton: some View {
        Button(action: runTest) {
            HStack {
                if viewModel.isTesting {
                    ProgressView()
                        .controlSize(.small)
                    Text("Testing…")
                } else if dynamicTypeSize.isAccessibilitySize {
                    // The symbol would cost the name a line, and the form the room of one.
                    Text("Test Connection")
                } else {
                    Label("Test Connection", systemImage: "antenna.radiowaves.left.and.right")
                }
            }
            .frame(maxWidth: .infinity)
        }
        .buttonStyle(.bordered)
        .controlSize(.large)
        .disabled(viewModel.isTesting || !viewModel.canSave)
    }

    private var dismissButton: some View {
        Button {
            viewModel.dismissTestResult()
        } label: {
            Image(systemName: "xmark")
                .foregroundStyle(Color.secondary)
                .frame(width: 44, height: 44)
                .contentShape(Rectangle())
        }
        .buttonStyle(.borderless)
        .accessibilityLabel(Text("Dismiss"))
    }

    private func resultText(_ result: ConnectionFormViewModel.TestResult) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Image(systemName: result.success ? "checkmark.circle.fill" : "xmark.circle.fill")
                .foregroundStyle(result.success ? .green : .red)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 4) {
                Text(verbatim: result.message)
                    .font(.footnote)
                if let serverVersion = result.serverVersion {
                    Text(String(format: String(localized: "Server version %@"), serverVersion))
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
                if let recovery = result.recovery {
                    Text(verbatim: recovery)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
                if result.localNetwork != nil {
                    OpenSettingsButton()
                        .font(.footnote)
                        .buttonStyle(.borderless)
                        .frame(minHeight: 44)
                }
                if let suggested = result.suggestedOracleMode {
                    Button(suggested == .sid
                        ? String(localized: "Use SID Instead")
                        : String(localized: "Use Service Name Instead")) {
                        viewModel.oracleConnectionType = suggested
                        runTest()
                    }
                    .font(.footnote)
                    .buttonStyle(.borderless)
                    .frame(minHeight: 44)
                }
            }
            Spacer(minLength: 0)
        }
        .padding(.vertical, 4)
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}
