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
    Encrypted,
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

    public bool Warns => Overdue || Line is TeamEncryptionLine.NeedsAnswers or TeamEncryptionLine.Stopped
        or TeamEncryptionLine.UndoneOwner or TeamEncryptionLine.Undone or TeamEncryptionLine.ServerTooOld;

    public static TeamEncryptionRow? Of(
        TeamEncryption? encryption,
        KeysTeam team,
        TeamConversion? conversion,
        bool conversionRead,
        DateTimeOffset now)
    {
        ArgumentNullException.ThrowIfNull(team);
        return encryption switch
        {
            null => null,
            { State: TeamEncryptionState.Off } off => new TeamEncryptionRow(
                team.IsOwner ? TeamEncryptionLine.Off : TeamEncryptionLine.OffAskOwner,
                team.IsOwner ? [TeamEncryptionAction.TurnOn] : [])
            {
                RequiredAfter = off.RequiredAfter,
                Overdue = off.RequiredAfter is { } date && date <= now,
            },
            { State: TeamEncryptionState.Sealing } when !team.IsOwner => new(TeamEncryptionLine.Encrypting, []),
            { State: TeamEncryptionState.Sealing } => OfConversion(conversion, conversionRead),
            { State: TeamEncryptionState.Sealed } => new(TeamEncryptionLine.Encrypted, []),
            { State: TeamEncryptionState.Undone } when team.IsOwner =>
                new(TeamEncryptionLine.UndoneOwner, [TeamEncryptionAction.TurnOnAgain]),
            { State: TeamEncryptionState.Undone } => new(TeamEncryptionLine.Undone, []),
            { State: TeamEncryptionState.ServerTooOld } => new(TeamEncryptionLine.ServerTooOld, []),
            _ => new(TeamEncryptionLine.ServerCannot, []),
        };
    }

    private static TeamEncryptionRow OfConversion(TeamConversion? conversion, bool read)
    {
        // The rows on the server are the progress, so a computer that runs nothing can take it up.
        if (conversion is null)
        {
            return read
                ? new(TeamEncryptionLine.Paused, [TeamEncryptionAction.Resume])
                : new(TeamEncryptionLine.ReadingProgress, []);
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
            _ => (TeamEncryptionLine.Encrypted, null),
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
    private bool _conversionRead;
    private int _generation;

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

    public IReadOnlyList<TeamItem> SendAgain { get; private set; } = [];

    // Items a restart left on the server under a key no one holds, as its preview counted them.
    public int Unreadable { get; private set; }

    public TeamEncryptionWork? Work { get; private set; }

    public CoreError? LoadFailure { get; private set; }

    // What the last action met.
    public CoreError? Failure { get; private set; }

    // What Send again left to say, null once everything went.
    public TeamPublishOutcome? SentAgain { get; private set; }

    public bool IsEncrypted => TeamEncryptions.IsEncrypted(View.Encryption);

    public TeamEncryptionRow? Row => TeamEncryptionRow.Of(View.Encryption, Team, Conversion, _conversionRead, _now());

    public void Follow(TeamView team)
    {
        ArgumentNullException.ThrowIfNull(team);
        View = team;
        if (team.Encryption?.State != TeamEncryptionState.Sealing)
        {
            Conversion = null;
            _conversionRead = false;
        }
    }

    // A read that fails keeps what shows and says why.
    public async Task LoadAsync()
    {
        var generation = ++_generation;
        var state = View.Encryption?.State;
        var readsConversion = Team.IsOwner && state == TeamEncryptionState.Sealing;
        var readsSendAgain = Team.ManagesKeys && View.Access == TeamAccess.Ready
            && state is TeamEncryptionState.Sealing or TeamEncryptionState.Sealed;
        TeamConversion? conversion = null;
        IReadOnlyList<TeamItem> sendAgain = [];
        CoreError? failure = null;
        if (readsConversion || readsSendAgain)
        {
            try
            {
                var calls = await _calls().ConfigureAwait(true);
                var owner = calls.Owner ?? throw new TableProException(TeamLibraryModel.NoOwner);
                if (readsConversion)
                {
                    conversion = await calls.GetTeamConversionAsync(owner, View.TeamId).ConfigureAwait(true);
                }

                if (readsSendAgain)
                {
                    sendAgain = await calls.GetTeamItemsToSendAgainAsync(owner, View.TeamId).ConfigureAwait(true);
                }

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
            _conversionRead = readsConversion;
            SendAgain = sendAgain;
        }

        Changed?.Invoke(this, EventArgs.Empty);
    }

    public Task<bool> PauseAsync() => PerformAsync(TeamEncryptionWork.Pausing, (calls, owner) =>
        calls.PauseTeamConversionAsync(owner, View.TeamId));

    public Task<bool> ResumeAsync() => PerformAsync(TeamEncryptionWork.Resuming, async (calls, owner) =>
        Conversion = await calls.ResumeTeamConversionAsync(owner, View.TeamId).ConfigureAwait(true));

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
        });
    }

    public async Task<bool> RemoveUnreadableAsync()
    {
        var removed = await PerformAsync(TeamEncryptionWork.RemovingUnreadable, (calls, owner) =>
            calls.RemoveUnreadableTeamItemsAsync(owner, View.TeamId)).ConfigureAwait(true);
        if (removed)
        {
            Unreadable = 0;
            Changed?.Invoke(this, EventArgs.Empty);
        }

        return removed;
    }

    // Read before the owner starts the key over; the dialog words a failure itself.
    public async Task<TeamRestartPreview> PreviewRestartAsync()
    {
        var calls = await _calls().ConfigureAwait(true);
        var owner = calls.Owner ?? throw new TableProException(TeamLibraryModel.NoOwner);
        return await calls.GetTeamRestartPreviewAsync(owner, View.TeamId).ConfigureAwait(true);
    }

    public void Restarted(TeamRestartPreview preview)
    {
        ArgumentNullException.ThrowIfNull(preview);
        Unreadable = preview.OnlyOnServer;
        Changed?.Invoke(this, EventArgs.Empty);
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
