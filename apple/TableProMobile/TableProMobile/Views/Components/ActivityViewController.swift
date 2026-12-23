import SwiftUI
import UIKit

// Rows as text on their way to the share sheet. A file shares through ShareLink.
struct SharedText: Identifiable {
    let id = UUID()
    let text: String
}

extension View {
    func shareSheet(for shared: Binding<SharedText?>) -> some View {
        sheet(item: shared) { ActivityViewController(items: [$0.text]) }
    }
}

private struct ActivityViewController: UIViewControllerRepresentable {
    let items: [Any]

    func makeUIViewController(context: Context) -> UIActivityViewController {
        UIActivityViewController(activityItems: items, applicationActivities: nil)
    }

    func updateUIViewController(_ uiViewController: UIActivityViewController, context: Context) {}
}
