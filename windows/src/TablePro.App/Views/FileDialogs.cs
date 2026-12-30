using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using TablePro.App.Services;

namespace TablePro.App.Views;

internal static class FileDialogs
{
    public static Task ShowSaveFailedAsync(FrameworkElement owner, string path, string message) =>
        ShowFailedAsync(owner, Strings.Format("FileSaveFailedTitle", Path.GetFileName(path)), message);

    public static Task ShowReloadFailedAsync(FrameworkElement owner, string path, string message) =>
        ShowFailedAsync(owner, Strings.Format("FileReloadFailedTitle", Path.GetFileName(path)), message);

    private static async Task ShowFailedAsync(FrameworkElement owner, string title, string message)
    {
        var dialog = new ContentDialog
        {
            RequestedTheme = owner.ActualTheme,
            Title = title,
            Content = new TextBlock { Text = message, TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true },
            CloseButtonText = Strings.Get("Close"),
            DefaultButton = ContentDialogButton.Close,
        };
        await WindowDialogs.ShowAsync(dialog, owner).ConfigureAwait(true);
    }
}
