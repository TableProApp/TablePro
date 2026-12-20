//
//  PluginMetadataRegistry+DuckDBConnectionFields.swift
//  TablePro
//

import Foundation
import TableProPluginKit

extension PluginMetadataRegistry {
    static var duckdbConnectionFields: [ConnectionField] {
        [
            ConnectionField(
                id: "duckdbMode",
                label: String(localized: "Connection Type"),
                defaultValue: "local",
                fieldType: .dropdown(options: [
                    ConnectionField.DropdownOption(value: "local", label: String(localized: "Local File")),
                    ConnectionField.DropdownOption(value: "remote", label: String(localized: "Remote (Quack, experimental)")),
                    ConnectionField.DropdownOption(value: "motherduck", label: "MotherDuck")
                ]),
                section: .authentication
            ),
            ConnectionField(
                id: "duckdbFilePath",
                label: String(localized: "Database File"),
                placeholder: "/path/to/database.duckdb",
                required: true,
                section: .authentication,
                visibleWhen: FieldVisibilityRule(fieldId: "duckdbMode", values: ["local"])
            ),
            ConnectionField(
                id: "duckdbHost",
                label: String(localized: "Host"),
                placeholder: "localhost",
                required: true,
                section: .authentication,
                visibleWhen: FieldVisibilityRule(fieldId: "duckdbMode", values: ["remote"])
            ),
            ConnectionField(
                id: "duckdbPort",
                label: String(localized: "Port"),
                placeholder: "9494",
                defaultValue: "9494",
                fieldType: .number,
                section: .authentication,
                visibleWhen: FieldVisibilityRule(fieldId: "duckdbMode", values: ["remote"])
            ),
            ConnectionField(
                id: "duckdbToken",
                label: String(localized: "Token"),
                required: true,
                fieldType: .secure,
                section: .authentication,
                hidesPassword: true,
                visibleWhen: FieldVisibilityRule(fieldId: "duckdbMode", values: ["remote"])
            ),
            ConnectionField(
                id: "duckdbAlias",
                label: String(localized: "Database Alias"),
                placeholder: "remotedb",
                required: true,
                defaultValue: "remotedb",
                section: .authentication,
                visibleWhen: FieldVisibilityRule(fieldId: "duckdbMode", values: ["remote"])
            ),
            ConnectionField(
                id: "duckdbSSLMode",
                label: String(localized: "SSL Mode"),
                defaultValue: "automatic",
                fieldType: .dropdown(options: [
                    ConnectionField.DropdownOption(value: "automatic", label: String(localized: "Automatic")),
                    ConnectionField.DropdownOption(value: "disabled", label: String(localized: "Disabled")),
                    ConnectionField.DropdownOption(value: "required", label: String(localized: "Required (skip verify)")),
                    ConnectionField.DropdownOption(value: "verifyIdentity", label: String(localized: "Verify Identity")),
                    ConnectionField.DropdownOption(value: "verifyFingerprint", label: String(localized: "Verify Fingerprint"))
                ]),
                section: .authentication,
                visibleWhen: FieldVisibilityRule(fieldId: "duckdbMode", values: ["remote"])
            ),
            ConnectionField(
                id: "duckdbCACertificateFilePath",
                label: String(localized: "CA Certificate"),
                placeholder: String(localized: "Optional"),
                section: .authentication,
                visibleWhen: FieldVisibilityRule(fieldId: "duckdbSSLMode", values: ["verifyIdentity"])
            ),
            ConnectionField(
                id: "duckdbCertificateFingerprint",
                label: String(localized: "Certificate Fingerprint"),
                required: true,
                section: .authentication,
                visibleWhen: FieldVisibilityRule(fieldId: "duckdbSSLMode", values: ["verifyFingerprint"])
            ),
            ConnectionField(
                id: "duckdbMotherDuckToken",
                label: String(localized: "Access Token"),
                required: true,
                fieldType: .secure,
                section: .authentication,
                hidesPassword: true,
                visibleWhen: FieldVisibilityRule(fieldId: "duckdbMode", values: ["motherduck"])
            ),
            ConnectionField(
                id: "duckdbMotherDuckDatabase",
                label: String(localized: "Database"),
                placeholder: String(localized: "All databases"),
                section: .authentication,
                visibleWhen: FieldVisibilityRule(fieldId: "duckdbMode", values: ["motherduck"])
            ),
            // Named for the file, apart from Safe Mode's Read-Only, which can change while connected.
            ConnectionField(
                id: "duckdbReadOnly",
                label: String(localized: "Open the File Read-Only"),
                defaultValue: "false",
                fieldType: .toggle,
                section: .advanced,
                visibleWhen: FieldVisibilityRule(fieldId: "duckdbMode", values: ["local"])
            ),
            ConnectionField(
                id: "duckdbAllowFileAccess",
                label: String(localized: "Allow File Access"),
                defaultValue: "false",
                fieldType: .toggle,
                section: .advanced,
                visibleWhen: FieldVisibilityRule(fieldId: "duckdbMode", values: ["local"])
            ),
            ConnectionField(
                id: "duckdbIdleReleaseMinutes",
                label: String(localized: "Release the File Lock After (minutes, 0 to keep it)"),
                defaultValue: "0",
                fieldType: .stepper(range: ConnectionField.IntRange(0...240)),
                section: .advanced,
                visibleWhen: FieldVisibilityRule(fieldId: "duckdbMode", values: ["local"])
            ),
            .attachedDatabases(visibleWhen: FieldVisibilityRule(fieldId: "duckdbMode", values: ["local", "motherduck"]))
        ]
    }
}
