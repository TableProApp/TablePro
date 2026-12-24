//
//  SignInSheet.swift
//  TablePro
//

import AppKit
import SwiftUI

internal enum SignInCopy {
    // The emailed link opens the default browser, which the sign-in page never sees (clients.md, Code).
    static var codeHint: String {
        String(localized: "Signing in by email? Type the 6-digit code from the email in the sign-in sheet. The link in the email opens your browser instead.")
    }
}

// Sign in to tablepro.app or a company server, over Settings > Account or the setup guide's Sign In page. The
// company server address and the device list are steps of this sheet, never a sheet on it (HIG Sheets).
internal struct SignInSheet: View {
    // One width for every step, the device list too, so the sheet never changes width between them.
    static let width: CGFloat = 460

    @StateObject private var model: SignInModel
    @Environment(\.dismiss) private var dismiss
    @FocusState private var addressFocused: Bool
    private let authenticator: @MainActor () -> any WebAuthenticating
    private let keys: @MainActor () -> AccountKeysModel

    init(
        services: AccountServices,
        entersCompanyServer: Bool = false,
        authenticator: @escaping @MainActor () -> any WebAuthenticating = SignInSheet.browserAuthenticator,
        keys: @escaping @MainActor () -> AccountKeysModel = { AccountKeysModel(environment: .live) }
    ) {
        _model = StateObject(wrappedValue: SignInModel(services: services, entersCompanyServer: entersCompanyServer))
        self.authenticator = authenticator
        self.keys = keys
    }

    // The browser page belongs to the sheet's window, which is the key window while the sheet is up.
    static func browserAuthenticator() -> any WebAuthenticating {
        WebAuthenticationSessionAuthenticator { NSApp.keyWindow ?? NSApp.mainWindow }
    }

    // A ZStack, not a Group: a Group hands its modifiers to each step, so a step change would run onDisappear.
    var body: some View {
        ZStack {
            if model.showsDevices {
                DeviceLimitView(
                    model: DeviceLimitModel(services: model.services, keys: keys()),
                    step: DeviceLimitView.Step(
                        back: { model.showsDevices = false },
                        resolved: { model.settle(showsDevices: false) },
                        leave: close
                    )
                )
            } else {
                // On the steps, not the ZStack: a container around the device list would take its identifier.
                step
                    .frame(width: Self.width)
                    .accessibilityElement(children: .contain)
                    .accessibilityIdentifier("sign-in-sheet")
            }
        }
        // Not fittedSheet: a fitted presentation keeps the height it opened with, so a notice under the address or the
        // next step was cut off. A fixed size resizes the sheet with its step.
        .fixedSize(horizontal: false, vertical: true)
        // Every way the sheet goes, Cancel or not: nothing it started may open the browser afterwards.
        .onDisappear { model.cancel() }
    }

    @ViewBuilder
    private var step: some View {
        switch model.phase {
        case .ready, .signingIn, .failed:
            if model.entersCompanyServer {
                companyServerStep
            } else {
                signInStep
            }
        case .signedIn(let email, let plan):
            signedInStep(email: email, plan: plan)
        case .deviceLimit:
            deviceLimitStep
        }
    }

    // MARK: - Sign In

    private var signInStep: some View {
        DialogScaffold(signInTitle, lead: signInLead) {
            VStack(alignment: .leading, spacing: 12) {
                failureNotice
                if model.server.isProduction {
                    Text(SignInCopy.codeHint)
                        .font(.callout)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        } auxiliary: {
            serverChoice
        } actions: {
            progress
            cancelButton
            Button(model.failure == nil ? String(localized: "Sign In") : String(localized: "Try Again")) {
                Task { await model.signIn(using: authenticator()) }
            }
            .primaryActionStyle()
            .keyboardShortcut(.defaultAction)
            .disabled(model.isSigningIn)
            .accessibilityIdentifier("sign-in-sign-in")
        }
    }

    private var signInTitle: String {
        guard !model.server.isProduction else { return String(localized: "Sign In to TablePro") }
        return String(format: String(localized: "Sign In to %@"), model.server.host)
    }

    private var signInLead: String {
        if model.server.isProduction {
            // The device limit is the plan's, which the server names once signed in.
            return String(localized: "Your account unlocks the features your plan includes on this Mac. Everything else works without an account.")
        }
        if model.server.isManaged {
            return String(localized: "Your organization set up this TablePro server. Sign in with your work account.")
        }
        return String(localized: "Your organization's TablePro server. Sign in with your work account.")
    }

    @ViewBuilder
    private var serverChoice: some View {
        if model.offersOtherServers {
            if model.server.isProduction {
                Button(String(localized: "Use a Company Server…")) {
                    model.showCompanyServer()
                }
                .secondaryActionStyle()
                .disabled(model.isSigningIn)
                .accessibilityIdentifier("sign-in-use-company-server")
            } else {
                Button(String(localized: "Use TablePro's Server Instead")) {
                    Task { await model.useTableProServer() }
                }
                .secondaryActionStyle()
                .disabled(model.isSigningIn)
                .accessibilityIdentifier("sign-in-use-tablepro-server")
            }
        }
    }

    // MARK: - Use a Company Server

    // core ADR 0044: one URL field, the address the administrator hands out.
    private var companyServerStep: some View {
        DialogScaffold(
            String(localized: "Use a Company Server"),
            lead: String(localized: "Enter the address of your organization's TablePro server. Your administrator has it.")
        ) {
            Form {
                TextField(
                    String(localized: "Server address"),
                    text: $model.companyServerAddress,
                    prompt: Text(verbatim: "https://tablepro.example.com")
                )
                .autocorrectionDisabled()
                .disabled(model.isSigningIn)
                .focused($addressFocused)
                .onSubmit(continueToCompanyServer)
                .accessibilityIdentifier("sign-in-company-server-address")

                if let problem = model.failure ?? model.addressProblem {
                    NoticeLabel(problem)
                        .font(.callout)
                        .accessibilityElement(children: .combine)
                        .accessibilityIdentifier("sign-in-error")
                }
            }
            .formStyle(.columns)
        } actions: {
            progress
            if !model.opensOnCompanyServer {
                Button(String(localized: "Back")) {
                    model.cancelCompanyServer()
                }
                .secondaryActionStyle()
                .disabled(model.isSigningIn)
                .accessibilityIdentifier("sign-in-company-server-back")
            }
            cancelButton
            Button(String(localized: "Continue"), action: continueToCompanyServer)
                .primaryActionStyle()
                .keyboardShortcut(.defaultAction)
                .disabled(model.isSigningIn || model.companyServerURL == nil)
                .accessibilityIdentifier("sign-in-company-server-continue")
        }
        .onAppear { addressFocused = true }
    }

    private func continueToCompanyServer() {
        guard model.companyServerURL != nil, !model.isSigningIn else { return }
        Task { await model.signInToCompanyServer(using: authenticator()) }
    }

    // MARK: - Signed in

    private func signedInStep(email: String?, plan: String?) -> some View {
        DialogScaffold(String(localized: "You're Signed In"), lead: email) {
            if let plan {
                LabeledContent(String(localized: "Plan"), value: plan)
            }
        } actions: {
            Button(String(localized: "Done"), action: close)
                .primaryActionStyle()
                .keyboardShortcut(.defaultAction)
                .accessibilityIdentifier("sign-in-done")
        }
    }

    // Back from the device list: the plan waits on this Mac until a device makes room.
    private var deviceLimitStep: some View {
        DialogScaffold(
            String(localized: "You're Signed In"),
            lead: AccountDeviceText.inUseElsewhere(count: model.otherDevices)
        ) {
            Text("Remove one to use your plan on this Mac. Until then, TablePro works on the Free plan here.")
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
        } actions: {
            Button(String(localized: "Not Now"), action: close)
                .secondaryActionStyle()
                .keyboardShortcut(.cancelAction)
                .accessibilityIdentifier("sign-in-not-now")
            Button(String(localized: "Choose a Device…")) {
                model.showsDevices = true
            }
            .primaryActionStyle()
            .keyboardShortcut(.defaultAction)
            .accessibilityIdentifier("sign-in-choose-device")
        }
    }

    // MARK: - Shared

    @ViewBuilder
    private var failureNotice: some View {
        if let failure = model.failure {
            NoticeLabel(failure)
                .accessibilityElement(children: .combine)
                .accessibilityIdentifier("sign-in-error")
        }
    }

    @ViewBuilder
    private var progress: some View {
        if model.isSigningIn {
            ProgressView()
                .controlSize(.small)
                .accessibilityLabel(Text("Signing in"))
        }
    }

    // Stays on while the browser is open, since Cancel ends that page too; off once the browser answered.
    private var cancelButton: some View {
        Button(String(localized: "Cancel"), action: close)
            .secondaryActionStyle()
            .keyboardShortcut(.cancelAction)
            .disabled(model.isFinishing)
            .accessibilityIdentifier("sign-in-cancel")
    }

    private func close() {
        model.cancel()
        dismiss()
    }
}
