import Foundation

extension SettingsRow {
    static let showNotifications = SettingsRow(
        "notifications.enabled",
        .root(.notifications),
        String(localized: "Show notifications"),
        detail: String(
            localized: """
            When long-running work finishes out of sight, an agent needs your answer or its reply fails, an \
            extension can't load or update, another device asks for your account's keys, or a TablePro update is \
            ready to install.
            """
        ),
        aliases: ["alert", "notify", "banner"]
    )
    static let longRunningThreshold = SettingsRow(
        "notifications.threshold",
        .root(.notifications),
        String(localized: "Treat work as long-running after"),
        detail: String(localized: "When work this long finishes out of sight, its tab is marked and, with notifications on, a notification shows."),
        aliases: ["long-running", "threshold", "duration"]
    )

    static let notificationsRows: [SettingsRow] = [showNotifications, longRunningThreshold]
}
