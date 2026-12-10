import SwiftUI
import TableProModels
import TableProUIModels

extension SafeModeLevel {
    var presentation: SafeModePresentation {
        SafeModePresentation(storedValue: wireValue)
    }

    init(_ presentation: SafeModePresentation) {
        self.init(wireValue: presentation.storedValue, isReadOnly: false)
    }
}

extension DeviceOwnerProof {
    // With no passcode set the prompt can ask for nothing; the passcode is then what the person would set.
    static var current: DeviceOwnerProof {
        BiometricAuthService().proof ?? DeviceOwnerProof(biometry: nil, secret: .passcode)
    }
}

// A row naming the level that pushes the choice, as Settings pushes an app's Location access.
struct SafeModeRow: View {
    let title: LocalizedStringKey
    @Binding var level: SafeModeLevel

    var body: some View {
        NavigationLink {
            SafeModePicker(level: $level)
                .navigationTitle(title)
        } label: {
            LabeledContent(title) {
                Text(level.presentation.tile.title(proof: .current))
            }
        }
    }
}

// Four checkmarked choices and a switch for the two Ask choices, laid out as Location access lays out its choices and
// Precise Location.
struct SafeModePicker: View {
    @Binding var level: SafeModeLevel
    @Environment(\.scenePhase) private var scenePhase
    @State private var proof = BiometricAuthService().proof
    // Kept while Off or Read-Only is chosen, so going back to an Ask choice brings the switch back as it was.
    @State private var remembersEveryStatement: Bool?

    private var presentation: SafeModePresentation { level.presentation }
    private var shownProof: DeviceOwnerProof { proof ?? DeviceOwnerProof(biometry: nil, secret: .passcode) }

    private var asksForEveryStatement: Bool {
        presentation.tile.asks ? presentation.asksForEveryStatement : (remembersEveryStatement ?? false)
    }

    var body: some View {
        Form {
            Section {
                Picker(String(localized: "Safe Mode"), selection: tileBinding) {
                    ForEach(SafeModeTile.allCases) { tile in
                        SafeModeTileLabel(tile: tile, proof: shownProof, asksForEveryStatement: asksForEveryStatement)
                            .tag(tile)
                    }
                }
                .pickerStyle(.inline)
                .labelsHidden()
            } footer: {
                if presentation.tile == .askWithProof, proof == nil {
                    Text("This device has no passcode, so statements on this connection do not run until you set one in Settings.")
                }
            }

            Section {
                Toggle(SafeModePresentation.everyStatementTitle, isOn: everyStatementBinding)
                    .disabled(!presentation.tile.asks)
            }
        }
        .onChange(of: scenePhase) { _, phase in
            // A passcode or Face ID set up in Settings while this page was open renames the proof choice.
            if phase == .active { proof = BiometricAuthService().proof }
        }
    }

    private var tileBinding: Binding<SafeModeTile> {
        Binding(
            get: { presentation.tile },
            set: { tile in
                if presentation.tile.asks { remembersEveryStatement = presentation.asksForEveryStatement }
                level = SafeModeLevel(SafeModePresentation(tile: tile, asksForEveryStatement: asksForEveryStatement))
            }
        )
    }

    private var everyStatementBinding: Binding<Bool> {
        Binding(
            get: { asksForEveryStatement },
            set: { isOn in
                guard presentation.tile.asks else { return }
                remembersEveryStatement = isOn
                level = SafeModeLevel(SafeModePresentation(tile: presentation.tile, asksForEveryStatement: isOn))
            }
        )
    }
}

private struct SafeModeTileLabel: View {
    let tile: SafeModeTile
    let proof: DeviceOwnerProof
    let asksForEveryStatement: Bool

    var body: some View {
        Label {
            VStack(alignment: .leading, spacing: 2) {
                Text(tile.title(proof: proof))
                Text(tile.detail(asksForEveryStatement: asksForEveryStatement))
                    .font(.footnote)
                    .foregroundStyle(.secondary)
            }
        } icon: {
            Image(systemName: tile.symbolName(proof: proof))
        }
    }
}
