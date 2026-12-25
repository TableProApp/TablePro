namespace TablePro.App.Model;

// The pages of Settings, in the order its list shows them.
public enum SettingsPage
{
    General,
    Appearance,
    Notifications,
    Editor,
    Data,
    Assistant,
    Mcp,
    Sync,
    Account,
    Updates,
}

public static class SettingsPages
{
    // The page a tablepro://settings/<pane> link opens, by the ids the macOS app published. Null for a pane this app
    // does not have, which still opens Settings.
    public static SettingsPage? ForLink(string? pane) => pane switch
    {
        "general" => SettingsPage.General,
        "appearance" => SettingsPage.Appearance,
        "notifications" => SettingsPage.Notifications,
        // The card that opens the keyboard shortcuts is on the Editor page.
        "editor" or "keyboard" => SettingsPage.Editor,
        "data" => SettingsPage.Data,
        "ai" => SettingsPage.Assistant,
        "mcp" => SettingsPage.Mcp,
        "sync" => SettingsPage.Sync,
        "account" or "license" => SettingsPage.Account,
        _ => null,
    };
}
