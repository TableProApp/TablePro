import SwiftUI
import TableProModels

// The one menu for rows as text: Copy as, then Share as, each with the formats the engine takes.
struct CopyShareMenu: View {
    enum Arrangement {
        // Beside other commands.
        case submenus
        // In a menu of its own.
        case sections
    }

    let databaseType: DatabaseType
    var arrangement = Arrangement.submenus
    // The screen opens the share sheet with it. A ShareLink in a menu opens from the window's root, so in a sheet it does
    // nothing.
    @Binding var shared: SharedText?
    // Throws once it has shown why.
    let text: @MainActor @Sendable (ExportFormat) async throws -> String

    var body: some View {
        switch arrangement {
        case .submenus:
            Menu("Copy as", systemImage: "doc.on.doc") { copyItems }
            Menu("Share as", systemImage: "square.and.arrow.up") { shareItems }
        case .sections:
            Section("Copy as") { copyItems }
            Section("Share as") { shareItems }
        }
    }

    private var formats: [ExportFormat] { ExportFormat.offered(for: databaseType) }

    private var copyItems: some View {
        ForEach(formats) { format in
            Button(format.rawValue) {
                Task {
                    guard let text = try? await text(format) else { return }
                    ClipboardExporter.copyToClipboard(text)
                }
            }
        }
    }

    private var shareItems: some View {
        ForEach(formats) { format in
            Button(format.rawValue) {
                Task {
                    guard let text = try? await text(format) else { return }
                    shared = SharedText(text: text)
                }
            }
        }
    }
}
