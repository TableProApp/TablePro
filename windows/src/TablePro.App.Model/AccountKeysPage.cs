using TablePro.Interop;

namespace TablePro.App.Model;

// Settings > Sync > End-to-end encryption: this PC's key state, the devices holding the account's keys and the
// requests waiting for approval (core ADR 0056, Approving a device; Account flows). Everything runs on the UI thread.
public sealed class AccountKeysPage
{
    private readonly Func<Task<IKeyFlows>> _flows;
    private readonly StepUpRetry _stepUp;
    private readonly RecentCheck _check;
    private Task? _reloading;
    private bool _reloadsAgain;
    // Bumped when the account signs in or out, so a read still out for the old one lands nowhere.
    private int _generation;

    public AccountKeysPage(Func<Task<IKeyFlows>> flows, StepUpRetry stepUp)
    {
        ArgumentNullException.ThrowIfNull(flows);
        ArgumentNullException.ThrowIfNull(stepUp);
        _flows = flows;
        _stepUp = stepUp;
        _check = new RecentCheck(() => Changed?.Invoke(this, EventArgs.Empty));
    }

    public event EventHandler? Changed;

    public bool CheckedJustNow => _check.IsShown;

    public KeyState? State { get; private set; }

    public CoreError? StateFailure { get; private set; }

    public bool IsLoading { get; private set; }

    // The page's own pass, which an Unknown key state waits for. It always ends, so the page never waits on it for good.
    public KeysPass Pass { get; private set; } = KeysPass.NotRun.Instance;

    public IReadOnlyList<KeyDevice> Devices { get; private set; } = [];

    public CoreError? DevicesFailure { get; private set; }

    public IReadOnlyList<ApprovalRequest> Requests { get; private set; } = [];

    public IReadOnlyList<AccountKeyNotice> Notices { get; private set; } = [];

    // The request a notice's Approve named, whose approval opens once a read lists it.
    public string? PendingReview { get; private set; }

    // The key device whose row is going.
    public string? Removing { get; private set; }

    // The device row a removal is choosing its way for or removing, for the pages that list rows.
    public string? RemovingRow { get; private set; }

    public bool IsApproved => State is KeyState.Approved;

    // A reset needs keys on the account: from an approved PC, one waiting for approval or a locked one. Every PC shows a
    // pending one, whatever locks it.
    public bool ShowsResets => State is KeyState.Approved or KeyState.NeedsApproval or KeyState.Locked;

    // This PC first, then by when each joined, oldest first.
    public static IReadOnlyList<KeyDevice> Ordered(IReadOnlyList<KeyDevice> devices)
    {
        ArgumentNullException.ThrowIfNull(devices);
        return
        [
            .. devices
                .OrderByDescending(device => device.IsThisDevice)
                .ThenBy(device => device.AddedAt ?? DateTimeOffset.MaxValue),
        ];
    }

    public void Review(string request)
    {
        ArgumentNullException.ThrowIfNull(request);
        PendingReview = request;
    }

    // Once, after a read: the request still listed, or null for one that ended meanwhile; the page lists what is open.
    public ApprovalRequest? TakeReview()
    {
        if (PendingReview is not { } pending)
        {
            return null;
        }

        PendingReview = null;
        return Requests.FirstOrDefault(request => request.Request == pending);
    }

    // A locked PC asks again only where the lock leaves it a way back on this sign-in.
    public static bool CanAskForApproval(SyncLockCause cause) => cause is SyncLockCause.LeftOutOfRotation
        or SyncLockCause.OwnAccountReset or SyncLockCause.Unanchored or SyncLockCause.PersonalStopped;

    public static bool CanRecover(SyncLockCause cause) =>
        cause is SyncLockCause.LeftOutOfRotation or SyncLockCause.Unanchored or SyncLockCause.PersonalStopped;

    // A conflict in the personal or history scope, and the account's own recovery key replaced (core ADR 0056,
    // Rollback and Replace Recovery Key). A teammate's notices show on its team's page.
    public static IReadOnlyList<AccountKeyNotice> NoticesFor(IReadOnlyList<KeyNotice> notices)
    {
        ArgumentNullException.ThrowIfNull(notices);
        return
        [
            .. notices
                .Select(notice => notice.Kind switch
                {
                    KeyNoticeKind.OwnRecoveryKeyReplaced =>
                        new AccountKeyNotice(notice.Id, AccountKeyNoticeKind.RecoveryKeyReplaced),
                    KeyNoticeKind.Conflict { Scope: "personal" or "history" } =>
                        new AccountKeyNotice(notice.Id, AccountKeyNoticeKind.Conflict),
                    _ => null,
                })
                .OfType<AccountKeyNotice>(),
        ];
    }

    // Another account's keys, devices and requests are never shown under this one.
    public void ForgetAccount()
    {
        _generation++;
        State = null;
        StateFailure = null;
        Devices = [];
        DevicesFailure = null;
        Requests = [];
        Notices = [];
        PendingReview = null;
        Removing = null;
        RemovingRow = null;
        _check.Clear();
        Pass = KeysPass.NotRun.Instance;
        Changed?.Invoke(this, EventArgs.Empty);
    }

    // As the page opens, and its Try again: what this PC holds, then once a pass has run, what other devices changed
    // since. A pass that fails, as offline, keeps the first read. One at a time.
    public async Task RefreshAsync()
    {
        if (Pass is KeysPass.Running)
        {
            return;
        }

        var generation = _generation;
        Pass = KeysPass.Running.Instance;
        Changed?.Invoke(this, EventArgs.Empty);
        await ReloadAsync().ConfigureAwait(true);
        try
        {
            await (await _flows().ConfigureAwait(true)).SyncKeysNowAsync().ConfigureAwait(true);
        }
        catch (Exception exception) when (KeyErrors.Of(exception) is { } error)
        {
            if (generation == _generation)
            {
                Pass = new KeysPass.Failed(error);
                Changed?.Invoke(this, EventArgs.Empty);
            }

            return;
        }

        await ReloadAsync().ConfigureAwait(true);
        if (generation == _generation)
        {
            Pass = KeysPass.Done.Instance;
            Changed?.Invoke(this, EventArgs.Empty);
        }
    }

    public async Task CheckAgainAsync()
    {
        _check.Clear();
        await RefreshAsync().ConfigureAwait(true);
        if (Pass is KeysPass.Done && State is KeyState.Locked { Cause: SyncLockCause.UpdateNeeded })
        {
            _ = _check.ShowAsync();
        }
    }

    // One read at a time; a change that lands during one reads again once it ends. A failed read keeps what was shown.
    public async Task ReloadAsync()
    {
        _reloadsAgain = true;
        if (_reloading is { } running)
        {
            await running.ConfigureAwait(true);
            return;
        }

        // A run that finished at once has already cleared itself.
        var started = RunReloadsAsync();
        if (!started.IsCompleted)
        {
            _reloading = started;
        }

        await started.ConfigureAwait(true);
    }

    // While the page is on screen, an approved PC reads the requests waiting for it.
    public async Task ReadRequestsAsync()
    {
        if (!IsApproved)
        {
            return;
        }

        var generation = _generation;
        try
        {
            var requests = await (await _flows().ConfigureAwait(true)).GetApprovalRequestsAsync().ConfigureAwait(true);
            if (generation == _generation)
            {
                Requests = requests;
                Changed?.Invoke(this, EventArgs.Empty);
            }
        }
        catch (Exception exception) when (KeyErrors.Of(exception) is not null)
        {
            // The list stays as it was until the next read.
        }
    }

    // Remove on a row in Settings > Account > Devices or the device-limit dialog. A row of an account with keys goes
    // only from a device that holds them, behind a step-up (core ADR 0051, Removals), so it goes the way this page
    // removes one. ByAccount leaves it to the account: no keys on the account, or no key state to read, where a
    // refusal then says why.
    public async Task<RowRemoval> RouteRemovalAsync(string row, string name)
    {
        ArgumentNullException.ThrowIfNull(row);
        var generation = _generation;
        RemovingRow = row;
        Changed?.Invoke(this, EventArgs.Empty);
        try
        {
            IKeyFlows flows;
            KeyState state;
            try
            {
                flows = await _flows().ConfigureAwait(true);
                state = await flows.GetKeyStateAsync().ConfigureAwait(true);
            }
            catch (Exception exception) when (KeyErrors.Of(exception) is not null)
            {
                return RowRemoval.ByAccount.Instance;
            }

            if (generation != _generation)
            {
                return new RowRemoval.Failed(KeyErrors.Changed);
            }

            switch (state)
            {
                case KeyState.NeedsApproval or KeyState.Locked:
                    return RowRemoval.NeedsKeys.Instance;
                case KeyState.Approved:
                    try
                    {
                        var held = await flows.GetRowKeyDeviceAsync(row).ConfigureAwait(true);
                        if (generation != _generation)
                        {
                            return new RowRemoval.Failed(KeyErrors.Changed);
                        }

                        // The row's name from the list the person picked it in, when the core's read named nothing.
                        return held is null
                            ? RowRemoval.NoKeysHeld.Instance
                            : new RowRemoval.KeysHeld(held with { Name = held.Name ?? name });
                    }
                    catch (Exception exception) when (KeyErrors.Of(exception) is { } error)
                    {
                        return new RowRemoval.Failed(generation == _generation ? error : KeyErrors.Changed);
                    }

                default:
                    return RowRemoval.ByAccount.Instance;
            }
        }
        finally
        {
            RemovingRow = null;
            Changed?.Invoke(this, EventArgs.Empty);
        }
    }

    // The row goes first, behind a fresh step-up (core ADR 0051, Step-up); then the recovery key and the review. A
    // device whose row is already gone goes straight to the recovery key. Null when the removal goes on to the review;
    // else why the row did not go.
    public async Task<CoreError?> RemoveRowAsync(KeyDevice device, Func<Task<bool>> confirmAgain)
    {
        ArgumentNullException.ThrowIfNull(device);
        if (device.Device is not { } row)
        {
            return null;
        }

        Removing = device.KeyDeviceId;
        try
        {
            return (await RemoveRowAsync(row, confirmAgain).ConfigureAwait(true)).Failure;
        }
        finally
        {
            Removing = null;
            Changed?.Invoke(this, EventArgs.Empty);
        }
    }

    // A row behind a fresh step-up: why it stayed, or the key device the server had it hold just before it went.
    // Only the person reopens the browser after a confirmation that timed out, so confirmAgain asks them.
    public async Task<RowRemoved> RemoveRowAsync(string row, Func<Task<bool>> confirmAgain)
    {
        ArgumentNullException.ThrowIfNull(row);
        ArgumentNullException.ThrowIfNull(confirmAgain);
        var generation = _generation;
        var removed = await RemoveRowOnceAsync(row).ConfigureAwait(true);
        while (removed.Failure is { } failure && KeyErrors.TimedOut(failure))
        {
            if (!await confirmAgain().ConfigureAwait(true))
            {
                return new RowRemoved(KeyErrors.Cancelled, null);
            }

            if (generation != _generation)
            {
                return new RowRemoved(KeyErrors.Changed, null);
            }

            removed = await RemoveRowOnceAsync(row).ConfigureAwait(true);
        }

        return removed;
    }

    private async Task<RowRemoved> RemoveRowOnceAsync(string row)
    {
        var generation = _generation;
        RemovingRow = row;
        Changed?.Invoke(this, EventArgs.Empty);
        try
        {
            var flows = await _flows().ConfigureAwait(true);
            var held = await _stepUp.RunAsync(() => flows.RemoveDeviceRowAsync(row)).ConfigureAwait(true);
            return generation == _generation ? new RowRemoved(null, held) : new RowRemoved(KeyErrors.Changed, null);
        }
        catch (Exception exception) when (KeyErrors.Of(exception) is { } error)
        {
            return new RowRemoved(generation == _generation ? error : KeyErrors.Changed, null);
        }
        finally
        {
            RemovingRow = null;
            Changed?.Invoke(this, EventArgs.Empty);
        }
    }

    // Null when the notice went; else why it stayed.
    public async Task<CoreError?> DismissAsync(AccountKeyNotice notice)
    {
        ArgumentNullException.ThrowIfNull(notice);
        var generation = _generation;
        CoreError? failure = null;
        try
        {
            await (await _flows().ConfigureAwait(true)).DismissKeyNoticeAsync(notice.Id).ConfigureAwait(true);
        }
        catch (Exception exception) when (KeyErrors.Of(exception) is { } error)
        {
            failure = error;
        }

        if (generation != _generation)
        {
            return null;
        }

        await ReloadAsync().ConfigureAwait(true);
        return failure;
    }

    private async Task RunReloadsAsync()
    {
        try
        {
            while (_reloadsAgain)
            {
                _reloadsAgain = false;
                await ReadAsync().ConfigureAwait(true);
            }
        }
        finally
        {
            _reloading = null;
        }
    }

    private async Task ReadAsync()
    {
        var generation = _generation;
        IsLoading = true;
        Changed?.Invoke(this, EventArgs.Empty);
        try
        {
            var flows = await _flows().ConfigureAwait(true);
            var state = await flows.GetKeyStateAsync().ConfigureAwait(true);
            if (generation != _generation)
            {
                return;
            }

            State = state;
            StateFailure = null;
            if (state is KeyState.Approved)
            {
                await ReadDevicesAsync(flows, generation).ConfigureAwait(true);
                await ReadRequestsAsync().ConfigureAwait(true);
            }
            else
            {
                Devices = [];
                Requests = [];
            }

            await ReadNoticesAsync(flows, generation).ConfigureAwait(true);
        }
        catch (Exception exception) when (KeyErrors.Of(exception) is { } error)
        {
            if (generation == _generation)
            {
                StateFailure = error;
            }
        }
        finally
        {
            if (generation == _generation)
            {
                IsLoading = false;
                Changed?.Invoke(this, EventArgs.Empty);
            }
        }
    }

    private async Task ReadNoticesAsync(IKeyFlows flows, int generation)
    {
        try
        {
            var notices = await flows.GetKeyNoticesAsync().ConfigureAwait(true);
            if (generation == _generation)
            {
                Notices = NoticesFor(notices);
            }
        }
        catch (Exception exception) when (KeyErrors.Of(exception) is not null)
        {
            // The core keeps its notices until the person dismisses one, so the page keeps what it showed.
        }
    }

    private async Task ReadDevicesAsync(IKeyFlows flows, int generation)
    {
        try
        {
            var devices = await flows.GetAccountDevicesAsync().ConfigureAwait(true);
            if (generation == _generation)
            {
                Devices = Ordered(devices);
                DevicesFailure = null;
            }
        }
        catch (Exception exception) when (KeyErrors.Of(exception) is { } error)
        {
            if (generation == _generation)
            {
                DevicesFailure = error;
            }
        }
    }
}

public enum AccountKeyNoticeKind
{
    RecoveryKeyReplaced,
    Conflict,
}

// An alert about the account's own keys, which no team page shows.
public sealed record AccountKeyNotice(string Id, AccountKeyNoticeKind Kind);

// Where the page's own pass stands.
public abstract record KeysPass
{
    private KeysPass()
    {
    }

    public sealed record NotRun : KeysPass
    {
        public static NotRun Instance { get; } = new();
    }

    public sealed record Running : KeysPass
    {
        public static Running Instance { get; } = new();
    }

    public sealed record Failed(CoreError Error) : KeysPass;

    public sealed record Done : KeysPass
    {
        public static Done Instance { get; } = new();
    }
}

// A row's removal: Failure when it stayed, else Held, the key device it held as it went, which the key change takes.
public sealed record RowRemoved(CoreError? Failure, KeyDevice? Held);

// How Settings > Account > Devices and the device-limit dialog remove a row of the account (core ADR 0051, Removals).
public abstract record RowRemoval
{
    private RowRemoval()
    {
    }

    // The account removes the row, as for an account with no keys.
    public sealed record ByAccount : RowRemoval
    {
        public static ByAccount Instance { get; } = new();
    }

    // A device holding the account's keys: its row behind a step-up, then the recovery key and the key change.
    public sealed record KeysHeld(KeyDevice Device) : RowRemoval;

    // A row holding none of them, such as a phone: the step-up and the row, with no key change.
    public sealed record NoKeysHeld : RowRemoval
    {
        public static NoKeysHeld Instance { get; } = new();
    }

    // The account has keys this computer does not hold, so only a device that holds them removes another.
    public sealed record NeedsKeys : RowRemoval
    {
        public static NeedsKeys Instance { get; } = new();
    }

    public sealed record Failed(CoreError Error) : RowRemoval;
}

public enum KeysSignOutAnswer
{
    TryAgain,
    SignOutAnyway,
    Cancel,
}

// Sign out's part for the keys (core ADR 0056, Sign Out): before the sign-in is revoked, this PC's key device is revoked
// and its keys erased. Offline the core erases anyway; when it could not erase, the person decides.
public static class KeysSignOut
{
    // False when the person keeps the sign-in after the keys could not be erased, or the sign-in it ran for ended,
    // which isCurrent answers before each try. Every try goes to the service the first one reached, which stays bound
    // to the sign-in it opened under, so a retry after another sign-in never erases that one's keys.
    public static async Task<bool> RunAsync(
        Func<Task<IKeyFlows>> flows,
        Func<bool> isCurrent,
        Func<CoreError, Task<KeysSignOutAnswer>> askAfterFailure)
    {
        ArgumentNullException.ThrowIfNull(flows);
        ArgumentNullException.ThrowIfNull(isCurrent);
        ArgumentNullException.ThrowIfNull(askAfterFailure);
        IKeyFlows? bound = null;
        while (isCurrent())
        {
            CoreError failure;
            try
            {
                bound ??= await flows().ConfigureAwait(true);
                if (!isCurrent())
                {
                    return false;
                }

                // The core decides whether anything is there to erase, whatever the key state reads.
                await bound.SignOutKeysAsync().ConfigureAwait(true);
                return isCurrent();
            }
            catch (Exception exception) when (KeyErrors.Of(exception) is { } error)
            {
                // No key engine runs on a service with no sign-in, so it never made a key device here to erase.
                if (error.Code is "sync.unimplemented" or "sync.signed_out")
                {
                    return isCurrent();
                }

                failure = error;
            }

            switch (await askAfterFailure(failure).ConfigureAwait(true))
            {
                case KeysSignOutAnswer.TryAgain:
                    continue;
                case KeysSignOutAnswer.SignOutAnyway:
                    return isCurrent();
                default:
                    return false;
            }
        }

        return false;
    }
}
