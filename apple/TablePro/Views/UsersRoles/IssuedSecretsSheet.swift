import SwiftUI

// What the server made and gives out only once. Escape does nothing, and Return closes it only after every key was
// copied: the Return that saved the review can still be on its way.
struct IssuedSecretsSheet: View {
    let secrets: [IssuedPrincipalSecret]
    // Why the save stopped after the server had made these.
    let failure: String?
    let onDone: () -> Void

    @State private var copied: Set<IssuedPrincipalSecret.ID> = []

    var body: some View {
        DialogScaffold(
            secrets.count == 1 ? String(localized: "Key Created") : String(localized: "Keys Created"),
            lead: secrets.count == 1
                ? String(localized: "Copy this key now. The server won't show it again.")
                : String(localized: "Copy these keys now. The server won't show them again.")
        ) {
            VStack(alignment: .leading) {
                Form {
                    ForEach(secrets) { secret in
                        IssuedSecretRow(secret: secret) { copied.insert(secret.id) }
                    }
                }
                .formStyle(.grouped)
                if let failure {
                    InlineErrorBanner(message: failure)
                }
            }
        } actions: {
            Button(String(localized: "Done"), action: onDone)
                .keyboardShortcut(for: copied.count == secrets.count ? .defaultAction : .none)
                .primaryActionStyle()
                .accessibilityIdentifier("usersroles-issued-done")
        }
        .fittedSheet(minWidth: 520, idealWidth: 600)
        .interactiveDismissDisabled()
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("usersroles-issued-sheet")
    }
}

private struct IssuedSecretRow: View {
    let secret: IssuedPrincipalSecret
    let onCopy: () -> Void

    @State private var isRevealed = false

    var body: some View {
        LabeledContent {
            OneTimeSecretField(
                shown: isRevealed ? secret.value : OneTimeSecretField.masked(secret.value, keeping: 4),
                secret: secret.value,
                isRevealed: $isRevealed,
                labels: OneTimeSecretField.Labels(
                    reveal: String(localized: "Reveal key"),
                    hide: String(localized: "Hide key"),
                    copy: String(localized: "Copy key")
                ),
                copyIdentifier: "usersroles-issued-copy",
                onCopy: onCopy
            )
        } label: {
            Text(verbatim: secret.principal.displayName)
        }
    }
}
