using TablePro.Interop;

namespace TablePro.App.Model;

// Where a request reaches the person, so the notices' rules run in tests without Windows.
public interface IApprovalRequestSurfaces
{
    // A TablePro window is in front.
    bool IsInFront { get; }

    // Settings > Sync > End-to-end encryption is the page in front, which lists the request itself.
    bool ShowsRequests { get; }

    // Settings > Notifications has them on and Windows lets the app show them.
    bool NotificationsOn { get; }

    // False when Windows showed nothing.
    bool Notify(ApprovalRequest request);

    // False while the bar shows another request; the app reads again once that one is answered.
    bool Prompt(ApprovalRequest request);

    void Withdraw(string request);

    // The requests whose notifications an earlier run left in the notification center.
    Task<IReadOnlyList<string>> GetShownAsync();
}

// Another device asking for this account's keys, told once on an approved computer (core ADR 0109). The core raises a
// key change after a pass that moved the requests, so nothing here polls. Everything runs on the UI thread.
public sealed class ApprovalRequestNotices
{
    private readonly Func<Task<IKeyFlows>> _flows;
    private readonly IApprovalRequestSurfaces _surfaces;
    private readonly Func<DateTimeOffset> _now;
    private readonly HashSet<string> _told = [];
    private readonly HashSet<string> _shown = [];
    private Dictionary<string, ApprovalRequest> _open = [];
    private bool _seeded;
    private Task? _reading;
    private bool _readsAgain;
    // Bumped when the account signs in or out, so a read still out for the old one tells nothing.
    private int _generation;

    public ApprovalRequestNotices(
        Func<Task<IKeyFlows>> flows, IApprovalRequestSurfaces surfaces, Func<DateTimeOffset> now)
    {
        ArgumentNullException.ThrowIfNull(flows);
        ArgumentNullException.ThrowIfNull(surfaces);
        ArgumentNullException.ThrowIfNull(now);
        _flows = flows;
        _surfaces = surfaces;
        _now = now;
    }

    // Raised after each read, so the app reads again at the next expiry.
    public event EventHandler? Changed;

    public IReadOnlyCollection<ApprovalRequest> Open => _open.Values;

    public DateTimeOffset? NextExpiry => _open.Count == 0 ? null : _open.Values.Min(request => request.ExpiresAt);

    // One read at a time; a change that lands during one reads again once it ends. A failed read keeps what was told.
    public async Task ReadAsync()
    {
        _readsAgain = true;
        if (_reading is { } running)
        {
            await running.ConfigureAwait(true);
            return;
        }

        var started = RunReadsAsync();
        if (!started.IsCompleted)
        {
            _reading = started;
        }

        await started.ConfigureAwait(true);
    }

    // Another account's requests are never told under this one.
    public void ForgetAccount()
    {
        _generation++;
        foreach (var request in _open.Keys.Union(_shown).ToList())
        {
            Withdraw(request);
        }

        _open = [];
        _told.Clear();
        Changed?.Invoke(this, EventArgs.Empty);
    }

    // At the earliest expiry the request goes, whatever a read then says.
    public void ExpireDue()
    {
        var now = _now();
        foreach (var request in _open.Values.Where(request => request.ExpiresAt <= now).ToList())
        {
            _open.Remove(request.Request);
            _told.Remove(request.Request);
            Withdraw(request.Request);
        }

        Changed?.Invoke(this, EventArgs.Empty);
    }

    private async Task RunReadsAsync()
    {
        try
        {
            while (_readsAgain)
            {
                _readsAgain = false;
                await ReadOnceAsync().ConfigureAwait(true);
            }
        }
        finally
        {
            _reading = null;
        }
    }

    private async Task ReadOnceAsync()
    {
        if (!_seeded)
        {
            _seeded = true;
            var shown = await _surfaces.GetShownAsync().ConfigureAwait(true);
            _shown.UnionWith(shown);
            _told.UnionWith(shown);
        }

        var generation = _generation;
        IReadOnlyList<ApprovalRequest> listed;
        try
        {
            var flows = await _flows().ConfigureAwait(true);
            // Only an approved computer approves, so one waiting for its own approval lists nothing.
            listed = await flows.GetKeyStateAsync().ConfigureAwait(true) is KeyState.Approved
                ? await flows.GetApprovalRequestsAsync().ConfigureAwait(true)
                : [];
        }
        catch (Exception exception) when (KeyErrors.Of(exception) is not null)
        {
            return;
        }

        if (generation != _generation)
        {
            return;
        }

        var now = _now();
        var current = listed.Where(request => request.ExpiresAt > now).ToList();
        var ids = current.Select(request => request.Request).ToHashSet();
        foreach (var gone in _open.Keys.Union(_shown).Where(request => !ids.Contains(request)).ToList())
        {
            Withdraw(gone);
        }

        _open = current.DistinctBy(request => request.Request).ToDictionary(request => request.Request);
        _told.IntersectWith(ids);
        foreach (var request in current.OrderByDescending(request => request.RequestedAt))
        {
            Announce(request);
        }

        Changed?.Invoke(this, EventArgs.Empty);
    }

    // With notifications off and TablePro away, a request waits for the bar until TablePro comes to the front.
    private void Announce(ApprovalRequest request)
    {
        if (_told.Contains(request.Request))
        {
            return;
        }

        if (_surfaces.ShowsRequests)
        {
            _told.Add(request.Request);
        }
        else if (_surfaces.IsInFront)
        {
            if (_surfaces.Prompt(request))
            {
                _told.Add(request.Request);
            }
        }
        else if (_surfaces.NotificationsOn && _surfaces.Notify(request))
        {
            _told.Add(request.Request);
            _shown.Add(request.Request);
        }
    }

    private void Withdraw(string request)
    {
        _shown.Remove(request);
        _surfaces.Withdraw(request);
    }
}
