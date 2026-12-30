import Foundation

public enum EntraField {
    public static let tenantId = "entraTenantId"
    public static let clientId = "entraClientId"
    public static let account = "entraAccount"
    public static let signIn = "entraSignIn"
}

public enum EntraSignInMethod: String, Sendable, CaseIterable {
    case browser
    // The built-in password holds the token, so a credential profile can supply it.
    case token

    public init(fields: [String: String]) {
        self = EntraSignInMethod(rawValue: fields[EntraField.signIn] ?? "") ?? .browser
    }
}

public enum EntraAppRegistration {
    /// TablePro's own multi-tenant application ID, used when a connection does not name one.
    ///
    /// While this is empty every connection must supply a client ID. That is what tenants with
    /// application consent governance require in any case, and it keeps TablePro from borrowing
    /// another vendor's registration, which would make it indistinguishable from that vendor in
    /// customers' sign-in logs and Conditional Access policies.
    public static let defaultClientId = ""

    public static func clientId(from fields: [String: String]) -> String {
        let supplied = (fields[EntraField.clientId] ?? "").trimmingCharacters(in: .whitespaces)
        return supplied.isEmpty ? defaultClientId : supplied
    }

    public static func tenantId(from fields: [String: String]) -> String {
        let supplied = (fields[EntraField.tenantId] ?? "").trimmingCharacters(in: .whitespaces)
        return supplied.isEmpty ? EntraOAuth.defaultTenant : supplied
    }
}

public enum EntraAuthFields {
    // `fieldId` is the driver's own authentication dropdown, and `value` its option for Entra ID.
    public static func standard(gatedBy fieldId: String, value: String) -> [ConnectionField] {
        appRegistration(visibleWhen: FieldVisibilityRule(fieldId: fieldId, values: [value]))
    }

    // For a driver that signs in with the password as its token. One built before this ignores the choice, so
    // `standard` never offers it.
    public static func browserOrToken(gatedBy fieldId: String, value: String) -> [ConnectionField] {
        let signIn = ConnectionField(
            id: EntraField.signIn,
            label: String(localized: "Sign In With"),
            defaultValue: EntraSignInMethod.browser.rawValue,
            fieldType: .dropdown(options: [
                .init(value: EntraSignInMethod.browser.rawValue, label: String(localized: "Browser")),
                .init(value: EntraSignInMethod.token.rawValue, label: String(localized: "Access Token"))
            ]),
            section: .authentication,
            visibleWhen: FieldVisibilityRule(fieldId: fieldId, values: [value])
        ).withHidesUsername(true)
        return [signIn] + appRegistration(
            visibleWhen: FieldVisibilityRule(fieldId: EntraField.signIn, values: [EntraSignInMethod.browser.rawValue])
        )
    }

    private static func appRegistration(visibleWhen rule: FieldVisibilityRule) -> [ConnectionField] {
        [
            ConnectionField(
                id: EntraField.tenantId,
                label: String(localized: "Directory (Tenant) ID"),
                placeholder: String(localized: "Optional, for a single-tenant directory"),
                section: .authentication,
                visibleWhen: rule
            ).withHidesUsername(true),
            ConnectionField(
                id: EntraField.clientId,
                label: String(localized: "Application (Client) ID"),
                placeholder: "00000000-0000-0000-0000-000000000000",
                required: EntraAppRegistration.defaultClientId.isEmpty,
                defaultValue: EntraAppRegistration.defaultClientId.isEmpty
                    ? nil
                    : EntraAppRegistration.defaultClientId,
                section: .authentication,
                hidesPassword: true,
                visibleWhen: rule
            )
        ]
    }
}
