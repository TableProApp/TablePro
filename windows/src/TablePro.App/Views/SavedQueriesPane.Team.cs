using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Interop;

namespace TablePro.App.Views;

// The pane's teams (docs/decisions/0031-team-library-and-team-keys.md): what each waits for, a team query's edit and
// delete, and the publish of every saved query on this computer to a team the account writes to. A team's queries open on
// this connection, whichever one they belong to.
public sealed partial class SavedQueriesPane
{
    private TeamPublishOutcome? _outcome;
    private string? _teamFailure;
    private (string Message, bool IsFailure)? _deletion;
    private (string Team, string Id, string? Code)? _saveWaits;

    private void FollowTeamLibrary()
    {
        if (_workbench is not { } workbench)
        {
            return;
        }

        _moves = new QueryMoveFlow(
            workbench.TeamLibrary,
            this,
            _connectionId,
            () => _store is { } store ? store.GetAllAsync() : Task.FromResult(new SavedQueryContents([], [])));
        Loaded += (_, _) =>
        {
            workbench.TeamLibraryChanged -= OnTeamLibraryChanged;
            workbench.TeamLibraryChanged += OnTeamLibraryChanged;
            ShowTeams();
            ShowRows();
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
                _saveWaits = null;
                ShowTeams();
            }
        };
    }

    // A move, or another device through a sync, may have changed this person's own queries as well.
    private async void OnTeamLibraryChanged(object? sender, EventArgs e)
    {
        ShowTeams();
        ShowRows();
        await RefreshAsync(keepsFailure: true).ConfigureAwait(true);
    }

    private void ShowTeams()
    {
        if (_workbench is not { } workbench || !workbench.TeamLibraryAvailable)
        {
            TeamSection.Visibility = Visibility.Collapsed;
            return;
        }

        var library = workbench.TeamLibrary;
        PublishButton.Visibility = library.WritableTeams.Count > 0 ? Visibility.Visible : Visibility.Collapsed;
        PublishButton.Content = Strings.Get(library.HasVaults ? "VaultPublishToVaultButton" : "TeamPublishToTeamButton/Content");
        PublishButton.IsEnabled = _store is not null && !library.IsPublishing;
        ShowTeamBar(library);
        TeamsHost.Children.Clear();
        foreach (var team in library.Teams)
        {
            if (TeamLibraryNotices.Of(team) is { } notice)
            {
                TeamsHost.Children.Add(NoticeRow(notice, team, named: library.Teams.Count > 1));
            }
        }

        TeamSection.Visibility = PublishButton.Visibility == Visibility.Visible
            || TeamBar.Visibility == Visibility.Visible || TeamsHost.Children.Count > 0
                ? Visibility.Visible
                : Visibility.Collapsed;
    }

    // What the last publish met first, then what waits on the person: conflicts, edits not uploaded, a failed read.
    private void ShowTeamBar(TeamLibraryModel library)
    {
        if (_saveWaits is { } saved && library.IsSent(saved.Team, saved.Id))
        {
            _saveWaits = null;
        }

        var closes = false;
        (string Message, InfoBarSeverity Severity, Button? Action)? bar = null;
        if (library.IsPublishing)
        {
            bar = (Strings.Get("TeamPublishing"), InfoBarSeverity.Informational, null);
        }
        else if (_teamFailure is { } failure)
        {
            closes = true;
            bar = (failure, InfoBarSeverity.Error, null);
        }
        else if (_deletion is { } deletion)
        {
            closes = true;
            bar = (deletion.Message, deletion.IsFailure ? InfoBarSeverity.Error : InfoBarSeverity.Warning, null);
        }
        else if (_outcome is { } outcome and not TeamPublishOutcome.Cancelled)
        {
            closes = true;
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
        else if (_saveWaits is { } waits)
        {
            closes = true;
            bar = (QueryMoveText.SaveWaits(waits.Code), InfoBarSeverity.Informational, null);
        }
        else if (library.Unsent.Count > 0)
        {
            bar = (Strings.Sentences(
                    Strings.Plural("TeamUnsentNotice", library.Unsent.Count, library.Unsent.Count),
                    library.UnsentProblem is { } problem ? TeamText.Waits(problem) : null,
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
        TeamBar.IsClosable = closes;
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
            or TeamPublishOutcome.NeedsEncryption or TeamPublishOutcome.NoVaultKey => InfoBarSeverity.Warning,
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

    // Several teams each say whose notice it is.
    private StackPanel NoticeRow(TeamLibraryNotice notice, TeamView team, bool named)
    {
        var row = new StackPanel { Margin = new Thickness(12, 4, 12, 8), Spacing = 8 };
        AutomationProperties.SetAutomationId(row, "TeamLibraryNotice");
        if (named)
        {
            row.Children.Add(KeyDialogs.Heading(TeamText.Team(team.Name)));
        }

        row.Children.Add(new TextBlock
        {
            Text = TeamEncryptionText.Notice(notice, team.WaitingItems, team.VaultOf is not null),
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

    private async Task EditTeamQueryAsync(TeamQuery query)
    {
        if (_workbench is not { } workbench)
        {
            return;
        }

        ClearFailure();
        var (outcome, kept) = await SaveQueryDialog.EditTeamAsync(
            this,
            _store,
            _connectionId,
            _connectionName(),
            workbench.TeamLibrary,
            query).ConfigureAwait(true);
        if (kept is not null)
        {
            await RevealAsync(kept).ConfigureAwait(true);
        }

        switch (outcome)
        {
            case TeamSaveOutcome.Conflict:
                await ResolveAsync().ConfigureAwait(true);
                break;
            case TeamSaveOutcome.Saved { Waits: true } waits:
                _deletion = null;
                _teamFailure = null;
                _outcome = null;
                _saveWaits = (query.Team, query.Id, waits.Code);
                ShowTeams();
                break;
            default:
                break;
        }

        FocusShownTree();
    }

    private async Task DeleteTeamQueryAsync(TeamQuery query)
    {
        if (_workbench is not { } workbench || workbench.TeamLibrary.IsPublishing)
        {
            return;
        }

        _teamFailure = null;
        _deletion = null;
        _saveWaits = null;
        _outcome = null;
        (string, TeamItemRef) item = (query.Team, new TeamItemRef(TeamItemKind.Query, query.Id));
        var outcomes = await TeamConnectionDialogs.DeleteAsync(
            this,
            workbench,
            Strings.Get("DeleteSavedQueryTitle"),
            Strings.Sentences(
                Strings.Format("TeamDeleteQueryMessage", query.Name, TeamText.Team(workbench.TeamLibrary.TeamName(query.Team))),
                Strings.Get(workbench.TeamLibrary.CanRestoreDeleted([item]) ? "TeamDeleteKeepsQuery" : "TeamDeleteForGood")),
            [item]).ConfigureAwait(true);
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
        _saveWaits = null;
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

        _outcome = await TeamEncryptionDialogs.PublishAsync(
            this,
            workbench,
            destination,
            () => workbench.TeamLibrary.PublishSavedQueriesAsync(destination, store.GetAllAsync)).ConfigureAwait(true);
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
        _saveWaits = null;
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
        _saveWaits = null;
        _outcome = null;
        _teamFailure = await TeamDialogs.DiscardUnsentAsync(this, workbench).ConfigureAwait(true) is { } failure
            ? Strings.Error(failure)
            : null;
        ShowTeams();
    }
}
