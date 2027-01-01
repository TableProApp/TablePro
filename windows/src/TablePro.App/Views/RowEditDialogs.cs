using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Interop;

namespace TablePro.App.Views;

// A table tab's questions about its pending changes, as macOS words them; Enter cancels all but those that offer Save.
internal static class RowEditDialogs
{
    public static async Task<bool> ConfirmDiscardAsync(FrameworkElement owner) =>
        await ShowAsync(owner, new ContentDialog
        {
            Title = Strings.Get("DiscardChangesTitle"),
            Content = Strings.Get("DiscardChangesMessage"),
            PrimaryButtonText = Strings.Get("DiscardChangesAction"),
            CloseButtonText = Strings.Get("Cancel"),
            DefaultButton = ContentDialogButton.Close,
        }) == ContentDialogResult.Primary;

    public static Task<SaveBeforeClose> AskSaveBeforeCloseAsync(FrameworkElement owner, string tab, bool offerSave) =>
        AskSaveBeforeAsync(owner, tab, Strings.Get("SaveBeforeCloseMessage"), offerSave);

    // The close question where something else would take the changes with it; the reason says what.
    public static Task<SaveBeforeClose> AskSaveBeforeReloadAsync(
        FrameworkElement owner, string table, string reason, bool offerSave) =>
        AskSaveBeforeAsync(owner, table, Strings.Sentences(reason, Strings.Get("SaveBeforeCloseMessage")), offerSave);

    // Enter saves, as macOS asks; with no Save to offer, Enter cancels.
    private static async Task<SaveBeforeClose> AskSaveBeforeAsync(
        FrameworkElement owner, string name, string message, bool offerSave)
    {
        var result = await ShowAsync(owner, new ContentDialog
        {
            Title = Strings.Format("SaveBeforeCloseTab", name),
            Content = message,
            PrimaryButtonText = offerSave ? Strings.Get("SaveBeforeCloseSave") : string.Empty,
            SecondaryButtonText = Strings.Get("SaveBeforeCloseDontSave"),
            CloseButtonText = Strings.Get("Cancel"),
            DefaultButton = offerSave ? ContentDialogButton.Primary : ContentDialogButton.Close,
        });
        return result switch
        {
            ContentDialogResult.Primary => SaveBeforeClose.Save,
            ContentDialogResult.Secondary => SaveBeforeClose.DontSave,
            _ => SaveBeforeClose.Cancel,
        };
    }

    // Asked before every save that deletes rows, at every Safe Mode level, as macOS asks.
    public static async Task<bool> ConfirmDeleteAsync(FrameworkElement owner, string table, int rows) =>
        await ShowAsync(owner, new ContentDialog
        {
            Title = Strings.Plural("DeleteRowsTitle", rows, rows, table),
            Content = Strings.Get("DeleteRowsMessage"),
            PrimaryButtonText = Strings.Get("DeleteRowsAction"),
            CloseButtonText = Strings.Get("Cancel"),
            DefaultButton = ContentDialogButton.Close,
        }) == ContentDialogResult.Primary;

    // Each pasted row waits as a new row until a save, and Import CSV writes a large amount straight to the table.
    public static async Task<bool> ConfirmPasteAsync(FrameworkElement owner, long rows) =>
        await ShowAsync(owner, new ContentDialog
        {
            Title = Strings.Plural("PasteRowsTitle", rows, rows),
            Content = Strings.Get("PasteRowsMessage"),
            PrimaryButtonText = Strings.Get("PasteRowsAction"),
            CloseButtonText = Strings.Get("Cancel"),
            DefaultButton = ContentDialogButton.Primary,
        }) == ContentDialogResult.Primary;

    // Safe Mode's question before a save: every statement with the values it binds, a long binary one by its first bytes.
    public static Task<bool> ConfirmSaveAsync(FrameworkElement owner, string connection, IReadOnlyList<PlannedStatement> statements) =>
        ReviewAsync(
            owner, Title("SaveReviewTitle", statements.Count), Strings.Get("SaveReviewAction"), connection, statements);

    // The same question before a statement that runs at once and saves nothing; the title asks what it does.
    public static Task<bool> ConfirmRunAsync(
        FrameworkElement owner, string title, string connection, IReadOnlyList<PlannedStatement> statements) =>
        ReviewAsync(owner, title, Strings.Get("RunReviewAction"), connection, statements);

    private static async Task<bool> ReviewAsync(
        FrameworkElement owner, string title, string action, string connection, IReadOnlyList<PlannedStatement> statements)
    {
        var content = new StackPanel { Spacing = 12 };
        content.Children.Add(new TextBlock
        {
            Text = Strings.Format("SaveReviewRunsOn", connection),
            TextWrapping = TextWrapping.Wrap,
        });
        content.Children.Add(StatementsBlock(statements, "SaveReviewStatements"));
        content.Children.Add(CopyAllButton(statements));
        return await ShowAsync(owner, new ContentDialog
        {
            Title = title,
            Content = new ScrollViewer { Content = content, MaxHeight = 480 },
            PrimaryButtonText = action,
            CloseButtonText = Strings.Get("Cancel"),
            DefaultButton = ContentDialogButton.Close,
        }) == ContentDialogResult.Primary;
    }

    // `error` takes the place of the statements when the edits cannot be planned.
    public static async Task ShowPreviewAsync(FrameworkElement owner, IReadOnlyList<PlannedStatement> statements, string? error)
    {
        var content = new StackPanel { Spacing = 12 };
        if (error is not null)
        {
            content.Children.Add(new TextBlock { Text = error, TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true });
        }
        else if (statements.Count == 0)
        {
            content.Children.Add(new TextBlock { Text = Strings.Get("PreviewSqlEmpty") });
        }
        else
        {
            content.Children.Add(StatementsBlock(statements, "PreviewSqlStatements"));
            content.Children.Add(CopyAllButton(statements));
        }

        await ShowAsync(owner, new ContentDialog
        {
            Title = error is null && statements.Count > 0 ? Title("PreviewSqlTitle", statements.Count) : Strings.Get("PreviewSqlTitle"),
            Content = new ScrollViewer { Content = content, MaxHeight = 480 },
            CloseButtonText = Strings.Get("PreviewSqlDone"),
            DefaultButton = ContentDialogButton.Close,
        });
    }

    // Unknown names how the rows are read again: a table tab's Refresh, a query result's Discard.
    public static async Task ShowSaveFailedAsync(
        FrameworkElement owner, string message, bool incomplete, string unknown = "SaveUnknownMessage")
    {
        var content = new StackPanel { Spacing = 12 };
        content.Children.Add(new TextBlock { Text = message, TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true });
        content.Children.Add(new TextBlock
        {
            Text = Strings.Get(incomplete ? unknown : "SaveFailedPending"),
            TextWrapping = TextWrapping.Wrap,
        });
        await ShowAsync(owner, new ContentDialog
        {
            Title = Strings.Get(incomplete ? "SaveIncompleteTitle" : "SaveFailedTitle"),
            Content = content,
            CloseButtonText = Strings.Get("Close"),
            DefaultButton = ContentDialogButton.Close,
        });
    }

    // A save binds its values, so each statement is followed by the values it sends, as the Linux app shows them.
    public static string Text(IReadOnlyList<PlannedStatement> statements)
    {
        ArgumentNullException.ThrowIfNull(statements);
        return string.Join("\n\n", statements.Select(statement => statement.Values.Count == 0
            ? StatementScript.Ended(statement.Sql)
            : $"{statement.Sql};\n-- {Strings.Format("PreviewSqlValues", string.Join(", ", statement.Values))}"));
    }

    private static string Title(string name, int statements) =>
        Strings.Format("JoinParenthetical", Strings.Get(name), Strings.Plural("StatementCount", statements, statements));

    public static TextBlock StatementsBlock(IReadOnlyList<PlannedStatement> statements, string automationId)
    {
        var block = new TextBlock
        {
            Text = Text(statements),
            FontFamily = new FontFamily("Cascadia Mono, Consolas, Courier New"),
            TextWrapping = TextWrapping.Wrap,
            IsTextSelectionEnabled = true,
        };
        AutomationProperties.SetAutomationId(block, automationId);
        return block;
    }

    public static Button CopyAllButton(IReadOnlyList<PlannedStatement> statements)
    {
        var button = new Button { Content = Strings.Get("CopyAllButton") };
        AutomationProperties.SetAutomationId(button, "CopyAllStatements");
        button.Click += (_, _) => AppClipboard.Copy(Text(statements), button);
        return button;
    }

    public static Task<ContentDialogResult> ShowAsync(FrameworkElement owner, ContentDialog dialog)
    {
        dialog.RequestedTheme = owner.ActualTheme;
        return WindowDialogs.ShowAsync(dialog, owner);
    }
}
