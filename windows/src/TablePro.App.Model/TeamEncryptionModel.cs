using TablePro.Interop;

namespace TablePro.App.Model;

public enum TeamEncryptionLine
{
    ServerCannot,
    Off,
    OffAskOwner,
    Encrypting,
    ReadingProgress,
    Converting,
    Paused,
    NeedsAnswers,
    WaitingForNetwork,
    Stopped,
    Finishing,
    Encrypted,

    // The server calls the team encrypted, and some of the items it served aren't.
    NotFullyEncrypted,
    UndoneOwner,
    Undone,
    ServerTooOld,
}

public enum TeamEncryptionAction
{
    TurnOn,
    TurnOnAgain,
    Pause,
    Resume,
    TryAgain,
    Review,
}

// What a team's encryption row says and offers. RequiredAfter is a company server's date for a team that is off, and
// Overdue that it has passed.
public sealed record TeamEncryptionRow(TeamEncryptionLine Line, IReadOnlyList<TeamEncryptionAction> Actions)
{
    public (int Done, int Total)? Progress { get; init; }

    public int Undecided { get; init; }

    public string? Code { get; init; }

    public DateTimeOffset? RequiredAfter { get; init; }

    public bool Overdue { get; init; }

    public int WaitingItems { get; init; }

    // Some items can wait for a moment, until this computer reads the encrypted ones.
    public bool Warns => Overdue || (Line == TeamEncryptionLine.NotFullyEncrypted && Code is not null) || Line is TeamEncryptionLine.NeedsAnswers or TeamEncryptionLine.Stopped
        or TeamEncryptionLine.UndoneOwner or TeamEncryptionLine.Undone or TeamEncryptionLine.ServerTooOld;

    public static TeamEncryptionRow? Of(
        TeamEncryption? encryption,
        KeysTeam team,
        TeamConversion? conversion,
        DateTimeOffset now,
        int waitingItems = 0)
    {
        ArgumentNullException.ThrowIfNull(team);
        return encryption switch
        {
            null => null,
            { State: TeamEncryptionState.Off } off => new TeamEncryptionRow(
                team.IsOwner ? TeamEncryptionLine.Off : TeamEncryptionLine.OffAskOwner,
                team.StartsKeys ? [TeamEncryptionAction.TurnOn] : [])
            {
                RequiredAfter = off.RequiredAfter,
                Overdue = off.RequiredAfter is { } date && date <= now,
            },
            { State: TeamEncryptionState.Sealing } when !team.IsOwner => new(TeamEncryptionLine.Encrypting, []),
            { State: TeamEncryptionState.Sealing } => OfConversion(conversion),
            { State: TeamEncryptionState.Sealed } => OfSealed(team, conversion, waitingItems),
            { State: TeamEncryptionState.Undone } when team.IsOwner =>
                new(TeamEncryptionLine.UndoneOwner, team.StartsKeys ? [TeamEncryptionAction.TurnOnAgain] : []),
            { State: TeamEncryptionState.Undone } => new(TeamEncryptionLine.Undone, []),
            { State: TeamEncryptionState.ServerTooOld } => new(TeamEncryptionLine.ServerTooOld, []),
            _ => new(TeamEncryptionLine.ServerCannot, []),
        };
    }

    private static TeamEncryptionRow OfSealed(KeysTeam team, TeamConversion? conversion, int waitingItems)
    {
        var code = conversion is { Phase: TeamConversionPhase.Failed } failed ? failed.Code : null;
        if (waitingItems == 0 && code != TeamProblems.LeftInTheClear)
        {
            return new(TeamEncryptionLine.Encrypted, []);
        }

        if (team.IsOwner && conversion?.Phase
            is TeamConversionPhase.Converting or TeamConversionPhase.WaitingForDecisions or TeamConversionPhase.WaitingForNetwork)
        {
            return OfConversion(conversion);
        }

        return new(TeamEncryptionLine.NotFullyEncrypted, team.IsOwner ? [TeamEncryptionAction.TryAgain] : [])
        {
            WaitingItems = waitingItems,
            Code = code,
        };
    }

    private static TeamEncryptionRow OfConversion(TeamConversion? conversion)
    {
        // The core names one, paused if it runs nowhere, once its first pass read the server's rows.
        if (conversion is null)
        {
            return new(TeamEncryptionLine.ReadingProgress, []);
        }

        var asks = conversion.Undecided.Count > 0;
        (TeamEncryptionLine Line, TeamEncryptionAction? Action) shown = conversion.Phase switch
        {
            TeamConversionPhase.Converting => (TeamEncryptionLine.Converting, TeamEncryptionAction.Pause),
            TeamConversionPhase.Paused => (TeamEncryptionLine.Paused, TeamEncryptionAction.Resume),
            TeamConversionPhase.WaitingForNetwork => (TeamEncryptionLine.WaitingForNetwork, TeamEncryptionAction.Pause),
            TeamConversionPhase.Failed => (TeamEncryptionLine.Stopped, TeamEncryptionAction.TryAgain),
            TeamConversionPhase.WaitingForDecisions => (TeamEncryptionLine.NeedsAnswers, null),
            // The team reads as sealed from the next pass on.
            _ => (TeamEncryptionLine.Finishing, null),
        };
        if (conversion.Phase == TeamConversionPhase.Done)
        {
            return new(shown.Line, []);
        }

        List<TeamEncryptionAction> actions = [];
        if (asks)
        {
            actions.Add(TeamEncryptionAction.Review);
        }

        if (shown.Action is { } action)
        {
            actions.Add(action);
        }

        return new(shown.Line, actions)
        {
            Progress = conversion.Total > 0 ? (Math.Min(conversion.Done, conversion.Total), conversion.Total) : null,
            Undecided = conversion.Undecided.Count,
            Code = conversion.Code,
        };
    }
}

public enum TeamEncryptionWork
{
    Pausing,
    Resuming,
    Deciding,
    SendingAgain,
    RemovingUnreadable,
}

// One team's encryption on the Team keys page (core ADR 0152): how far it got, the items the owner answers for, and what
// a restore or a key restart left behind. It reads again when the core says the team changed, never on a timer.
// Everything runs on the UI thread.
public sealed class TeamEncryptionModel
{
    private readonly Func<Task<ITeamCalls>> _calls;
    private readonly StepUpRetry _stepUp;
    private readonly Func<DateTimeOffset> _now;

    // The owner what shows was read under, so a choice made on it never reaches another account.
    private TeamLibraryOwner? _owner;
    private int _generation;

    // The items to send again are read from the server, so once each time the page opens and never on a change.
    private bool _wantsSendAgain = true;
    private int _sendAgainReads;

    public TeamEncryptionModel(
        TeamView team,
        Func<Task<ITeamCalls>> calls,
        StepUpRetry stepUp,
        Func<DateTimeOffset>? now = null)
    {
        ArgumentNullException.ThrowIfNull(team);
        ArgumentNullException.ThrowIfNull(calls);
        ArgumentNullException.ThrowIfNull(stepUp);
        View = team;
        _calls = calls;
        _stepUp = stepUp;
        _now = now ?? (() => DateTimeOffset.Now);
    }

    public event EventHandler? Changed;

    public TeamView View { get; private set; }

    public KeysTeam Team => KeysTeam.Of(View);

    public TeamConversion? Conversion { get; private set; }

    public IReadOnlyList<TeamNamedItem> SendAgain { get; private set; } = [];

    // Items a restart left on the server under a key no one holds, which only the owner removes.
    public int Unreadable => Team.IsOwner ? View.UnreadableItems : 0;

    public TeamEncryptionWork? Work { get; private set; }

    public CoreError? LoadFailure { get; private set; }

    // What the last action met.
    public CoreError? Failure { get; private set; }

    // What Send again left to say, null once everything went.
    public TeamPublishOutcome? SentAgain { get; private set; }

    public bool IsEncrypted => TeamEncryptions.IsEncrypted(View.Encryption);

    public TeamEncryptionRow? Row => TeamEncryptionRow.Of(View.Encryption, Team, Conversion, _now(), View.WaitingItems);

    private bool IsSealed => View.Encryption?.State == TeamEncryptionState.Sealed;

    private bool ReadsConversion => Team.IsOwner
        && (View.Encryption?.State == TeamEncryptionState.Sealing || (IsSealed && View.WaitingItems > 0));

    private bool ReadsSendAgain => Team.ManagesKeys && View.Access == TeamAccess.Ready
        && View.Encryption?.State is TeamEncryptionState.Sealing or TeamEncryptionState.Sealed;

    public void Follow(TeamView team)
    {
        ArgumentNullException.ThrowIfNull(team);
        View = team;
        if (!ReadsConversion)
        {
            Conversion = null;
        }

        if (!ReadsSendAgain)
        {
            SendAgain = [];
            _wantsSendAgain = true;
        }
    }

    // The page opened again.
    public Task OpenAsync()
    {
        _wantsSendAgain = true;
        return LoadAsync();
    }

    // A read that fails keeps what shows and says why.
    public async Task LoadAsync()
    {
        var generation = ++_generation;
        TeamConversion? conversion = null;
        CoreError? failure = null;
        if (ReadsConversion)
        {
            try
            {
                var calls = await _calls().ConfigureAwait(true);
                var owner = calls.Owner ?? throw new TableProException(TeamLibraryModel.NoOwner);
                conversion = await calls.GetTeamConversionAsync(owner, View.TeamId).ConfigureAwait(true);
                if (generation == _generation)
                {
                    _owner = owner;
                }
            }
            catch (Exception exception) when (KeyErrors.Of(exception) is { } error)
            {
                failure = error;
            }
        }

        if (generation != _generation)
        {
            return;
        }

        LoadFailure = failure;
        if (failure is null)
        {
            Conversion = conversion;
        }

        Changed?.Invoke(this, EventArgs.Empty);
        if (_wantsSendAgain && ReadsSendAgain)
        {
            await LoadSendAgainAsync().ConfigureAwait(true);
        }
    }

    // Nothing shows for a read that failed: the next time the page opens reads again.
    private async Task LoadSendAgainAsync()
    {
        _wantsSendAgain = false;
        var read = ++_sendAgainReads;
        try
        {
            var calls = await _calls().ConfigureAwait(true);
            var owner = calls.Owner ?? throw new TableProException(TeamLibraryModel.NoOwner);
            var items = await calls.GetTeamItemsToSendAgainAsync(owner, View.TeamId).ConfigureAwait(true);
            if (read != _sendAgainReads || !ReadsSendAgain)
            {
                return;
            }

            _owner = owner;
            SendAgain = items;
            Changed?.Invoke(this, EventArgs.Empty);
        }
        catch (Exception exception) when (KeyErrors.Of(exception) is not null)
        {
            // The rest of the row still shows.
        }
    }

    public Task<bool> PauseAsync() => PerformAsync(TeamEncryptionWork.Pausing, (calls, owner) =>
        calls.PauseTeamConversionAsync(owner, View.TeamId));

    // Once the server calls the team encrypted, the core resumes nothing and takes a new turn on instead.
    public Task<bool> ResumeAsync() => PerformAsync(TeamEncryptionWork.Resuming, async (calls, owner) =>
        Conversion = IsSealed
            ? await calls.TurnOnTeamEncryptionAsync(owner, View.TeamId, []).ConfigureAwait(true)
            : await calls.ResumeTeamConversionAsync(owner, View.TeamId).ConfigureAwait(true));

    public Task<bool> DecideAsync(IReadOnlyList<TeamItemDecision> decisions)
    {
        ArgumentNullException.ThrowIfNull(decisions);
        return PerformAsync(TeamEncryptionWork.Deciding, async (calls, owner) =>
            Conversion = await calls.DecideTeamItemsAsync(owner, View.TeamId, decisions).ConfigureAwait(true));
    }

    public Task<bool> SendAgainAsync(IReadOnlyList<TeamItemRef> items)
    {
        ArgumentNullException.ThrowIfNull(items);
        SentAgain = null;
        return PerformAsync(TeamEncryptionWork.SendingAgain, async (calls, owner) =>
        {
            var outcome = TeamLibraryModel.Outcome(
                await calls.SendTeamItemsAgainAsync(owner, View.TeamId, items).ConfigureAwait(true));
            SentAgain = outcome is TeamPublishOutcome.Published or TeamPublishOutcome.Unchanged ? null : outcome;
            _wantsSendAgain = true;
        });
    }

    public Task<bool> RemoveUnreadableAsync() => PerformAsync(TeamEncryptionWork.RemovingUnreadable, (calls, owner) =>
        calls.RemoveUnreadableTeamItemsAsync(owner, View.TeamId));

    // Read before the owner starts the key over; the dialog words a failure itself.
    public async Task<TeamRestartPreview> PreviewRestartAsync()
    {
        var calls = await _calls().ConfigureAwait(true);
        var owner = calls.Owner ?? throw new TableProException(TeamLibraryModel.NoOwner);
        return await calls.GetTeamRestartPreviewAsync(owner, View.TeamId).ConfigureAwait(true);
    }

    private async Task<bool> PerformAsync(TeamEncryptionWork work, Func<ITeamCalls, TeamLibraryOwner, Task> call)
    {
        if (Work is not null)
        {
            return false;
        }

        Work = work;
        Failure = null;
        Changed?.Invoke(this, EventArgs.Empty);
        var done = false;
        try
        {
            var calls = await _calls().ConfigureAwait(true);
            var owner = _owner ?? calls.Owner ?? throw new TableProException(TeamLibraryModel.NoOwner);
            await _stepUp.RunAsync(() => call(calls, owner)).ConfigureAwait(true);
            done = true;
        }
        catch (Exception exception) when (KeyErrors.Of(exception) is { } error)
        {
            // A sign-in page the person closed says nothing.
            if (error.Code != KeyErrors.Cancelled.Code)
            {
                Failure = error;
            }
        }
        finally
        {
            Work = null;
        }

        await LoadAsync().ConfigureAwait(true);
        return done;
    }
}
