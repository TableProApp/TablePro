using TablePro.App.Model;
using TablePro.App.Model.Tests;
using TablePro.Interop;

namespace TablePro.App.Services;

// Throwaway: made-up teams for pictures of the encryption screens. Never merge.
internal static class Shots
{
    private const string TeamId = "team_00000000-0000-7000-8000-000000000001";

    private static readonly DateTimeOffset Seen = new(2026, 12, 20, 9, 0, 0, TimeSpan.Zero);

    public static string? Scene { get; } = Environment.GetEnvironmentVariable("TABLEPRO_SHOT_SCENE");

    public static AccountStatus Status(AccountStatus status) => Scene is null
        ? status
        : new AccountStatus(
            AccountState.SignedIn,
            "00000000-0000-7000-8000-0000000000aa",
            "olive@example.com",
            "Olive Owner",
            [],
            [],
            null,
            null,
            true)
        { SessionId = "shot", HasPaid = true };

    public static ISyncEngine Engine(string scene)
    {
        var engine = new FakeSyncEngine();
        var calls = engine.TeamCalls;
        var member = scene.StartsWith("member", StringComparison.Ordinal);
        var waits = scene == "member-waiting";
        TeamItem[] items = scene == "member-confirm" ? [] :
        [
            new(TeamItemKind.Folder, "F-1", """{"name":"Reports","sort_order":0}""", "Olive Owner", Seen),
            new(TeamItemKind.Query, "Q-1", """{"name":"Top customers","query":"SELECT name FROM customers","sort_order":1}""", "Olive Owner", Seen),
            new(TeamItemKind.Query, "Q-2", """{"name":"Orders by day","query":"SELECT day, count(*) FROM orders GROUP BY day","sort_order":2}""", "Ed Editor", Seen),
        ];
        calls.Teams =
        [
            new TeamLibraryTeam(
                TeamId,
                "Acme",
                member ? TeamRole.Member : TeamRole.Owner,
                !member,
                items,
                true,
                new TeamEncryption(scene switch
                {
                    "blocked" or "people" => TeamEncryptionState.Off,
                    "sealed" => TeamEncryptionState.Sealed,
                    _ => TeamEncryptionState.Sealing,
                }),
                scene == "member-confirm" ? TeamAccess.WaitingForConfirmation : TeamAccess.Ready,
                0,
                waits ? 3 : 0),
        ];
        calls.Keys = new TeamKeys(
            TeamId,
            "Acme",
            1,
            TeamKeyState.Ok,
            null,
            false,
            scene != "member-confirm",
            [
                new MemberKeys("acct-1", "Olive Owner", "olive@example.com", !member, TeamRole.Owner, MemberKeyStatus.Holder),
                new MemberKeys("acct-2", "Ed Editor", "ed@example.com", false, TeamRole.Editor, MemberKeyStatus.Holder),
                new MemberKeys(
                    "acct-3",
                    "Mia Member",
                    "mia@example.com",
                    member,
                    TeamRole.Member,
                    scene == "member-confirm" ? MemberKeyStatus.AwaitingConfirmation : MemberKeyStatus.Holder),
            ],
            []);
        calls.Readiness = scene == "people" ? People() : Blocked();
        calls.Conversion = scene switch
        {
            "decide" => new TeamConversion(TeamConversionPhase.WaitingForDecisions, 36, 46, Asks()),
            "running" => new TeamConversion(TeamConversionPhase.Converting, 12, 46, []),
            "paused" => new TeamConversion(TeamConversionPhase.Paused, 12, 46, []),
            "failed" => new TeamConversion(TeamConversionPhase.Failed, 12, 46, [], TeamProblems.RotationDue),
            "stalled" => new TeamConversion(TeamConversionPhase.Failed, 12, 46, [], TeamProblems.ConversionStalled),
            _ => null,
        };
        return engine;
    }

    private static TeamEncryptionReadiness Blocked() => new(
        TeamEncryptionState.Off,
        46,
        [
            new TeamEncryptionBlocker.RotationDue(),
            new TeamEncryptionBlocker.StoppedDevice(),
            new TeamEncryptionBlocker.UnsentEdits(2),
            new TeamEncryptionBlocker.OpenConflicts(1),
            new TeamEncryptionBlocker.TooLarge(
                [new TeamNamedItem(new TeamItemRef(TeamItemKind.Query, "Q-9"), "Yearly revenue")]),
        ],
        [],
        false);

    private static TeamEncryptionReadiness People() => new(
        TeamEncryptionState.Off,
        46,
        [],
        [
            new TeamPersonAtRisk(
                "acct-1",
                "Olive Owner",
                "olive@example.com",
                true,
                [TeamRiskReason.OldApp],
                [new TeamOldDevice("D-1", "Studio", "windows", "0.1.0", Seen)]),
            new TeamPersonAtRisk(
                "acct-2",
                "Ed Editor",
                "ed@example.com",
                false,
                [TeamRiskReason.NotConfirmed, TeamRiskReason.OldApp],
                [
                    new TeamOldDevice("D-2", "Laptop", "macos", "0.88.0", Seen),
                    new TeamOldDevice("D-3", "Desk", "linux", null, null),
                ]),
            new TeamPersonAtRisk("acct-3", "Mia Member", "mia@example.com", false, [TeamRiskReason.NoKeys], []),
            new TeamPersonAtRisk("acct-4", null, "kim@example.com", false, [TeamRiskReason.LicenseKey], []),
        ],
        true);

    private static TeamUndecidedItem[] Asks()
    {
        TeamConnectionShown Goes(string host) => new("postgres", host, "5432", "shop", "app");
        TeamUndecidedItem Connection(
            string id,
            string name,
            TeamUndecidedReason reason,
            string host,
            bool moved = false,
            string? startup = null) => new(
            TeamItemKind.Connection,
            "library_connection",
            id,
            "d-" + id,
            name,
            Goes(host) with { StartupCommands = startup },
            null,
            [new TeamMemberShown("color", "blue"), new TeamMemberShown("safeModeLevel", "2")],
            reason,
            null,
            moved);
        TeamUndecidedItem Query(string id, string name, TeamUndecidedReason reason, string? code = null) => new(
            TeamItemKind.Query, "library_query", id, "d-" + id, name, null, "SELECT id, total\nFROM orders\nWHERE total > 100", [], reason, code);
        return
        [
            Connection("c-1", "Shop staging", TeamUndecidedReason.SameId, "staging.example.com"),
            Query("Q-1", "Large orders", TeamUndecidedReason.Refused, "quota_exceeded"),
            Query("Q-2", "Every order", TeamUndecidedReason.Refused, "too_large"),
            Query("Q-3", "Old report", TeamUndecidedReason.Refused, "secret_key"),
            Query("Q-4", "New report", TeamUndecidedReason.Refused, "later"),
            new TeamUndecidedItem(
                TeamItemKind.Query, "library_query", "Q-5", "d-Q-5", null, null, null, [], TeamUndecidedReason.Unreadable),
            Connection("C-2", "Shop archive", TeamUndecidedReason.NotApplied, "archive.example.net", moved: true),
            Connection("C-3", "Shop reports", TeamUndecidedReason.WaitingForApproval, "reports.example.com"),
            Connection("C-4", "Shop production", TeamUndecidedReason.NewDestination, "db.example.net", moved: true),
            Connection("C-5", "Shop test", TeamUndecidedReason.Changed, "test.example.com", startup: "SET ROLE reader;"),
            Query("Q-6", "Refunds", TeamUndecidedReason.NotOnThisDevice),
            Query("Q-7", "Stock", TeamUndecidedReason.NoLocalCopy),
            new TeamUndecidedItem(
                null,
                "library_board",
                "B-1",
                "d-B-1",
                "Sales board",
                null,
                null,
                [new TeamMemberShown("layout", "grid"), new TeamMemberShown("shareToken", null)],
                TeamUndecidedReason.NotOnThisDevice),
        ];
    }
}
