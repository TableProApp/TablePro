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
    // Access is the core's answer for team_library, and answerStandsUntil how long the server's last answer stands. Past
    // it nothing shows, whatever the plan: a person removed from the team loses the library even if they stay offline.
    // Null says only that no answer stands, never that the plan ended.
    public static TeamLibraryAccess Of(
        AccountStatus status,
        FeatureAccess? access,
        DateTimeOffset? answerStandsUntil,
        DateTimeOffset now)
    {
        ArgumentNullException.ThrowIfNull(status);
        if (status is not { State: AccountState.SignedIn, SessionId: not null })
        {
            return TeamLibraryAccess.Hidden;
        }

        return access switch
        {
            FeatureAccess.Available => TeamLibraryAccess.Full,
            null or FeatureAccess.SignedOut or FeatureAccess.DeviceLimitReached => TeamLibraryAccess.Hidden,
            _ when status.Problem is EntitlementProblem.DeviceLimitReached => TeamLibraryAccess.Hidden,
            _ => answerStandsUntil > now ? TeamLibraryAccess.ReadOnly : TeamLibraryAccess.Hidden,
        };
    }
}
