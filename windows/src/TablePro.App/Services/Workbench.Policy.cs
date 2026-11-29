using Microsoft.UI.Dispatching;
using TablePro.App.Model;
using TablePro.Interop;

namespace TablePro.App.Services;

// The organization's policy (docs/decisions/0035-managed-policy.md): read before the account opens, and again on the
// UI thread whenever Windows reports a change under either Policies key.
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
        Take(PolicyRegistry.Read());
        _policyWatch = PolicyRegistry.Watch(() => queue.TryEnqueue(ReadPolicyAgain));
    }

    private void ReadPolicyAgain()
    {
        var next = PolicyRegistry.Read();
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
