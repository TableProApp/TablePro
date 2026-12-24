import AppKit
import SwiftUI
import TableProUIModels

// Four choices and a switch for the two that ask; each stored level is one choice and one switch position. A level
// missing from `allowedLevels` is a choice, or a switch position, that cannot be picked.
internal struct SafeModePicker: View {
    @Binding private var level: SafeModeLevel
    private let allowedLevels: [SafeModeLevel]

    @State private var proof = DeviceOwnerProof.current
    // Kept while Off or Read-Only is chosen, so going back to an Ask choice brings the switch back as it was.
    @State private var remembersEveryStatement: Bool?

    internal init(level: Binding<SafeModeLevel>, allowedLevels: [SafeModeLevel] = SafeModeLevel.allCases) {
        _level = level
        self.allowedLevels = allowedLevels
    }

    private var current: SafeModePresentation { level.presentation }

    private var options: SafeModeOptions {
        SafeModeOptions(allowedStoredValues: allowedLevels.map(\.rawValue))
    }

    private var asksForEveryStatement: Bool {
        current.tile.asks ? current.asksForEveryStatement : (remembersEveryStatement ?? false)
    }

    internal var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            VStack(spacing: 8) {
                ForEach(SafeModeTile.allCases) { tile in
                    tileToggle(tile)
                }
            }
            .accessibilityElement(children: .contain)
            .accessibilityLabel(String(localized: "Safe Mode"))

            HStack {
                VStack(alignment: .leading, spacing: 2) {
                    Text(verbatim: SafeModeLevel.everyStatementTitle)
                    Text(verbatim: SafeModeLevel.everyStatementDetail)
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                }
                .accessibilityHidden(true)
                Spacer(minLength: 8)
                Toggle(SafeModeLevel.everyStatementTitle, isOn: everyStatementBinding)
                    .toggleStyle(.switch)
                    .labelsHidden()
                    .accessibilityHint(SafeModeLevel.everyStatementDetail)
                    .accessibilityIdentifier("safe-mode-every-statement")
            }
            .disabled(!options.offersEveryStatementSwitch(at: current))
        }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
            // Touch ID set up or locked out in System Settings renames the proof choice.
            proof = .current
        }
    }

    private func tileToggle(_ tile: SafeModeTile) -> some View {
        Toggle(isOn: tileBinding(tile)) {
            Label {
                VStack(alignment: .leading, spacing: 2) {
                    Text(verbatim: tile.title(proof: proof))
                    Text(verbatim: tile.detail(asksForEveryStatement: asksForEveryStatement))
                        .font(.subheadline)
                }
            } icon: {
                Image(systemName: tile.symbolName(proof: proof))
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .toggleStyle(.button)
        .buttonBorderShape(.roundedRectangle)
        .flexibleButtonSizing()
        .controlSize(.large)
        .disabled(!options.offers(tile))
        .accessibilityIdentifier("safe-mode-\(tile.rawValue)")
    }

    // A choice turns on only: picking the chosen one again changes nothing, as a radio group does.
    private func tileBinding(_ tile: SafeModeTile) -> Binding<Bool> {
        Binding(
            get: { current.tile == tile },
            set: { isOn in
                guard isOn, tile != current.tile,
                      let chosen = options.choosing(tile, asksForEveryStatement: asksForEveryStatement) else { return }
                if current.tile.asks { remembersEveryStatement = current.asksForEveryStatement }
                level = SafeModeLevel(chosen)
            }
        )
    }

    private var everyStatementBinding: Binding<Bool> {
        Binding(
            get: { asksForEveryStatement },
            set: { isOn in
                guard let chosen = options.settingEveryStatement(isOn, at: current) else { return }
                remembersEveryStatement = isOn
                level = SafeModeLevel(chosen)
            }
        )
    }
}
