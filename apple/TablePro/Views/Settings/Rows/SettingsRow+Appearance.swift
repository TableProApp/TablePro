import Foundation

extension SettingsRow {
    static let appearanceMode = SettingsRow(
        "appearance.mode",
        .root(.appearance),
        String(localized: "Appearance"),
        detail: String(localized: "Controls, sidebars and Settings follow this. Applies to this Mac."),
        aliases: ["dark mode", "light mode", "appearance mode", "system"]
    )
    static let lightTheme = SettingsRow(
        "appearance.light-theme", .root(.appearance), String(localized: "Light theme"), keywords: [String(localized: "Themes")],
        aliases: ["theme", "color", "colour"]
    )
    static let darkTheme = SettingsRow(
        "appearance.dark-theme", .root(.appearance), String(localized: "Dark theme"), aliases: ["theme", "color", "colour"]
    )
    static let editorFont = SettingsRow(
        "appearance.editor-font",
        .root(.appearance),
        String(localized: "Editor font"),
        detail: String(localized: "The SQL editor, the JSON viewer's Text mode and SQL previews. Applies to this Mac."),
        keywords: [String(localized: "Fonts"), String(localized: "Font size")],
        aliases: ["font", "family", "size", "monospaced"]
    )
    static let gridFont = SettingsRow(
        "appearance.grid-font",
        .root(.appearance),
        String(localized: "Grid font"),
        detail: String(localized: "Grid cells, the inspector, cell popovers and the row diff. Applies to this Mac."),
        keywords: [String(localized: "Fonts"), String(localized: "Font size")],
        aliases: ["font", "family", "size", "data grid"]
    )

    static let dockIcon = SettingsRow(
        "appearance.dock-icon", .root(.appearance), String(localized: "App icon"),
        detail: String(localized: "The Dock keeps this icon even after you quit TablePro. Applies to this Mac."),
        aliases: ["app icon", "dock icon"]
    )

    static let appearanceRows: [SettingsRow] = [appearanceMode, lightTheme, darkTheme, dockIcon, editorFont, gridFont]
}
