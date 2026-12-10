import SwiftUI

// A sheet over Settings > Account, or a step of the sign-in sheet with Back. Either way the key steps a removal opens
// show in its place, never as a sheet on it (HIG Sheets: one sheet at a time).
internal struct DeviceLimitView: View {
    struct Step {
        let back: () -> Void
        let resolved: () -> Void
        let leave: () -> Void
    }

    @StateObject private var model: DeviceLimitModel
    @Environment(\.dismiss) private var dismiss
    @Environment(\.openURL) private var openURL
    private let step: Step?

    init(model: @autoclosure @escaping () -> DeviceLimitModel, step: Step? = nil) {
        _model = StateObject(wrappedValue: model())
        self.step = step
    }

    var body: some View {
        ZStack {
            if let sheet = model.keys.sheet {
                AccountKeysSheetContent(sheet: sheet, model: model.keys)
            } else {
                deviceList
            }
        }
        .onChange(of: model.closes) { closes in
            guard closes else { return }
            if let step { step.resolved() } else { dismiss() }
        }
        .modifier(AccountKeysPresentations(model: model.keys, showsSheets: false))
        .alert(
            model.pendingRemoval.map { String(format: String(localized: "Remove “%@”?"), $0.name) } ?? "",
            isPresented: Binding(get: { model.pendingRemoval != nil }, set: { if !$0 { model.pendingRemoval = nil } }),
            presenting: model.pendingRemoval
        ) { row in
            Button(String(localized: "Remove"), role: .destructive) {
                Task { await model.remove(row) }
            }
            Button(String(localized: "Cancel"), role: .cancel) {}
        } message: { _ in
            Text("TablePro on that device signs out the next time it checks your account, and this Mac takes its place.")
        }
    }

    private var deviceList: some View {
        VStack(spacing: 0) {
            header

            Divider()

            Form {
                Section {
                    ForEach(model.rows) { row in
                        AccountDeviceRow(
                            device: row,
                            isRemoving: model.removing == row.id || model.keys.removingRow == row.id,
                            isDisabled: model.isBusy
                        ) {
                            Task { await model.requestRemoval(row) }
                        }
                    }

                    if let failure = model.failure {
                        NoticeLabel(failure)
                            .font(.subheadline)
                            .accessibilityElement(children: .combine)
                            .accessibilityIdentifier("device-limit-error")
                    }
                }
            }
            .formStyle(.grouped)
            // A grouped Form answers any proposal with the whole height, so it alone is capped.
            .frame(height: 260)

            Divider()

            DialogFooter {
                Button(String(localized: "Manage Devices…")) {
                    Task { await manageDevices() }
                }
            } actions: {
                if let step {
                    Button(String(localized: "Back"), action: step.back)
                        .accessibilityIdentifier("device-limit-back")
                }
                Button(String(localized: "Not Now"), action: leave)
                    .keyboardShortcut(.cancelAction)
                    .accessibilityIdentifier("device-limit-not-now")
            }
            .padding(16)
        }
        .frame(width: 480)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("device-limit-sheet")
    }

    private func leave() {
        if let step { step.leave() } else { dismiss() }
    }

    private func manageDevices() async {
        switch await model.devicesPlace() {
        case .portal(let url):
            openURL(url)
        case .accountDevices:
            leave()
            WindowOpener.shared.openSettings(SettingsLocation(page: .accountDevices))
        }
    }

    private var header: some View {
        HStack(alignment: .top, spacing: 12) {
            Image(systemName: "desktopcomputer")
                .font(.largeTitle)
                .foregroundStyle(.secondary)
                .accessibilityHidden(true)

            VStack(alignment: .leading, spacing: 4) {
                Text(verbatim: AccountDeviceText.inUseElsewhere(count: model.rows.count))
                    .font(.headline)

                Text("Remove one to use your plan on this Mac. Until then, TablePro works on the Free plan here.")
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }

            Spacer(minLength: 0)
        }
        .padding(20)
    }
}

internal enum AccountDeviceText {
    static func detail(system: String, lastSeenAt: Date) -> String {
        let seen = lastSeenAt.formatted(.relative(presentation: .named))
        guard !system.isEmpty else { return String(format: String(localized: "Last seen %@"), seen) }
        return String(format: String(localized: "%1$@, last seen %2$@"), system, seen)
    }

    // This Mac is the one showing the list, so it is seen now whatever the server last recorded.
    static func detail(system: String, lastSeenAt: Date, isThisDevice: Bool) -> String {
        guard isThisDevice else { return detail(system: system, lastSeenAt: lastSeenAt) }
        let thisMac = String(localized: "This Mac")
        let place = system.isEmpty ? thisMac : String(format: String(localized: "%1$@, %2$@"), thisMac, system)
        return detail(system: place, lastSeenAt: Date())
    }

    static func offlineFile(until date: Date) -> String {
        String(format: String(localized: "Offline file until %@"), date.formatted(date: .abbreviated, time: .omitted))
    }

    // The count is the devices the server named as holding the plan's slots.
    static func inUseElsewhere(count: Int) -> String {
        String(AttributedString(localized: "Your plan is in use on ^[\(count) other device](inflect: true)").characters)
    }
}
