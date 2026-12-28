using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Interop;
using Windows.System;

namespace TablePro.App.Views;

// The pane's Team Library section (docs/decisions/0031-team-library-and-team-keys.md): each team's queries,
// opened in a new query tab, and the publish of every saved query on this computer to a team the account writes to.
// Team connections are not read here yet, so a team's queries open in this connection's tab.
public sealed partial class SavedQueriesPane
{
    private TeamPublishOutcome? _outcome;
    private string? _teamFailure;
    private (string Message, bool IsFailure)? _deletion;

    // Which teams the person folded, kept across each read.
    private readonly HashSet<string> _foldedTeams = new(StringComparer.Ordinal);

    private void FollowTeamLibrary()
    {
        if (_workbench is not { } workbench)
        {
            return;
        }

        Loaded += (_, _) =>
        {
            workbench.TeamLibraryChanged -= OnTeamLibraryChanged;
            workbench.TeamLibraryChanged += OnTeamLibraryChanged;
            ShowTeams();
            workbench.RefreshTeamLibrary();
        };
        // Showing the pane again, or moving its tab to another window, can raise this after Loaded.
        Unloaded += (_, _) =>
        {
            if (!IsLoaded)
            {
                workbench.TeamLibraryChanged -= OnTeamLibraryChanged;
            }
        };
        // A publish's outcome stays until closed; the bar below it then shows what still waits.
        TeamBar.Closed += (_, args) =>
        {
            if (args.Reason == InfoBarCloseReason.CloseButton)
            {
                _outcome = null;
                _teamFailure = null;
                _deletion = null;
                ShowTeams();
            }
        };
    }

    private void OnTeamLibraryChanged(object? sender, EventArgs e) => ShowTeams();

    private void ShowTeams()
    {
        if (_workbench is not { } workbench || !workbench.TeamLibraryAvailable)
        {
            TeamSection.Visibility = Visibility.Collapsed;
            return;
        }

        var library = workbench.TeamLibrary;
        TeamSection.Visibility = library.Teams.Count > 0 || library.LoadFailure is not null
            ? Visibility.Visible
            : Visibility.Collapsed;
        PublishButton.Visibility = library.WritableTeams.Count > 0 ? Visibility.Visible : Visibility.Collapsed;
        PublishButton.IsEnabled = _store is not null && !library.IsPublishing;
        ShowTeamBar(library);
        TeamsHost.Children.Clear();
        foreach (var team in library.Teams)
        {
            TeamsHost.Children.Add(TeamExpander(team));
        }
    }

    // What the last publish met first, then what waits on the person: conflicts, edits not uploaded, a failed read.
    private void ShowTeamBar(TeamLibraryModel library)
    {
        (string Message, InfoBarSeverity Severity, Button? Action)? bar = null;
        if (library.IsPublishing)
        {
            bar = (Strings.Get("TeamPublishing"), InfoBarSeverity.Informational, null);
        }
        else if (_teamFailure is { } failure)
        {
            bar = (failure, InfoBarSeverity.Error, null);
        }
        else if (_deletion is { } deletion)
        {
            bar = (deletion.Message, deletion.IsFailure ? InfoBarSeverity.Error : InfoBarSeverity.Warning, null);
        }
        else if (_outcome is { } outcome and not TeamPublishOutcome.Cancelled)
        {
            bar = (TeamText.Outcome(outcome), Severity(outcome), outcome is TeamPublishOutcome.Conflicts ? ResolveButton() : null);
        }
        else if (library.Conflicts.Count > 0)
        {
            bar = (Strings.Plural("TeamConflictsWaiting", library.Conflicts.Count, library.Conflicts.Count),
                InfoBarSeverity.Warning,
                ResolveButton());
        }
        else if (library.ConflictFailure is { } conflict)
        {
            bar = (Strings.Error(conflict.Error), InfoBarSeverity.Error, null);
        }
        else if (library.Unsent.Count > 0)
        {
            bar = (Strings.Sentences(
                    Strings.Plural("TeamUnsentNotice", library.Unsent.Count, library.Unsent.Count),
                    library.UnsentProblem is { } problem ? TeamText.Problem(problem) : null,
                    Strings.List(library.Unsent.Select(TeamText.Unsent))),
                InfoBarSeverity.Informational,
                TeamButton("TeamDiscardUnsent", "TeamDiscardEllipsis", DiscardAsync));
        }
        else if (library.LoadFailure is { } load)
        {
            bar = (Strings.Format("TeamLibraryReadFailedMessage", Strings.Error(load)), InfoBarSeverity.Error, null);
        }

        if (bar is not { } shown)
        {
            TeamBar.IsOpen = false;
            TeamBar.Visibility = Visibility.Collapsed;
            return;
        }

        TeamBar.Visibility = Visibility.Visible;
        TeamBar.IsClosable = !library.IsPublishing && (_teamFailure is not null || _deletion is not null || _outcome is not null);
        TeamBar.Severity = shown.Severity;
        TeamBar.ActionButton = shown.Action;
        if (TeamBar.IsOpen && TeamBar.Message == shown.Message)
        {
            return;
        }

        TeamBar.Message = shown.Message;
        // Narrator reads an InfoBar when it opens, not when its text changes.
        TeamBar.IsOpen = false;
        TeamBar.IsOpen = true;
    }

    private static InfoBarSeverity Severity(TeamPublishOutcome outcome) => outcome switch
    {
        TeamPublishOutcome.Published or TeamPublishOutcome.Unchanged => InfoBarSeverity.Success,
        TeamPublishOutcome.Conflicts or TeamPublishOutcome.Queued or TeamPublishOutcome.Waiting
            or TeamPublishOutcome.NeedsEncryption => InfoBarSeverity.Warning,
        _ => InfoBarSeverity.Error,
    };

    private Button ResolveButton() => TeamButton("TeamResolveConflicts", "TeamResolveButton", ResolveAsync);

    private static Button TeamButton(string automationId, string text, Func<Task> run)
    {
        var button = new Button { Content = Strings.Get(text) };
        AutomationProperties.SetAutomationId(button, automationId);
        button.Click += async (_, _) => await run().ConfigureAwait(true);
        return button;
    }

    private Expander TeamExpander(TeamView team)
    {
        var name = TeamText.Team(team.Name);
        var list = new ListView { SelectionMode = ListViewSelectionMode.Single };
        AutomationProperties.SetAutomationId(list, "TeamQueries");
        AutomationProperties.SetName(list, Strings.Format("TeamQueriesName", name));
        foreach (var query in team.Queries)
        {
            list.Items.Add(QueryRow(team, query));
        }

        list.DoubleTapped += (_, e) =>
        {
            if (list.SelectedItem is ListViewItem { Tag: TeamQuery query })
            {
                e.Handled = true;
                OpenRequested?.Invoke(this, query.Sql);
            }
        };
        list.KeyDown += async (_, e) =>
        {
            if (list.SelectedItem is not ListViewItem { Tag: TeamQuery query })
            {
                return;
            }

            if (e.Key == VirtualKey.Enter)
            {
                e.Handled = true;
                OpenRequested?.Invoke(this, query.Sql);
            }
            else if (e.Key == VirtualKey.Delete && team.CanWrite)
            {
                e.Handled = true;
                await DeleteTeamQueryAsync(query).ConfigureAwait(true);
            }
        };
        var content = new StackPanel();
        var notice = TeamLibraryNotices.Of(team);
        if (notice is { } why)
        {
            content.Children.Add(NoticeRow(why, team.WaitingItems));
        }

        if (team.Queries.Count == 0 && notice is null)
        {
            content.Children.Add(new TextBlock
            {
                Text = Strings.Get("TeamNoQueries"),
                Margin = new Thickness(12, 4, 12, 4),
                TextWrapping = TextWrapping.Wrap,
                Style = (Style)Application.Current.Resources["SecondaryTextBlockStyle"],
            });
        }
        else if (team.Queries.Count > 0)
        {
            content.Children.Add(list);
        }

        var encryption = TeamEncryptionText.Short(team);
        var expander = new Expander
        {
            Header = encryption.Length == 0 ? name : TeamHeader(name, encryption),
            Content = content,
            IsExpanded = !_foldedTeams.Contains(team.TeamId),
            HorizontalAlignment = HorizontalAlignment.Stretch,
            HorizontalContentAlignment = HorizontalAlignment.Stretch,
            Margin = new Thickness(8, 0, 8, 0),
        };
        AutomationProperties.SetAutomationId(expander, "TeamLibraryTeam");
        AutomationProperties.SetName(expander, encryption.Length == 0 ? name : Strings.List([name, encryption]));
        var id = team.TeamId;
        expander.Expanding += (_, _) => _foldedTeams.Remove(id);
        expander.Collapsed += (_, _) => _foldedTeams.Add(id);
        return expander;
    }

    private static StackPanel TeamHeader(string name, string encryption)
    {
        var header = new StackPanel { Padding = new Thickness(0, 8, 0, 8) };
        header.Children.Add(new TextBlock
        {
            Text = name,
            TextTrimming = TextTrimming.CharacterEllipsis,
            TextWrapping = TextWrapping.NoWrap,
        });
        header.Children.Add(new TextBlock
        {
            Text = encryption,
            Style = (Style)Application.Current.Resources["SecondaryCaptionTextBlockStyle"],
            TextWrapping = TextWrapping.Wrap,
        });
        return header;
    }

    // In place of a team's queries, or above them while its changes wait.
    private StackPanel NoticeRow(TeamLibraryNotice notice, int waitingItems)
    {
        var row = new StackPanel { Margin = new Thickness(12, 4, 12, 8), Spacing = 8 };
        AutomationProperties.SetAutomationId(row, "TeamLibraryNotice");
        row.Children.Add(new TextBlock
        {
            Text = TeamEncryptionText.Notice(notice, waitingItems),
            TextWrapping = TextWrapping.Wrap,
            Style = (Style)Application.Current.Resources["SecondaryTextBlockStyle"],
        });
        // The others name the page in Settings that settles them.
        Func<Task>? run = TeamLibraryNotices.ActionOf(notice) switch
        {
            TeamLibraryNoticeAction.ShowWords => ShowWordsAsync,
            TeamLibraryNoticeAction.SignIn => SignInAsync,
            _ => null,
        };
        if (run is not null)
        {
            row.Children.Add(TeamButton(
                "TeamLibraryNoticeAction",
                "TeamLibraryNoticeAction_" + TeamLibraryNotices.ActionOf(notice),
                run));
        }

        return row;
    }

    private async Task ShowWordsAsync()
    {
        if (_workbench is { } workbench)
        {
            await TeamDialogs.OwnWordsAsync(this, workbench).ConfigureAwait(true);
        }
    }

    private async Task SignInAsync()
    {
        if (_workbench is not { } workbench)
        {
            return;
        }

        try
        {
            await workbench.SignInAsync().ConfigureAwait(true);
            _teamFailure = null;
        }
        catch (TableProException exception)
        {
            _teamFailure = Strings.Error(exception.Error);
        }

        ShowTeams();
    }

    private ListViewItem QueryRow(TeamView team, TeamQuery query)
    {
        var folder = query.FolderId is { } id ? team.Folders.FirstOrDefault(each => each.Id == id)?.Name : null;
        var detail = Strings.List(new[] { folder, TeamText.Changed(query.UpdatedBy, query.UpdatedAt) }
            .Where(part => !string.IsNullOrEmpty(part))
            .OfType<string>());
        var row = new StackPanel { Padding = new Thickness(0, 4, 0, 4), Spacing = 2 };
        row.Children.Add(new TextBlock
        {
            Text = query.Name,
            TextTrimming = TextTrimming.CharacterEllipsis,
            TextWrapping = TextWrapping.NoWrap,
        });
        if (detail.Length > 0)
        {
            row.Children.Add(new TextBlock
            {
                Text = detail,
                Style = (Style)Application.Current.Resources["SecondaryCaptionTextBlockStyle"],
                TextTrimming = TextTrimming.CharacterEllipsis,
                TextWrapping = TextWrapping.NoWrap,
            });
        }

        var item = new ListViewItem { Content = row, Tag = query };
        AutomationProperties.SetName(item, detail.Length == 0 ? query.Name : string.Concat(query.Name, ", ", detail));
        item.ContextRequested += (sender, args) =>
        {
            args.Handled = true;
            var menu = TeamQueryMenu(team, query, (FrameworkElement)sender);
            if (args.TryGetPosition(sender, out var point))
            {
                menu.ShowAt(sender, new FlyoutShowOptions { Position = point });
            }
            else
            {
                menu.ShowAt((FrameworkElement)sender);
            }
        };
        return item;
    }

    // A team query is changed by publishing again.
    private MenuFlyout TeamQueryMenu(TeamView team, TeamQuery query, FrameworkElement row)
    {
        var open = MenuItem("SavedQueryMenuOpen", Symbol.Add);
        open.Click += (_, _) => OpenRequested?.Invoke(this, query.Sql);
        var copy = MenuItem("SavedQueryMenuCopy", Symbol.Copy);
        copy.Click += (_, _) => AppClipboard.Copy(query.Sql, row);
        var menu = new MenuFlyout();
        menu.Items.Add(open);
        menu.Items.Add(copy);
        if (team.CanWrite)
        {
            var delete = MenuItem("MenuDelete", Symbol.Delete);
            delete.Click += async (_, _) => await DeleteTeamQueryAsync(query).ConfigureAwait(true);
            menu.Items.Add(new MenuFlyoutSeparator());
            menu.Items.Add(delete);
        }

        return menu;
    }

    private async Task DeleteTeamQueryAsync(TeamQuery query)
    {
        if (_workbench is not { } workbench || workbench.TeamLibrary.IsPublishing)
        {
            return;
        }

        _teamFailure = null;
        _deletion = null;
        _outcome = null;
        var outcomes = await TeamConnectionDialogs.DeleteAsync(
            this,
            workbench,
            Strings.Get("DeleteSavedQueryTitle"),
            Strings.Format("TeamDeleteQueryMessage", query.Name, TeamText.Team(workbench.TeamLibrary.TeamName(query.Team))),
            [(query.Team, new TeamItemRef(TeamItemKind.Query, query.Id))]).ConfigureAwait(true);
        _deletion = outcomes.Select(TeamText.Deletion).FirstOrDefault();
        ShowTeams();
        if (outcomes.Any(outcome => outcome is TeamPublishOutcome.Conflicts))
        {
            await ResolveAsync().ConfigureAwait(true);
        }
    }

    private async void OnPublishToTeam(object sender, RoutedEventArgs e) => await PublishAsync().ConfigureAwait(true);

    // Every saved query and folder on this computer, of every connection, goes to the team picked.
    private async Task PublishAsync()
    {
        if (_store is not { } store || _workbench is not { } workbench || workbench.TeamLibrary.IsPublishing)
        {
            return;
        }

        _teamFailure = null;
        _deletion = null;
        _outcome = null;
        SavedQueryContents contents;
        try
        {
            contents = await store.GetAllAsync().ConfigureAwait(true);
        }
        catch (TableProException exception)
        {
            _teamFailure = Strings.Error(exception.Error);
            ShowTeams();
            return;
        }

        if (await TeamDialogs.ConfirmPublishAsync(this, workbench, contents.Queries.Count).ConfigureAwait(true)
            is not { } destination)
        {
            ShowTeams();
            return;
        }

        var (folders, queries) = TeamItems.Edits(contents);
        _outcome = await TeamEncryptionDialogs.PublishAsync(
            this,
            workbench,
            destination,
            () => workbench.TeamLibrary.PublishSavedQueriesAsync(destination, folders, queries)).ConfigureAwait(true);
        if (_outcome is TeamPublishOutcome.Failed failed)
        {
            CrashLog.Note("team publish", failed.Code);
        }

        ShowTeams();
        if (_outcome is TeamPublishOutcome.Conflicts)
        {
            await ResolveAsync().ConfigureAwait(true);
        }
    }

    private async Task ResolveAsync()
    {
        if (_workbench is not { } workbench)
        {
            return;
        }

        _deletion = null;
        _outcome = null;
        await TeamDialogs.ResolveConflictsAsync(this, workbench).ConfigureAwait(true);
        ShowTeams();
    }

    private async Task DiscardAsync()
    {
        if (_workbench is not { } workbench)
        {
            return;
        }

        _deletion = null;
        _outcome = null;
        _teamFailure = await TeamDialogs.DiscardUnsentAsync(this, workbench).ConfigureAwait(true) is { } failure
            ? Strings.Error(failure)
            : null;
        ShowTeams();
    }
}
