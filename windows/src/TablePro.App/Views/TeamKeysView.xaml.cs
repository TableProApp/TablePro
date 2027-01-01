using CommunityToolkit.WinUI.Controls;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Interop;

namespace TablePro.App.Views;

// Settings > Sync > Team keys (docs/decisions/0031-team-library-and-team-keys.md): one card per team Team Library
// reads, its key's status and, where this account is an owner or admin, its members and stopped devices, as the macOS
// app's TeamKeysPage shows them. A page swapped into the window, as the end-to-end encryption page is.
public sealed partial class TeamKeysView : UserControl
{
    private readonly Workbench _workbench;
    private readonly IShell _shell;
    private readonly TeamKeyCards _keyCards;
    private readonly Dictionary<string, TeamKeysModel> _models = new(StringComparer.Ordinal);
    private readonly Dictionary<string, TeamEncryptionModel> _encryption = new(StringComparer.Ordinal);

    // Each team's encryption row on screen, with what the page showed beside it.
    private readonly Dictionary<string, (TeamEncryptionCard Card, object Beside)> _cards = new(StringComparer.Ordinal);
    private string? _session;
    private SharedKeysPass _pass;
    private bool _busy;
    private string? _shown;
    private CoreError? _signInFailure;

    internal TeamKeysView(Workbench workbench, IShell shell)
    {
        _workbench = workbench;
        _shell = shell;
        _keyCards = new TeamKeyCards(this, workbench, ActionButton);
        InitializeComponent();
        _session = workbench.SignInSession;
        _pass = new SharedKeysPass(CallsFor(_session));
        Loaded += (_, _) =>
        {
            _workbench.TeamLibraryChanged -= OnTeamsChanged;
            _workbench.TeamLibraryChanged += OnTeamsChanged;
            _workbench.TeamVaults.Changed -= OnVaultsChanged;
            _workbench.TeamVaults.Changed += OnVaultsChanged;
            _workbench.SyncKeysChanged -= OnKeysChanged;
            _workbench.SyncKeysChanged += OnKeysChanged;
            // The page left took the keyboard's place with it, and the rows below are drawn again as they are read.
            ShowMyWordsButton.Focus(FocusState.Programmatic);
        };
        Unloaded += (_, _) =>
        {
            _workbench.TeamLibraryChanged -= OnTeamsChanged;
            _workbench.TeamVaults.Changed -= OnVaultsChanged;
            _workbench.SyncKeysChanged -= OnKeysChanged;
        };
        Render();
    }

    // Read again each time the page comes back; another account's teams never show while it reads.
    public void Refresh()
    {
        Scroller.ChangeView(null, 0, null, disableAnimation: true);
        ForgetIfSignInChanged();
        FollowTeams();
        foreach (var model in _models.Values)
        {
            _ = model.RefreshAsync();
        }

        foreach (var model in _encryption.Values)
        {
            _ = model.OpenAsync();
        }

        foreach (var team in _workbench.TeamVaults.Teams)
        {
            _ = ReadVaultsAsync(team.Id);
        }

        _workbench.RefreshTeamLibrary();
    }

    // The section shows why a read failed.
    private async Task ReadVaultsAsync(string team)
    {
        try
        {
            await _workbench.TeamVaults.LoadAsync(team).ConfigureAwait(true);
        }
        catch (Exception exception) when (KeyErrors.Of(exception) is { } error)
        {
            CrashLog.Note("team vaults", error.Code);
        }
    }

    private void OnVaultsChanged(object? sender, EventArgs e)
    {
        if (Shown() != _shown)
        {
            Render();
        }
    }

    private void OnTeamsChanged(object? sender, EventArgs e)
    {
        ForgetIfSignInChanged();
        FollowTeams();
    }

    private void OnKeysChanged(object? sender, EventArgs e)
    {
        if (_busy)
        {
            return;
        }

        foreach (var model in _models.Values)
        {
            _ = model.LoadAsync();
        }
    }

    private void ForgetIfSignInChanged()
    {
        if (_workbench.SignInSession == _session)
        {
            return;
        }

        _session = _workbench.SignInSession;
        _pass = new SharedKeysPass(CallsFor(_session));
        foreach (var model in _models.Values)
        {
            model.Changed -= OnModelChanged;
        }

        foreach (var model in _encryption.Values)
        {
            model.Changed -= OnEncryptionChanged;
        }

        _models.Clear();
        _encryption.Clear();
        Render();
    }

    // Every later vault has a page of its own, which the rows below lead to.
    private IEnumerable<TeamView> KeyTeams => _workbench.TeamLibrary.Teams.Where(team => team.VaultOf is null);

    // A model per team the library reads now; a team whose role changed starts over with the new one.
    private void FollowTeams()
    {
        IReadOnlyList<TeamView> teams = _workbench.TeamLibraryAvailable ? [.. KeyTeams] : [];
        var ids = teams.Select(team => team.TeamId).ToHashSet(StringComparer.Ordinal);
        foreach (var gone in _models.Keys.Where(id => !ids.Contains(id)).ToList())
        {
            _models[gone].Changed -= OnModelChanged;
            _models.Remove(gone);
            _encryption[gone].Changed -= OnEncryptionChanged;
            _encryption.Remove(gone);
        }

        foreach (var team in teams)
        {
            FollowEncryption(team);
            var keysTeam = KeysTeam.Of(team);
            if (_models.TryGetValue(team.TeamId, out var shown))
            {
                if (shown.Team == keysTeam)
                {
                    continue;
                }

                shown.Changed -= OnModelChanged;
            }

            var model = new TeamKeysModel(keysTeam, CallsFor(_session), _workbench.StepUp, _pass);
            model.Changed += OnModelChanged;
            _models[team.TeamId] = model;
            _ = model.RefreshAsync();
        }

        // A conversion reports each batch: a page drawn again each time would take the keyboard focus off its buttons.
        if (Shown() != _shown)
        {
            Render();
        }
    }

    private void FollowEncryption(TeamView team)
    {
        if (_encryption.TryGetValue(team.TeamId, out var shown))
        {
            shown.Follow(team);
        }
        else
        {
            shown = new TeamEncryptionModel(team, CallsFor(_session), _workbench.StepUp);
            shown.Changed += OnEncryptionChanged;
            _encryption[team.TeamId] = shown;
        }

        _ = shown.LoadAsync();
    }

    // All the page draws from the library itself; the models raise their own changes.
    private string Shown()
    {
        var library = _workbench.TeamLibrary;
        return string.Join('\n',
        [
            _workbench.TeamLibraryAvailable.ToString(),
            library.LoadFailure?.Code ?? string.Empty,
            .. library.Teams.Select(team => string.Join(
                '\t',
                team.TeamId,
                team.Name,
                team.Role,
                team.Encryption,
                team.UnreadableItems,
                TeamLibraryNotices.Of(team),
                library.HistoryOf(team.TeamId))),
            .. _workbench.TeamVaults.Teams.SelectMany(VaultRows),
            .. library.Kept.Select(kept =>
                $"{kept.Scope}\t{library.IsCopied(kept)}\t{string.Join('\t', kept.Edits.Select(edit => edit.Item.Id))}"),
            .. library.KeptLiveTexts.Select(kept => $"{kept.Vault}\t{kept.QueryId}\t{kept.Blocked}\t{kept.Text}"),
            .. _models.Values.SelectMany(model =>
                model.ToRotate.Select(credential => _keyCards.CopyName(model.Team.Id, credential) ?? string.Empty)),
        ]);
    }

    // A call made under a sign-in that ended reads as the change it was.
    private Func<Task<ITeamCalls>> CallsFor(string? session) => () => _workbench.SignInSession == session
        ? _workbench.Sync.GetTeamCallsAsync()
        : Task.FromException<ITeamCalls>(new TableProException(KeyErrors.Changed));

    private void OnModelChanged(object? sender, EventArgs e) => Render();

    private void OnEncryptionChanged(object? sender, EventArgs e)
    {
        if (sender is TeamEncryptionModel { Row: not null } model
            && _cards.TryGetValue(model.View.TeamId, out var shown) && shown.Beside.Equals(Beside(model)))
        {
            shown.Card.Show();
            return;
        }

        Render();
    }

    private static object Beside(TeamEncryptionModel model) =>
        (model.SendAgain.Count, model.Unreadable, model.Failure, model.SentAgain);

    private void Render()
    {
        _shown = Shown();
        _cards.Clear();
        TeamsHost.Children.Clear();
        var library = _workbench.TeamLibrary;
        if (!_workbench.TeamLibraryAvailable)
        {
            TeamsHost.Children.Add(Card("TeamKeysEmpty", Strings.Get("TeamKeysUnavailable"), null, null));
            return;
        }

        AddKept();
        AddKeptLiveTexts();
        AddVaults();
        if (_models.Count == 0 && !_workbench.TeamVaults.Teams.SelectMany(VaultRows).Any())
        {
            TeamsHost.Children.Add(library.LoadFailure is { } failure
                ? Card(
                    "TeamKeysEmpty",
                    Strings.Get("TeamLibraryReadFailed"),
                    Strings.Error(failure),
                    ActionButton("TeamKeysTryAgain", "AccountTryAgain", () =>
                    {
                        _workbench.RefreshTeamLibrary();
                        return Task.CompletedTask;
                    }))
                : Card("TeamKeysEmpty", Strings.Get("TeamKeysNoTeams"), null, null));
            return;
        }

        if (_signInFailure is { } signIn)
        {
            TeamsHost.Children.Add(EncryptionBar(InfoBarSeverity.Error, string.Empty, Strings.Error(signIn)));
        }

        foreach (var team in KeyTeams)
        {
            if (_models.TryGetValue(team.TeamId, out var model))
            {
                AddTeam(model);
            }
        }
    }

    private void AddTeam(TeamKeysModel model)
    {
        var name = TeamText.Team(model.Team.Name);
        if (model.Failure is { } failure)
        {
            var bar = new InfoBar
            {
                Title = Strings.Format("TeamKeysFailedTitle", name),
                Message = TeamText.KeysFailure(failure),
                Severity = InfoBarSeverity.Error,
                IsClosable = false,
                IsOpen = true,
            };
            AutomationProperties.SetAutomationId(bar, "TeamKeysFailure");
            TeamsHost.Children.Add(bar);
        }

        var encryption = _encryption.GetValueOrDefault(model.Team.Id);
        if (encryption is not null)
        {
            AddEncryptionBars(encryption, name);
        }

        var card = new SettingsExpander
        {
            Header = name,
            Description = Strings.Sentences(Describe(model), TeamEncryptionText.KeyHoldsEdits(encryption?.View.Access)),
            IsExpanded = true,
        };
        if (model.Work is not null)
        {
            card.Content = Ring();
        }
        else if (Action(model) is { } action)
        {
            card.Content = action;
        }

        AutomationProperties.SetAutomationId(card, "TeamKeysCard");
        AutomationProperties.SetName(card, name);
        if (encryption is not null)
        {
            AddEncryption(card, encryption);
        }

        foreach (var notice in model.Notices)
        {
            card.Items.Add(_keyCards.Notice(model, notice, notice.Account is { } account && model.MustCompare(account)));
        }

        if (model.Snapshot is { } snapshot && model.Team.ManagesKeys)
        {
            foreach (var member in snapshot.Members)
            {
                card.Items.Add(MemberCard(model, member));
            }

            foreach (var device in snapshot.Stopped)
            {
                card.Items.Add(_keyCards.Stopped(model, device));
            }
        }

        foreach (var credential in _keyCards.ToRotate(model))
        {
            card.Items.Add(credential);
        }

        // A team whose vaults have pages shows it there.
        if (!_workbench.TeamVaults.Offers(model.Team.Id)
            && ItemHistoryDialogs.Card(_workbench, _shell, this, model.Team.Id, ActionButton) is { } history)
        {
            card.Items.Add(history);
        }

        TeamsHost.Children.Add(card);
    }

    private void AddEncryptionBars(TeamEncryptionModel model, string name)
    {
        if (model.Failure is { } failure)
        {
            TeamsHost.Children.Add(EncryptionBar(
                InfoBarSeverity.Error,
                Strings.Format("TeamEncryptionFailedTitle", name),
                TeamText.Failure(failure)));
        }

        if (model.SentAgain is { } outcome)
        {
            TeamsHost.Children.Add(EncryptionBar(InfoBarSeverity.Warning, name, TeamText.Outcome(outcome)));
        }
    }

    private static InfoBar EncryptionBar(InfoBarSeverity severity, string title, string message)
    {
        var bar = new InfoBar { Title = title, Message = message, Severity = severity, IsClosable = false, IsOpen = true };
        AutomationProperties.SetAutomationId(bar, "TeamEncryptionBar");
        return bar;
    }

    private void AddEncryption(SettingsExpander expander, TeamEncryptionModel model)
    {
        // The key's own status words every other notice.
        if (TeamLibraryNotices.Of(model.View) is { } notice)
        {
            var act = TeamLibraryNotices.ActionOf(notice);
            if (act is TeamLibraryNoticeAction.SignIn or TeamLibraryNoticeAction.OpenAccountKeys)
            {
                expander.Items.Add(Card(
                    "TeamLibraryNotice",
                    TeamEncryptionText.Notice(notice, model.View.WaitingItems),
                    null,
                    ActionButton("TeamLibraryNoticeAction", "TeamLibraryNoticeAction_" + act, () => RunNoticeAsync(act))));
            }
        }

        if (model.Row is null)
        {
            return;
        }

        var row = new TeamEncryptionCard(model, action => RunEncryptionAsync(model, action));
        _cards[model.View.TeamId] = (row, Beside(model));
        expander.Items.Add(row.Element);
        if (model.SendAgain.Count > 0)
        {
            expander.Items.Add(Card(
                "TeamSendAgain",
                Strings.Plural("TeamSendAgainHeader", model.SendAgain.Count, model.SendAgain.Count),
                Strings.Get("TeamSendAgainExplain"),
                ActionButton(
                    "TeamSendAgainOpen",
                    "TeamSendAgainEllipsis",
                    () => TeamEncryptionDialogs.SendAgainAsync(this, _workbench, model))));
        }

        if (model.Unreadable > 0)
        {
            expander.Items.Add(Card(
                "TeamUnreadable",
                Strings.Plural("TeamUnreadableHeader", model.Unreadable, model.Unreadable),
                Strings.Get("TeamUnreadableExplain"),
                ActionButton(
                    "TeamUnreadableOpen",
                    "TeamUnreadableEllipsis",
                    () => TeamEncryptionDialogs.RemoveUnreadableAsync(this, _workbench, model))));
        }
    }

    private async Task RunNoticeAsync(TeamLibraryNoticeAction action)
    {
        if (action == TeamLibraryNoticeAction.OpenAccountKeys)
        {
            _shell.ShowAccountKeys();
            return;
        }

        _signInFailure = null;
        try
        {
            await _workbench.SignInAsync().ConfigureAwait(true);
        }
        catch (TableProException exception)
        {
            _signInFailure = exception.Error;
        }

        Render();
    }

    private async Task RunEncryptionAsync(TeamEncryptionModel model, TeamEncryptionAction action)
    {
        switch (action)
        {
            case TeamEncryptionAction.TurnOn or TeamEncryptionAction.TurnOnAgain:
                await TeamEncryptionDialogs.TurnOnAsync(this, _workbench, model.View).ConfigureAwait(true);
                break;
            case TeamEncryptionAction.Pause:
                await model.PauseAsync().ConfigureAwait(true);
                break;
            case TeamEncryptionAction.Review:
                await TeamEncryptionDialogs.ReviewItemsAsync(this, _workbench, model).ConfigureAwait(true);
                break;
            default:
                await model.ResumeAsync().ConfigureAwait(true);
                break;
        }
    }

    private static string Describe(TeamKeysModel model)
    {
        if (model.Snapshot is not { } snapshot)
        {
            return model.LoadFailure is { } failure ? Strings.Error(failure) : Strings.Get("TeamKeysLoading");
        }

        var status = TeamKeysModel.StatusOf(snapshot, model.Team);
        return status switch
        {
            TeamKeyStatus.NoKeys when model.Team.StartsKeys => Strings.Get("TeamKeyStatus_NoKeysCreate"),
            TeamKeyStatus.NoHolderLeft when model.Team.IsOwner => Strings.Get("TeamKeyStatus_NoHolderLeftRestart"),
            TeamKeyStatus.Ended when model.Team.IsOwner => Strings.Get("TeamKeyStatus_EndedOwner"),
            // The pass that reads the team failed, as offline.
            TeamKeyStatus.ReadingKeys when model.LoadFailure is { } failure => Strings.Error(failure),
            // The check a person asked for failed.
            TeamKeyStatus.UpdateNeeded when model.LoadFailure is { } failure =>
                Strings.Sentences(TeamText.KeyStatus(status), Strings.Error(failure)),
            TeamKeyStatus.UpdateNeeded when model.CheckedJustNow =>
                Strings.Sentences(TeamText.KeyStatus(status), Strings.Get("KeysCheckedJustNow")),
            TeamKeyStatus.NewestWaits when snapshot.NextVersionWaitsFor is { } waits => Strings.Format(
                waits.WordsDiffer ? "TeamKeyStatus_NewestWaitsWords" : "TeamKeyStatus_NewestWaits",
                VaultText.Name(waits.Person)),
            TeamKeyStatus.Holder => Strings.Format("TeamKeyStatus_Holder", snapshot.Version ?? 0),
            TeamKeyStatus.RotationDue when model.RotationWaitsForConfirming is { Count: > 0 } waits =>
                model.Team.ManagesKeys
                    ? Strings.Format("TeamKeyStatus_RotationWaitsConfirm", Names(waits))
                    : Strings.Get("TeamKeyStatus_RotationWaitsAdmin"),
            TeamKeyStatus.RotationDue when model.RotationWaitsFor is { Count: > 0 } waits =>
                Strings.Format("TeamKeyStatus_RotationWaits", Names(waits)),
            TeamKeyStatus.RotationDue when model.Team.ManagesKeys =>
                Strings.Sentences(TeamText.KeyStatus(status), Strings.Get("TeamKeyStatus_RotationDueManager")),
            _ => TeamText.KeyStatus(status),
        };
    }

    private Button? Action(TeamKeysModel model)
    {
        if (model.Snapshot is not { } snapshot)
        {
            return model.LoadFailure is not null
                ? ActionButton("TeamKeysTryAgain", "AccountTryAgain", model.RefreshAsync)
                : null;
        }

        return TeamKeysModel.StatusOf(snapshot, model.Team) switch
        {
            TeamKeyStatus.ReadingKeys when model.LoadFailure is not null =>
                ActionButton("TeamKeysTryAgain", "AccountTryAgain", model.RefreshAsync),
            TeamKeyStatus.UpdateNeeded =>
                ActionButton("TeamKeysCheckAgain", "KeysCheckAgain", model.CheckAgainAsync),
            TeamKeyStatus.RestartHeld =>
                ActionButton("TeamKeysCompare", "TeamCompareWords", () => TeamDialogs.HeldRestartAsync(this, _workbench, model)),
            TeamKeyStatus.NewestWaits when snapshot.NextVersionWaitsFor is { } waits =>
                ActionButton("TeamKeysCompareNewest", "TeamCompareWords", () => CompareNewestAsync(model, waits)),
            TeamKeyStatus.NoKeys when model.Team.StartsKeys =>
                ActionButton("TeamKeysCreate", "TeamCreateKeys", model.CreateKeysAsync),
            TeamKeyStatus.NoHolderLeft when model.Team.IsOwner =>
                ActionButton("TeamKeysRestart", "TeamStartOver", () => TeamDialogs.RestartAsync(
                    this,
                    _workbench,
                    model,
                    _encryption.GetValueOrDefault(model.Team.Id))),
            TeamKeyStatus.AwaitingConfirmation or TeamKeyStatus.AwaitingAnotherAdmin =>
                ActionButton("TeamKeysShowWords", "TeamShowMyWordsButton", () => TeamDialogs.OwnWordsAsync(this, _workbench)),
            TeamKeyStatus.RotationDue when model.Team.ManagesKeys && model.RotationWaitsFor is { Count: > 0 } waits =>
                ActionButton("TeamKeysRotateWithout", "TeamRotateWithout", () => RotateWithoutAsync(model, waits)),
            TeamKeyStatus.RotationDue when model.Team.ManagesKeys =>
                ActionButton("TeamKeysRotate", "TeamRotate", () =>
                    _keyCards.RotateAsync(model, "TeamRotateTitle", "TeamRotateMessage")),
            _ => null,
        };
    }

    private SettingsCard MemberCard(TeamKeysModel model, MemberKeys member) => Card(
        "TeamMember",
        TeamText.MemberName(member),
        Strings.List([TeamText.Role(member.Role), TeamText.MemberStatus(member.Status)]),
        _keyCards.MemberButton(model, member, model.MustCompare(member.Account)));

    // The person can have left the team since, and then comparing gives them no key.
    private Task<bool> CompareNewestAsync(TeamKeysModel model, NextVersionWait waits)
    {
        var status = waits.WordsDiffer ? MemberKeyStatus.WordsDiffer : MemberKeyStatus.Alert;
        var listed = model.Member(waits.Person.Account);
        var gone = listed is null && model.Snapshot is { RosterKnown: true }
            ? VaultText.Say(VaultPeople.Gone(waits.Person, VaultAbsence.Team))
            : null;
        var member = (listed ?? VaultPeople.Keys(waits.Person, TeamRole.Member, status)) with { Status = status };
        return waits.WordsDiffer
            ? TeamDialogs.ConfirmMemberAsync(this, _workbench, model, member, gone)
            : TeamDialogs.KeyChangeAsync(this, _workbench, model, member, mustCompare: true, gone);
    }

    private async Task RotateWithoutAsync(TeamKeysModel model, IReadOnlyList<MemberKeys> waits)
    {
        if (await KeyDialogs.ConfirmAsync(
                this,
                Strings.Format("TeamRotateWithoutTitle", Names(waits)),
                Strings.Get("TeamRotateWithoutMessage"),
                Strings.Get("TeamRotateButton"),
                "TeamRotateWithoutDialog").ConfigureAwait(true))
        {
            await model.RotateAsync([.. waits.Select(member => member.Account)]).ConfigureAwait(true);
        }
    }

    private static string Names(IReadOnlyList<MemberKeys> members) =>
        Strings.ListAnd([.. members.Select(TeamText.MemberName)]);

    private async void OnShowMyWords(object sender, RoutedEventArgs e) =>
        await TeamDialogs.OwnWordsAsync(this, _workbench).ConfigureAwait(true);

    // One flow at a time from this page; each team reads again once its action ends.
    private Button ActionButton(string automationId, string text, Func<Task> run)
    {
        var button = new Button { Content = Strings.Get(text), IsEnabled = !_busy };
        AutomationProperties.SetAutomationId(button, automationId);
        button.Click += async (_, _) =>
        {
            if (_busy)
            {
                return;
            }

            _busy = true;
            Render();
            try
            {
                await run().ConfigureAwait(true);
            }
            finally
            {
                _busy = false;
                Render();
            }
        };
        return button;
    }

    private static SettingsCard Card(string automationId, string header, string? description, object? content) =>
        TeamKeyCards.Card(automationId, header, description, content);

    private static ProgressRing Ring() => new() { Width = 20, Height = 20, IsActive = true };
}
