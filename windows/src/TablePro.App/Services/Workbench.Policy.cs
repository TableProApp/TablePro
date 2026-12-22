using Microsoft.UI.Dispatching;
using TablePro.App.Model;
using TablePro.Graphics;
using TablePro.Interop;

namespace TablePro.App.Services;

// Read before the account opens and again after a change settles (docs/decisions/0035-managed-policy.md).
internal sealed partial class Workbench
{
    private PolicyRegistry? _policyWatch;

    // Raised on the UI thread after the values changed.
    public event EventHandler? PolicyChanged;

    public ManagedPolicy Policy { get; private set; } = ManagedPolicy.None;

    // The providers the values leave this computer, worked out by the core.
    public PersonalSyncChoices SyncChoices { get; private set; } = PersonalSyncChoices.Unrestricted;

    public void StartPolicy(DispatcherQueue queue)
    {
        ArgumentNullException.ThrowIfNull(queue);
        // Watched before the first read, so a change in between reads again after it.
        _policyWatch = PolicyRegistry.Watch(next => queue.TryEnqueueUi(() => FollowPolicy(next)));
        Take(PolicyRegistry.Read());
    }

    private void FollowPolicy(ManagedPolicy next)
    {
        if (next == Policy)
        {
            return;
        }

        Take(next);
        _opened?.ApplyPolicy(next);
        if (_sync is { } sync)
        {
            _ = sync.FollowPolicyAsync();
        }

        PolicyChanged?.Invoke(this, EventArgs.Empty);
    }

    private void Take(ManagedPolicy policy)
    {
        Policy = policy;
        SyncChoices = policy.SyncChoices();
        Updates.Manage(policy.AllowsUpdateChecks);
    }

    private void StopPolicy() => _policyWatch?.Dispose();
}
