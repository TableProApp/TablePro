namespace TablePro.App.Services;

// The categories a pull changed, so a page reloads only what it shows of them.
internal sealed class SettingsSyncedEventArgs(IReadOnlyList<string> categories) : EventArgs
{
    public IReadOnlyList<string> Categories { get; } = categories;
}
