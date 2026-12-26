import Foundation

extension SettingsRow {
    static let healthCheck = SettingsRow(
        "connections.health-check",
        .root(.connections),
        String(localized: "Check open connections"),
        detail: String(
            localized: """
            A small query on each open connection catches a drop early. Automatic sends one every 30 seconds, except \
            to Neon and ClickHouse Cloud, which sleep when idle: those are checked when you next use them. For another \
            database that sleeps or bills per query, pick Only when used.
            """
        ),
        aliases: ["health check", "keep alive", "heartbeat", "ping", "serverless", "idle"]
    )
    static let connectionQueryTimeout = SettingsRow(
        "connections.query-timeout",
        .root(.connections),
        String(localized: "Query timeout"),
        detail: String(
            localized: "Stops longer queries on drivers that support it. A connection's own timeout overrides this. Applies to connections opened after a change."
        ),
        aliases: ["timeout"]
    )
    static let showRecentConnections = SettingsRow(
        "connections.show-recent",
        .root(.connections),
        String(localized: "Show recent connections"),
        detail: String(localized: "Adds a Recent section to the welcome window and the connection switcher."),
        keywords: [String(localized: "Recent Connections")],
        aliases: ["recent", "welcome", "switcher"]
    )
    static let connectionHistory = SettingsRow(
        "connections.history",
        .root(.connections),
        String(localized: "Connection history"),
        detail: String(localized: "When you last opened each connection, used by Recent and the Last Connected sort. Stays on this Mac."),
        keywords: [String(localized: "Clear Recent")],
        aliases: ["last connected", "clear recent"]
    )

    static let connectionsRows: [SettingsRow] = [healthCheck, connectionQueryTimeout, showRecentConnections, connectionHistory]
}
