using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using TablePro.App.Model;
using TablePro.App.Services;

namespace TablePro.App.Views;

internal static class FileDialogs
{
    public static string SaveFailure(Exception failure) => failure switch
    {
        SqlFileEncodingException encoding => Strings.Format(
            "FileEncodingFailedMessage", encoding.Character, EncodingName(encoding.FileEncoding)),
        SqlFileChangedException => Strings.Get("FileChangedWhileSavingMessage"),
        SqlFileFolderException refused => Strings.Format("FileFolderRefusedMessage", refused.Folder),
        SqlFileLeftBesideException left => Strings.Format("FileLeftBesideMessage", left.WrittenPath),
        _ => failure.Message,
    };

    public static Task ShowSaveFailedAsync(FrameworkElement owner, string path, string message) =>
        ShowFailedAsync(owner, Strings.Format("FileSaveFailedTitle", Path.GetFileName(path)), message);

    public static Task ShowReloadFailedAsync(FrameworkElement owner, string path, string message) =>
        ShowFailedAsync(owner, Strings.Format("FileReloadFailedTitle", Path.GetFileName(path)), message);

    private static string EncodingName(SqlFileEncoding encoding) => Strings.Get(encoding switch
    {
        SqlFileEncoding.Utf16LittleEndian => "SqlFileEncodingUtf16LittleEndian",
        SqlFileEncoding.Utf16BigEndian => "SqlFileEncodingUtf16BigEndian",
        SqlFileEncoding.Utf32LittleEndian => "SqlFileEncodingUtf32LittleEndian",
        SqlFileEncoding.Utf32BigEndian => "SqlFileEncodingUtf32BigEndian",
        SqlFileEncoding.Latin1 => "SqlFileEncodingLatin1",
        _ => "SqlFileEncodingUtf8",
    });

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
