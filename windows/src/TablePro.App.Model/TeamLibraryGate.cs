using TablePro.Interop;

namespace TablePro.App.Model;

public enum TeamLibraryAccess
{
    Hidden,

    // The plan ended: what this computer holds can be read, and nothing changed.
    ReadOnly,
    Full,
}

public static class TeamLibraryGate
{
    // Access is the core's answer for team_library. An ended plan shows the library only while the server's last answer
    // holds, 14 days, as a plan that has it does: a person removed from the team loses it even if they stay offline.
    public static TeamLibraryAccess Of(AccountStatus status, FeatureAccess? access, DateTimeOffset now)
    {
        ArgumentNullException.ThrowIfNull(status);
        if (status is not { State: AccountState.SignedIn, SessionId: not null })
        {
            return TeamLibraryAccess.Hidden;
        }

        return access switch
        {
            FeatureAccess.Available => TeamLibraryAccess.Full,
            FeatureAccess.NotIncluded when status.Problem is not EntitlementProblem.DeviceLimitReached
                && status.EntitlementExpiresAt > now => TeamLibraryAccess.ReadOnly,
            _ => TeamLibraryAccess.Hidden,
        };
    }
}
