using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Interop;

namespace TablePro.App.Views;

// What moving a saved query between My Queries and a team asks and says (docs/decisions/0064-moving-saved-queries.md).
internal static class QueryMoveDialogs
{
    private static readonly OneQuestion SaveFailures = new();

    public static async Task<bool> ConfirmAsync(
        FrameworkElement owner,
        Workbench workbench,
        QueryMoveRequest request,
        bool createsKeys)
    {
        ArgumentNullException.ThrowIfNull(workbench);
        var dialog = KeyDialogs.Dialog(owner, "QueryMoveDialog");
        dialog.Title = QueryMoveText.Title(workbench.TeamLibrary, request);
        dialog.Content = KeyDialogs.Paragraph(QueryMoveText.Message(workbench.TeamLibrary, request, createsKeys));
        dialog.PrimaryButtonText = Strings.Get("QueryMoveAction");
        dialog.CloseButtonText = Strings.Get("Cancel");
        using var guard = new KeyDialogs.SessionGuard(workbench, dialog);
        return await WindowDialogs.ShowAsync(dialog, owner).ConfigureAwait(true) == ContentDialogResult.Primary;
    }

    public static Task ShowRefusedAsync(
        FrameworkElement owner,
        IReadOnlyList<string> names,
        int count,
        IReadOnlyList<string> codes)
    {
        ArgumentNullException.ThrowIfNull(names);
        ArgumentNullException.ThrowIfNull(codes);
        var body = new StackPanel { Spacing = 12, MaxWidth = 480 };
        if (count > 1 && names.Count > 0)
        {
            body.Children.Add(KeyDialogs.Paragraph(Strings.List(names)));
        }

        foreach (var code in codes)
        {
            body.Children.Add(KeyDialogs.Paragraph(QueryMoveText.Code(code)));
        }

        return SayAsync(
            owner,
            count == 1 && names is [var only]
                ? Strings.Format("QueryMoveNotice_NotMoved", only)
                : Strings.Plural("QueryMoveRefusedTitle", count, count),
            body);
    }

    public static Task ShowStatusAsync(FrameworkElement owner, QueryMoveStatus move) =>
        SayAsync(owner, QueryMoveText.Notice(move), KeyDialogs.Paragraph(QueryMoveText.Reason(move)));

    // Close keeps the move going, and takes Return.
    public static async Task<bool> AskCancelAsync(
        FrameworkElement owner,
        Workbench workbench,
        QueryMoveStatus move,
        bool stops)
    {
        var dialog = KeyDialogs.Dialog(owner, "QueryMoveStatusDialog");
        dialog.Title = QueryMoveText.Notice(move);
        dialog.Content = KeyDialogs.Paragraph(
            Strings.Sentences(QueryMoveText.Reason(move), stops ? Strings.Get("QueryMoveStopMessage") : null));
        dialog.PrimaryButtonText = Strings.Get(stops ? "QueryMoveStop" : "SavedQueryMenuCancelMove");
        dialog.CloseButtonText = Strings.Get("Close");
        dialog.DefaultButton = ContentDialogButton.Close;
        using var guard = new KeyDialogs.SessionGuard(workbench, dialog);
        return await WindowDialogs.ShowAsync(dialog, owner).ConfigureAwait(true) == ContentDialogResult.Primary;
    }

    // Asked again with the new copies while either changes under the person.
    public static async Task ChooseAsync(
        FrameworkElement owner,
        Workbench workbench,
        QueryMoveFlow flow,
        QueryMoveStatus move)
    {
        ArgumentNullException.ThrowIfNull(workbench);
        ArgumentNullException.ThrowIfNull(flow);
        ArgumentNullException.ThrowIfNull(move);
        var again = false;
        while (move.State is QueryMoveState.Differs seen)
        {
            // My Queries is on the left wherever it is one of the two.
            var first = move.To.IsMyQueries ? QueryMoveKeep.Target : QueryMoveKeep.Source;
            var second = first == QueryMoveKeep.Source ? QueryMoveKeep.Target : QueryMoveKeep.Source;
            string Place(QueryMoveKeep keep) =>
                QueryMoveText.Place(workbench.TeamLibrary, keep == QueryMoveKeep.Source ? move.From : move.To);
            var dialog = KeyDialogs.Dialog(owner, "QueryMoveKeepDialog");
            dialog.Title = Strings.Format("QueryMoveKeepTitle", move.Name);
            dialog.Content = Copies(seen, first, second, Place, again);
            dialog.PrimaryButtonText = Strings.Format("QueryMoveKeepIn", Place(first));
            dialog.SecondaryButtonText = Strings.Format("QueryMoveKeepIn", Place(second));
            dialog.CloseButtonText = Strings.Get("TeamDecideLater");
            // Each of the other two drops a copy, so neither takes Return.
            dialog.DefaultButton = ContentDialogButton.Close;
            ContentDialogResult answer;
            using (new KeyDialogs.SessionGuard(workbench, dialog))
            {
                answer = await WindowDialogs.ShowAsync(dialog, owner).ConfigureAwait(true);
            }

            if (answer == ContentDialogResult.None
                || await flow.AnswerAsync(move, seen, answer == ContentDialogResult.Primary ? first : second).ConfigureAwait(true)
                || workbench.TeamLibrary.Moves.Find(move) is not { } current)
            {
                return;
            }

            move = current;
            again = true;
        }
    }

    // True for the button that keeps the text in My Queries. A tab nobody was asked about stays unsaved.
    public static Task<bool> SaveFailedAsync(FrameworkElement owner, string name, string code, bool offersMine) =>
        SaveFailures.AskAsync(() => AskSaveFailedAsync(owner, name, code, offersMine));

    private static async Task<bool> AskSaveFailedAsync(FrameworkElement owner, string name, string code, bool offersMine)
    {
        var dialog = KeyDialogs.Dialog(owner, "TeamSaveFailedDialog");
        dialog.Title = Strings.Format("TeamSaveFailedTitle", name);
        dialog.Content = KeyDialogs.Paragraph(QueryMoveText.SaveFailure(code));
        dialog.PrimaryButtonText = offersMine
            ? Strings.Get(code == TeamLibraryModel.ItemGone ? "TeamSaveAsNew" : "TeamSaveToMine")
            : string.Empty;
        dialog.CloseButtonText = Strings.Get(offersMine ? "Cancel" : "Close");
        dialog.DefaultButton = offersMine ? ContentDialogButton.Primary : ContentDialogButton.Close;
        return await WindowDialogs.ShowWhenFreeAsync(dialog, owner).ConfigureAwait(true) == ContentDialogResult.Primary;
    }

    // Waits for another dialog, or what it says would go unsaid.
    private static async Task SayAsync(FrameworkElement owner, string title, FrameworkElement body)
    {
        var dialog = KeyDialogs.Dialog(owner, "QueryMoveMessageDialog");
        dialog.Title = title;
        dialog.Content = body;
        dialog.CloseButtonText = Strings.Get("Close");
        dialog.DefaultButton = ContentDialogButton.Close;
        await WindowDialogs.ShowWhenFreeAsync(dialog, owner).ConfigureAwait(true);
    }

    private static ScrollViewer Copies(
        QueryMoveState.Differs seen,
        QueryMoveKeep first,
        QueryMoveKeep second,
        Func<QueryMoveKeep, string> place,
        bool again)
    {
        var body = new StackPanel { Spacing = 12, MaxWidth = 560 };
        body.Children.Add(KeyDialogs.Paragraph(Strings.Get(
            again ? "QueryMoveKeepAgain"
            : (seen.SourceChanged, seen.TargetChanged) switch
            {
                (true, true) => "QueryMoveKeepLeadBoth",
                (false, false) => "QueryMoveKeepLeadNeither",
                _ => "QueryMoveKeepLead",
            })));
        var copies = new Grid { ColumnSpacing = 16 };
        copies.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        copies.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        var hasKeyword = !string.IsNullOrEmpty(seen.Source.Keyword) || !string.IsNullOrEmpty(seen.Target.Keyword);
        var left = Copy(place(first), first == QueryMoveKeep.Source ? seen.Source : seen.Target, hasKeyword);
        var right = Copy(place(second), second == QueryMoveKeep.Source ? seen.Source : seen.Target, hasKeyword);
        Grid.SetColumn(right, 1);
        copies.Children.Add(left);
        copies.Children.Add(right);
        body.Children.Add(copies);
        if (seen.KeepsBoth)
        {
            body.Children.Add(KeyDialogs.Paragraph(
                Strings.Format("QueryMoveKeepsBoth", place(QueryMoveKeep.Source), place(QueryMoveKeep.Target))));
        }

        if (seen.NewerFields)
        {
            body.Children.Add(KeyDialogs.Paragraph(Strings.Get("QueryMoveNewerFields")));
        }

        return new ScrollViewer { Content = body, MaxHeight = 480, VerticalScrollBarVisibility = ScrollBarVisibility.Auto };
    }

    private static StackPanel Copy(string place, QueryCopy copy, bool showsKeyword)
    {
        var column = new StackPanel { Spacing = 8 };
        column.Children.Add(KeyDialogs.Heading(place));
        column.Children.Add(Field("SavedQueryNameHeader", copy.Name, place));
        // Also the empty one, or the boxes below it no longer line up and nothing says the keyword is what differs.
        if (showsKeyword)
        {
            var keyword = Field("SavedQueryKeywordHeader", copy.Keyword, place);
            keyword.PlaceholderText = Strings.Get("QueryMoveNoKeyword");
            column.Children.Add(keyword);
        }

        var sql = Field("SavedQuerySqlHeader", null, place);
        // Before Text, which a box that takes no line break cuts at the first one.
        sql.AcceptsReturn = true;
        sql.Text = copy.Query;
        sql.FontFamily = new FontFamily("Cascadia Mono, Consolas, Courier New");
        sql.MaxHeight = 200;
        ScrollViewer.SetVerticalScrollBarVisibility(sql, ScrollBarVisibility.Auto);
        column.Children.Add(sql);
        return column;
    }

    private static TextBox Field(string header, string? text, string place)
    {
        var box = new TextBox
        {
            Header = Strings.Get(header),
            Text = text ?? string.Empty,
            IsReadOnly = true,
            IsSpellCheckEnabled = false,
            TextWrapping = TextWrapping.Wrap,
        };
        AutomationProperties.SetName(box, Strings.List([place, Strings.Get(header)]));
        return box;
    }
}
