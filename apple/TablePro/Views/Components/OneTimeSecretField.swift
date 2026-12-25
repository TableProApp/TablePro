import SwiftUI

// A secret shown right after it was made, for the last time: hidden until asked for, and copied without showing it. The
// text cannot be selected, since a copy of a selection is not marked concealed and clipboard managers would keep it.
struct OneTimeSecretField: View {
    struct Labels {
        let reveal: String
        let hide: String
        let copy: String
    }

    let shown: String
    let secret: String
    @Binding var isRevealed: Bool
    let labels: Labels
    let copyIdentifier: String
    var onCopy: () -> Void = {}

    var body: some View {
        HStack(spacing: 8) {
            Text(verbatim: shown)
                .font(.body.monospaced())
                .lineLimit(1)
                .truncationMode(.middle)

            Button {
                isRevealed.toggle()
            } label: {
                Image(systemName: isRevealed ? "eye.slash" : "eye")
                    .iconControlArea()
            }
            .buttonStyle(.borderless)
            .accessibilityLabel(isRevealed ? labels.hide : labels.reveal)
            .help(isRevealed ? labels.hide : labels.reveal)

            Button(String(localized: "Copy")) {
                ClipboardService.shared.writeSecretText(secret)
                AccessibilityAnnouncement.post(String(localized: "Copied to clipboard"))
                onCopy()
            }
            .accessibilityLabel(labels.copy)
            .accessibilityIdentifier(copyIdentifier)
        }
    }

    static func masked(_ secret: String, keeping prefix: Int) -> String {
        String(secret.prefix(prefix)) + String(repeating: "\u{2022}", count: 24)
    }
}
