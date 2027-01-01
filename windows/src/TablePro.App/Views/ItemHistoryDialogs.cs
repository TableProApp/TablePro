using CommunityToolkit.WinUI.Controls;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Interop;

namespace TablePro.App.Views;

// A vault item's earlier versions, a vault's deleted items, and the two questions in front of them.
internal static class ItemHistoryDialogs
{
    private const double Width = 560;

    // What an answer of the core left to say, and where its button leads.
    private sealed record Said(string Text, InfoBarSeverity Severity, HistoryStep Step = HistoryStep.None);

    // The list and its two questions take turns, since a window shows one dialog at a time.
    public static async Task ShowAsync(
        FrameworkElement owner,
        Workbench workbench,
        IShell? shell,
        string vault,
        TeamItemRef item,
        string name)
    {
        ArgumentNullException.ThrowIfNull(workbench);
        ArgumentNullException.ThrowIfNull(item);
        var library = workbench.TeamLibrary;
        var destination = library.Destination(vault);
        var shownName = ItemHistoryText.Name(name);
        Func<Task<Said>>? work = null;
        ItemHistoryRead? read = null;
        List<Said> said = [];
        var picked = 0;
        string? digest = null;
        while (workbench.SignInSession == destination.Session && library.Team(vault) is not null)
        {
            var dialog = Dialog(owner, "ItemHistoryDialog", Strings.Format("HistoryTitle", shownName));
            var body = new StackPanel { Spacing = 12, Width = Width };
            dialog.Content = Scroller(body);
            var step = HistoryStep.None;

            void Draw()
            {
                body.Children.Clear();
                foreach (var each in said)
                {
                    Say(body, each, shell, dialog, chosen => step = chosen);
                }

                var access = library.HistoryOf(vault);
                dialog.PrimaryButtonText = string.Empty;
                dialog.SecondaryButtonText = access is { CanClear: true } && read is { History.Versions.Count: > 0 }
                    ? Strings.Get("HistoryClearEllipsis")
                    : string.Empty;
                if (access is null || read is not { } shown)
                {
                    if (said.Count == 0)
                    {
                        body.Children.Add(KeyDialogs.Paragraph(Strings.Get("HistoryNotFound")));
                    }

                    return;
                }

                body.Children.Add(KeyDialogs.Paragraph(Strings.Format("HistoryExplain", VaultName(workbench, vault))));
                if (shown.History.Versions.Count == 0)
                {
                    body.Children.Add(KeyDialogs.Paragraph(Strings.Get("HistoryNoVersions")));
                    return;
                }

                if (shown.MayBeOld)
                {
                    body.Children.Add(KeyDialogs.Paragraph(Strings.Get("HistoryMayBeOld")));
                }

                picked = ItemVersions.Place(shown.History, digest, picked);
                var details = new StackPanel { Spacing = 4 };
                var list = Versions(shown, picked);
                list.SelectionChanged += (_, _) =>
                {
                    picked = Math.Max(0, list.SelectedIndex);
                    Pick();
                };
                body.Children.Add(list);
                body.Children.Add(details);
                Pick();

                void Pick()
                {
                    var version = shown.History.Versions[picked];
                    digest = version.Digest;
                    dialog.PrimaryButtonText = library.CanRestore(vault) ? Strings.Get("HistoryRestoreEllipsis") : string.Empty;
                    dialog.IsPrimaryButtonEnabled = ItemVersions.CanRestore(shown, version);
                    details.Children.Clear();
                    AddDetails(details, workbench, vault, shown, version);
                }
            }

            async Task FillAsync()
            {
                body.Children.Add(KeyDialogs.Working(Strings.Get(work is null ? "HistoryLoading" : "HistoryWorking")));
                if (work is { } run)
                {
                    work = null;
                    said = [await run().ConfigureAwait(true)];
                }

                if (said.Any(each => each.Step == HistoryStep.AccessAgain))
                {
                    await library.RefreshAsync().ConfigureAwait(true);
                }

                CoreError? failure = null;
                if (library.HistoryOf(vault) is not null)
                {
                    (read, failure) = await library.ReadHistoryAsync(destination, item).ConfigureAwait(true);
                }

                if (failure is not null)
                {
                    // Beside what the restore or the clearing said, which holds whether the list loads again or not.
                    var missed = new Said(
                        ItemHistoryText.Failure(failure), InfoBarSeverity.Error, ItemVersions.Next(failure.Code));
                    if (said.TrueForAll(each => each.Text != missed.Text))
                    {
                        said.Add(missed);
                    }

                    if (missed.Step == HistoryStep.AccessAgain)
                    {
                        await library.RefreshAsync().ConfigureAwait(true);
                    }
                }

                Draw();
            }

            dialog.Opened += async (_, _) =>
            {
                if (read is null || work is not null)
                {
                    await FillAsync().ConfigureAwait(true);
                }
            };
            if (read is not null && work is null)
            {
                Draw();
            }

            ContentDialogResult answer;
            using (new KeyDialogs.SessionGuard(workbench, dialog, vault))
            {
                answer = await WindowDialogs.ShowAsync(dialog, owner).ConfigureAwait(true);
            }

            if (workbench.SignInSession != destination.Session)
            {
                return;
            }

            said = [];
            if (answer == ContentDialogResult.Primary && read is { } from && from.History.Versions[picked] is { Item: not null } version)
            {
                if (await AskToRestoreAsync(owner, workbench, vault, shownName, from, version).ConfigureAwait(true))
                {
                    work = () => RestoreAsync(library, destination, item, from, version);
                }
            }
            else if (answer == ContentDialogResult.Secondary && read is not null)
            {
                var isDeleted = read.History.Current is null;
                if (await AskToClearAsync(owner, workbench, vault, item.Kind, shownName, isDeleted).ConfigureAwait(true))
                {
                    work = () => ClearAsync(library, destination, item);
                }
            }
            else if (!await FollowAsync(step, owner, workbench, shell).ConfigureAwait(true))
            {
                return;
            }
            else
            {
                read = null;
            }
        }
    }

    public static async Task ShowDeletedAsync(FrameworkElement owner, Workbench workbench, IShell? shell, string vault)
    {
        ArgumentNullException.ThrowIfNull(workbench);
        var library = workbench.TeamLibrary;
        var destination = library.Destination(vault);
        var picked = 0;
        while (true)
        {
            var (items, failure) = await library.ReadDeletedItemsAsync(destination).ConfigureAwait(true);
            if (workbench.SignInSession != destination.Session || library.Team(vault) is null)
            {
                return;
            }

            var dialog = Dialog(
                owner, "DeletedItemsDialog", Strings.Format("HistoryDeletedTitle", VaultName(workbench, vault)));
            var body = new StackPanel { Spacing = 12, Width = Width };
            var list = new ListView { SelectionMode = ListViewSelectionMode.Single };
            if (failure is not null)
            {
                KeyDialogs.AddFailure(body, ItemHistoryText.Failure(failure));
            }
            else if (items is not { Count: > 0 })
            {
                body.Children.Add(KeyDialogs.Paragraph(Strings.Get("HistoryDeletedEmpty")));
            }
            else
            {
                AutomationProperties.SetAutomationId(list, "DeletedItemsList");
                AutomationProperties.SetName(list, Strings.Get("HistoryDeletedList"));
                foreach (var deleted in items)
                {
                    list.Items.Add(Row(
                        ItemHistoryText.Name(deleted.Last),
                        Strings.Sentences(
                            ItemHistoryText.Kind(deleted.Item.Kind),
                            deleted.Last is null ? Strings.Get("HistoryNeverHere") : null)));
                }

                list.SelectedIndex = Math.Min(picked, items.Count - 1);
                body.Children.Add(KeyDialogs.Paragraph(Strings.Get("HistoryDeletedExplain")));
                body.Children.Add(list);
                dialog.PrimaryButtonText = Strings.Get("HistoryShowVersions");
                dialog.DefaultButton = ContentDialogButton.Primary;
            }

            dialog.Content = Scroller(body);
            ContentDialogResult answer;
            using (new KeyDialogs.SessionGuard(workbench, dialog, vault))
            {
                answer = await WindowDialogs.ShowAsync(dialog, owner).ConfigureAwait(true);
            }

            if (answer != ContentDialogResult.Primary || items is null || list.SelectedIndex < 0)
            {
                return;
            }

            picked = list.SelectedIndex;
            var chosen = items[picked];
            await ShowAsync(owner, workbench, shell, vault, chosen.Item, ItemHistoryText.Name(chosen.Last)).ConfigureAwait(true);
        }
    }

    public static async Task ClearVaultAsync(FrameworkElement owner, Workbench workbench, IShell? shell, string vault)
    {
        ArgumentNullException.ThrowIfNull(workbench);
        var library = workbench.TeamLibrary;
        var destination = library.Destination(vault);
        var name = VaultName(workbench, vault);
        if (!await KeyDialogs.ConfirmAsync(
            owner,
            Strings.Format("HistoryClearVaultTitle", name),
            Strings.Format("HistoryClearVaultMessage", name),
            Strings.Get("HistoryClear"),
            "ClearVaultHistoryDialog",
            workbench,
            vault).ConfigureAwait(true) || workbench.SignInSession != destination.Session)
        {
            return;
        }

        var said = await ClearAsync(library, destination, null).ConfigureAwait(true);
        if (said.Step == HistoryStep.AccessAgain)
        {
            await library.RefreshAsync().ConfigureAwait(true);
        }

        if (workbench.SignInSession != destination.Session)
        {
            return;
        }

        var dialog = Dialog(owner, "VaultHistoryClearedDialog", name);
        dialog.Content = KeyDialogs.Paragraph(said.Text);
        dialog.PrimaryButtonText = StepButton(said.Step, shell) ?? string.Empty;
        ContentDialogResult answer;
        using (new KeyDialogs.SessionGuard(workbench, dialog))
        {
            answer = await WindowDialogs.ShowAsync(dialog, owner).ConfigureAwait(true);
        }

        if (answer == ContentDialogResult.Primary && workbench.SignInSession == destination.Session)
        {
            await FollowAsync(said.Step, owner, workbench, shell).ConfigureAwait(true);
        }
    }

    // The vault's deleted items and the clearing of its whole history; null while it has no history to show.
    public static SettingsCard? Card(
        Workbench workbench,
        IShell? shell,
        FrameworkElement owner,
        string vault,
        Func<string, string, Func<Task>, Button> button)
    {
        ArgumentNullException.ThrowIfNull(workbench);
        ArgumentNullException.ThrowIfNull(button);
        if (workbench.TeamLibrary.HistoryOf(vault) is not { } access)
        {
            return null;
        }

        var actions = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8 };
        actions.Children.Add(button(
            "VaultDeletedItems", "HistoryDeletedEllipsis", () => ShowDeletedAsync(owner, workbench, shell, vault)));
        if (access.CanClearVault)
        {
            actions.Children.Add(button(
                "VaultClearHistory", "HistoryClearEllipsis", () => ClearVaultAsync(owner, workbench, shell, vault)));
        }

        return TeamKeyCards.Card("VaultHistory", Strings.Get("HistoryCard"), Strings.Get("HistoryCardDescription"), actions);
    }

    private static async Task<Said> RestoreAsync(
        TeamLibraryModel library,
        TeamDestination vault,
        TeamItemRef item,
        ItemHistoryRead shown,
        ItemVersion version)
    {
        var (outcome, refused) = await library.RestoreVersionAsync(
            vault, item, shown, version.Digest ?? string.Empty).ConfigureAwait(true);
        var step = ItemVersions.Next(outcome, refused);
        if (refused is not null)
        {
            return new Said(ItemHistoryText.RestoreFailure(refused), InfoBarSeverity.Error, step);
        }

        return new Said(
            ItemHistoryText.Restored(outcome),
            outcome switch
            {
                TeamPublishOutcome.Published or TeamPublishOutcome.Unchanged => InfoBarSeverity.Success,
                TeamPublishOutcome.Queued => InfoBarSeverity.Informational,
                TeamPublishOutcome.Failed or TeamPublishOutcome.NotWritable => InfoBarSeverity.Error,
                _ => InfoBarSeverity.Warning,
            },
            step);
    }

    private static async Task<Said> ClearAsync(TeamLibraryModel library, TeamDestination vault, TeamItemRef? item) =>
        await library.ClearHistoryAsync(vault, item).ConfigureAwait(true) is { } failure
            ? new Said(ItemHistoryText.Failure(failure), InfoBarSeverity.Error, ItemVersions.Next(failure.Code))
            : new Said(Strings.Get("HistoryCleared"), InfoBarSeverity.Success);

    private static async Task<bool> AskToRestoreAsync(
        FrameworkElement owner,
        Workbench workbench,
        string vault,
        string name,
        ItemHistoryRead read,
        ItemVersion version)
    {
        var dialog = Dialog(owner, "RestoreVersionDialog", Strings.Format("HistoryRestoreTitle", name));
        dialog.PrimaryButtonText = Strings.Get("HistoryRestore");
        dialog.CloseButtonText = Strings.Get("Cancel");
        var body = new StackPanel { Spacing = 12, Width = Width };
        body.Children.Add(KeyDialogs.Paragraph(Strings.Format(
            read.History.Current is null ? "HistoryRestoreDeletedMessage" : "HistoryRestoreMessage",
            VaultName(workbench, vault))));
        if (read.MayBeOld)
        {
            body.Children.Add(KeyDialogs.Paragraph(Strings.Get("HistoryMayBeOld")));
        }

        foreach (var note in ItemVersions.Notes(read, version, vault, workbench.Approvals.Records))
        {
            body.Children.Add(KeyDialogs.Paragraph(ItemHistoryText.Note(note)));
        }

        if (version.Item is { Kind: TeamItemKind.Connection })
        {
            AddDetails(body, workbench, vault, read, version, everyField: true);
        }

        dialog.Content = Scroller(body);
        using var guard = new KeyDialogs.SessionGuard(workbench, dialog, vault);
        return await WindowDialogs.ShowAsync(dialog, owner).ConfigureAwait(true) == ContentDialogResult.Primary;
    }

    private static Task<bool> AskToClearAsync(
        FrameworkElement owner,
        Workbench workbench,
        string vault,
        TeamItemKind kind,
        string name,
        bool isDeleted) => KeyDialogs.ConfirmAsync(
            owner,
            Strings.Format("HistoryClearTitle", name),
            Strings.Sentences(
                Strings.Format("HistoryClearMessage", VaultName(workbench, vault)),
                Strings.Get(isDeleted ? "HistoryClearDeleted" : "HistoryClearStays"),
                kind == TeamItemKind.Folder ? null : Strings.Get("HistoryClearPassword_" + kind)),
            Strings.Get("HistoryClear"),
            "ClearHistoryDialog",
            workbench,
            vault);

    private static string VaultName(Workbench workbench, string vault) =>
        ItemHistoryText.Vault(workbench.TeamLibrary.TeamName(vault));

    // True when the history shows again afterwards.
    private static async Task<bool> FollowAsync(HistoryStep step, FrameworkElement owner, Workbench workbench, IShell? shell)
    {
        switch (step)
        {
            case HistoryStep.Review:
                shell?.ShowSyncApprovals();
                return false;
            case HistoryStep.ApproveDevice:
                shell?.ShowAccountKeys();
                return false;
            case HistoryStep.Conflict:
                await TeamDialogs.ResolveConflictsAsync(owner, workbench).ConfigureAwait(true);
                return true;
            case HistoryStep.SignIn:
                try
                {
                    await workbench.SignInAsync().ConfigureAwait(true);
                    return true;
                }
                catch (TableProException)
                {
                    return false;
                }

            default:
                return false;
        }
    }

    private static void Say(StackPanel body, Said said, IShell? shell, ContentDialog dialog, Action<HistoryStep> choose)
    {
        var bar = new InfoBar { Message = said.Text, Severity = said.Severity, IsClosable = false, IsOpen = true };
        AutomationProperties.SetAutomationId(bar, "HistoryAnswer");
        if (StepButton(said.Step, shell) is { } text)
        {
            var button = new Button { Content = text };
            AutomationProperties.SetAutomationId(button, "HistoryAnswerAction");
            button.Click += (_, _) =>
            {
                choose(said.Step);
                dialog.Hide();
            };
            bar.ActionButton = button;
        }

        body.Children.Add(bar);
    }

    // A page of Settings opens from the main window only; anywhere else the text names it.
    private static string? StepButton(HistoryStep step, IShell? shell) =>
        shell is null && step is (HistoryStep.Review or HistoryStep.ApproveDevice) ? null : ItemHistoryText.StepButton(step);

    private static ListView Versions(ItemHistoryRead read, int picked)
    {
        var list = new ListView { SelectionMode = ListViewSelectionMode.Single, MaxHeight = 220 };
        AutomationProperties.SetAutomationId(list, "ItemHistoryList");
        AutomationProperties.SetName(list, Strings.Get("VaultHistoryList"));
        foreach (var version in read.History.Versions)
        {
            var writer = ItemHistoryText.Writer(version);
            var detail = ItemHistoryText.Detail(version, ItemVersions.IsCurrent(read, version));
            var row = Row(writer, detail);
            // Spoken in one go, the app's own words go before a name someone typed.
            AutomationProperties.SetName(row, Strings.Sentences(detail, writer));
            list.Items.Add(row);
        }

        list.SelectedIndex = picked;
        return list;
    }

    private static ListViewItem Row(string title, string detail)
    {
        var text = new StackPanel { Margin = new Thickness(0, 8, 0, 8) };
        text.Children.Add(new TextBlock { Text = title, TextWrapping = TextWrapping.Wrap });
        if (detail.Length > 0)
        {
            text.Children.Add(new TextBlock
            {
                Text = detail,
                TextWrapping = TextWrapping.Wrap,
                Style = (Style)Application.Current.Resources["CaptionTextBlockStyle"],
            });
        }

        var row = new ListViewItem { Content = text };
        AutomationProperties.SetName(row, Strings.Sentences(title, detail.Length > 0 ? detail : null));
        return row;
    }

    private static void AddDetails(
        StackPanel body,
        Workbench workbench,
        string vault,
        ItemHistoryRead read,
        ItemVersion version,
        bool everyField = false)
    {
        if (version.Item is not { } item)
        {
            body.Children.Add(KeyDialogs.Paragraph(Strings.Get("HistoryDetail_" + version.State)));
            return;
        }

        var rows = ItemVersions.Rows(
            read, item, TeamDialogs.Lookup(workbench), named => NameOf(workbench, vault, named), everyField);
        if (rows.Count == 0)
        {
            body.Children.Add(KeyDialogs.Paragraph(
                Strings.Get(read.MayBeOld ? "HistoryNothingChangesHere" : "HistoryNothingChanges")));
            return;
        }

        body.Children.Add(KeyDialogs.Heading(Strings.Get(
            ItemVersions.ShowsWhole(read, item) ? "HistoryWholeHeading"
            : everyField ? "HistoryEveryFieldHeading"
            : "HistoryChangesHeading")));
        foreach (var row in rows)
        {
            body.Children.Add(SyncApprovalsView.Field(ItemHistoryText.Row(row)));
        }
    }

    private static string? NameOf(Workbench workbench, string vault, TeamItemRef item)
    {
        bool Is(string id) => string.Equals(id, item.Id, StringComparison.OrdinalIgnoreCase);
        var team = workbench.TeamLibrary.Team(vault);
        return item.Kind == TeamItemKind.Folder
            ? team?.Folders.FirstOrDefault(folder => Is(folder.Id))?.Name
            : team?.Connections.FirstOrDefault(connection => Is(connection.Id))?.Name;
    }

    private static ContentDialog Dialog(FrameworkElement owner, string automationId, string title)
    {
        var dialog = KeyDialogs.Dialog(owner, automationId);
        dialog.Title = title;
        dialog.CloseButtonText = Strings.Get("Close");
        dialog.DefaultButton = ContentDialogButton.Close;
        dialog.Resources["ContentDialogMaxWidth"] = Width + 48;
        return dialog;
    }

    private static ScrollViewer Scroller(UIElement body) =>
        new() { Content = body, MaxHeight = 560, VerticalScrollBarVisibility = ScrollBarVisibility.Auto };
}
