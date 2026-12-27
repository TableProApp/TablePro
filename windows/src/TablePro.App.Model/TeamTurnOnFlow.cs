using TablePro.Interop;

namespace TablePro.App.Model;

public enum TeamTurnOnStep
{
    Checking,

    // The readiness could not be read, so nothing is offered but another try.
    Unread,
    Review,
    Started,
}

// An owner turning a team's encryption on, or on again after a restore (core ADR 0152, Turning it on): what is in the
// way, who loses the library until they are ready, then the start. Everything runs on the UI thread.
public sealed class TeamTurnOnFlow
{
    private readonly Func<Task<ITeamCalls>> _calls;
    private readonly StepUpRetry _stepUp;
    private TeamKeys? _keys;

    public TeamTurnOnFlow(TeamView team, Func<Task<ITeamCalls>> calls, StepUpRetry stepUp)
    {
        ArgumentNullException.ThrowIfNull(team);
        ArgumentNullException.ThrowIfNull(calls);
        ArgumentNullException.ThrowIfNull(stepUp);
        View = team;
        _calls = calls;
        _stepUp = stepUp;
    }

    public event EventHandler? Changed;

    public TeamView View { get; }

    public TeamTurnOnStep Step { get; private set; } = TeamTurnOnStep.Checking;

    public TeamEncryptionReadiness? Readiness { get; private set; }

    public bool IsWorking { get; private set; }

    public CoreError? Failure { get; private set; }

    // The server found another reason after the list was shown, so the list was read again.
    public bool FoundMore { get; private set; }

    public bool IsAgain => View.Encryption?.State == TeamEncryptionState.Undone;

    public bool IsBlocked => Readiness is { Blockers.Count: > 0 };

    public bool HasPeopleAtRisk => Readiness is { People.Count: > 0 };

    // The server can't turn it on for this team now, whatever the row said when the dialog opened.
    public bool IsUnavailable => Readiness is
        { State: TeamEncryptionState.Unavailable or TeamEncryptionState.ServerTooOld };

    public bool CanTurnOn => Step == TeamTurnOnStep.Review && !IsWorking && !IsBlocked && !IsUnavailable;

    // A team with no key at all takes its first one from the owner here.
    public bool NeedsFirstKey => Step == TeamTurnOnStep.Review
        && Readiness is { } readiness && readiness.Blockers.Any(blocker => blocker is TeamEncryptionBlocker.NotHolder)
        && _keys is { } keys && TeamKeysModel.StatusOf(keys, KeysTeam.Of(View)) == TeamKeyStatus.NoKeys;

    public bool CanCreateKeys => NeedsFirstKey && !IsWorking;

    // The readiness's own name, else the roster's; the account id is better than leaving someone out.
    public string NameOf(TeamPersonAtRisk person)
    {
        ArgumentNullException.ThrowIfNull(person);
        var member = _keys?.Members.FirstOrDefault(each =>
            string.Equals(each.Account, person.Account, StringComparison.OrdinalIgnoreCase));
        return new[] { person.Name, person.Email, member?.Name, member?.Email }
            .FirstOrDefault(name => !string.IsNullOrWhiteSpace(name)) ?? person.Account;
    }

    public Task CheckAsync() => RunAsync(async (calls, owner) =>
    {
        FoundMore = false;
        await ReadAsync(calls, owner).ConfigureAwait(true);
    });

    public Task CreateKeysAsync() => RunAsync(async (calls, owner) =>
    {
        try
        {
            await _stepUp.RunAsync(() => calls.CreateTeamKeysAsync(View.TeamId)).ConfigureAwait(true);
        }
        catch (TableProException exception) when (TeamProblems.KeysExist(exception.Error))
        {
            // The check reads the key the other computer made.
        }

        await ReadAsync(calls, owner).ConfigureAwait(true);
    });

    // Names every person the list on screen shows, never one found since.
    public Task TurnOnAsync()
    {
        if (!CanTurnOn || Readiness is not { } shown)
        {
            return Task.CompletedTask;
        }

        IReadOnlyList<string> acknowledged = [.. shown.People.Select(person => person.Account)];
        return RunAsync(async (calls, owner) =>
        {
            try
            {
                await _stepUp.RunAsync(() => calls.TurnOnTeamEncryptionAsync(owner, View.TeamId, acknowledged))
                    .ConfigureAwait(true);
                Step = TeamTurnOnStep.Started;
            }
            catch (TableProException exception) when (exception.Code == TeamProblems.NotReady)
            {
                FoundMore = true;
                await ReadAsync(calls, owner).ConfigureAwait(true);
            }
        });
    }

    private async Task ReadAsync(ITeamCalls calls, TeamLibraryOwner owner)
    {
        var readiness = await calls.GetTeamEncryptionReadinessAsync(owner, View.TeamId).ConfigureAwait(true);
        try
        {
            _keys = await calls.GetTeamKeysAsync(View.TeamId).ConfigureAwait(true);
        }
        catch (Exception exception) when (KeyErrors.Of(exception) is not null)
        {
            // The names the readiness carries still show.
        }

        Readiness = readiness;
        // Another of the owner's computers turned it on meanwhile.
        Step = readiness.State is TeamEncryptionState.Sealing or TeamEncryptionState.Sealed
            ? TeamTurnOnStep.Started
            : TeamTurnOnStep.Review;
    }

    private async Task RunAsync(Func<ITeamCalls, TeamLibraryOwner, Task> work)
    {
        if (IsWorking)
        {
            return;
        }

        IsWorking = true;
        Failure = null;
        Changed?.Invoke(this, EventArgs.Empty);
        try
        {
            var calls = await _calls().ConfigureAwait(true);
            await work(calls, calls.Owner ?? throw new TableProException(TeamLibraryModel.NoOwner)).ConfigureAwait(true);
        }
        catch (Exception exception) when (KeyErrors.Of(exception) is { } error)
        {
            // A sign-in page the person closed says nothing.
            Failure = error.Code == KeyErrors.Cancelled.Code ? null : error;
            if (Readiness is null)
            {
                Step = TeamTurnOnStep.Unread;
            }
        }
        finally
        {
            IsWorking = false;
        }

        Changed?.Invoke(this, EventArgs.Empty);
    }
}
