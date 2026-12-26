using Native = TablePro.Interop.Native;

namespace TablePro.Interop.Tests;

public sealed class TeamEncryptionMappingTests
{
    private const long Midnight = 1_798_329_600_000;

    private static readonly DateTimeOffset Day = new(2026, 12, 27, 0, 0, 0, TimeSpan.Zero);

    private static Native.TeamLibraryTeamInfo Team(Native.TeamEncryptionTag? encryption, Native.TeamAccessTag? access) =>
        new("team_1", "Data", Native.TeamRoleTag.Owner, true, [], true, encryption, access, 3, 4);

    [Fact]
    public void ATeamKeepsWhatTheCoreHasNotSaidApartFromReady()
    {
        var unsaid = Mapping.Team(Team(null, null));
        var held = Mapping.Team(Team(new Native.TeamEncryptionTag.Sealed(), Native.TeamAccessTag.NoAccountKeys));

        Assert.Null(unsaid.Encryption);
        Assert.Null(unsaid.Access);
        Assert.Equal(TeamEncryptionState.Sealed, held.Encryption?.State);
        Assert.Equal(TeamAccess.NoAccountKeys, held.Access);
        Assert.Equal((3, 4), (held.UnreadableItems, held.WaitingItems));
    }

    [Fact]
    public void EachAccessKeepsItsName() => Assert.All(
        Enum.GetValues<Native.TeamAccessTag>(),
        access => Assert.Equal(access.ToString(), Mapping.Access(access)?.ToString()));

    [Fact]
    public void TimesAreMillisecondsFromTheEpoch()
    {
        var off = Mapping.Encryption(new Native.TeamEncryptionTag.Off(Midnight));

        Assert.Equal(new TeamEncryption(TeamEncryptionState.Off, Day), off);
    }

    [Fact]
    public void AReadinessNamesItsBlockersAndThePeopleAtRisk()
    {
        var readiness = Mapping.Readiness(new Native.TeamEncryptionReadinessInfo(
            new Native.TeamEncryptionTag.Undone(),
            42,
            [
                new Native.TeamEncryptionBlockerTag.UnsentEdits(2),
                new Native.TeamEncryptionBlockerTag.TooLarge(
                    [new Native.TeamNamedItemInfo(new Native.TeamLibraryItemRef(Native.TeamLibraryKindTag.Folder, "F-1"), "Big")]),
                new Native.TeamEncryptionBlockerTag.Unknown("later"),
            ],
            [
                new Native.TeamPersonAtRiskInfo(
                    "acct_1",
                    "Ana",
                    null,
                    true,
                    [new Native.TeamRiskReasonTag.OldApp(), new Native.TeamRiskReasonTag.Unknown("later")],
                    [new Native.TeamRiskDeviceInfo("dev_1", "Studio", "macos", "0.88.0", Midnight)]),
            ],
            true));

        Assert.Equal((TeamEncryptionState.Undone, 42, true), (readiness.State, readiness.Unsealed, readiness.SoleHolder));
        Assert.Equal(new TeamEncryptionBlocker.UnsentEdits(2), readiness.Blockers[0]);
        var large = Assert.IsType<TeamEncryptionBlocker.TooLarge>(readiness.Blockers[1]);
        Assert.Equal([new TeamNamedItem(new TeamItemRef(TeamItemKind.Folder, "F-1"), "Big")], large.Items);
        Assert.Equal(new TeamEncryptionBlocker.Unknown("later"), readiness.Blockers[2]);
        var person = Assert.Single(readiness.People);
        Assert.True(person.IsSelf);
        Assert.Equal([TeamRiskReason.OldApp, TeamRiskReason.Unknown], person.Reasons);
        Assert.Equal([new TeamOldDevice("dev_1", "Studio", "macos", "0.88.0", Day)], person.Devices);
    }

    [Fact]
    public void AConversionCarriesTheCopyTheOwnerDecidesOn()
    {
        var conversion = Mapping.Conversion(new Native.TeamConversionInfo(
            new Native.TeamConversionPhaseTag.Failed("sync.network"),
            1,
            9,
            [
                new Native.TeamUndecidedItemInfo(
                    null,
                    "library_later",
                    "I-1",
                    "d1",
                    "Orders",
                    new Native.TeamConnectionShownInfo("mysql", "db", "3306", "shop", "app", "jump", "ssh jump", "SET x"),
                    null,
                    [new Native.TeamMemberShownInfo("additionalFields.token", null)],
                    true,
                    new Native.TeamUndecidedReasonTag.Refused("too_large")),
            ]));

        Assert.Equal((TeamConversionPhase.Failed, 1, 9), (conversion.Phase, conversion.Done, conversion.Total));
        Assert.Equal("sync.network", conversion.Code);
        var item = Assert.Single(conversion.Undecided);
        Assert.Null(item.Kind);
        Assert.Equal(("library_later", "I-1", "d1", "Orders"), (item.KindName, item.Id, item.Digest, item.Name));
        Assert.Equal(
            new TeamConnectionShown("mysql", "db", "3306", "shop", "app", "jump", "ssh jump", "SET x"),
            item.Connection);
        Assert.Equal([new TeamMemberShown("additionalFields.token", null)], item.Others);
        Assert.Equal((TeamUndecidedReason.Refused, "too_large"), (item.Reason, item.Code));
        Assert.True(item.DestinationChanged);
    }

    [Fact]
    public void EachReasonAnItemIsAskedAboutKeepsItsName()
    {
        Native.TeamUndecidedReasonTag[] reasons =
        [
            new Native.TeamUndecidedReasonTag.SameId(),
            new Native.TeamUndecidedReasonTag.NotApplied(),
            new Native.TeamUndecidedReasonTag.WaitingForApproval(),
            new Native.TeamUndecidedReasonTag.NewDestination(),
            new Native.TeamUndecidedReasonTag.Changed(),
            new Native.TeamUndecidedReasonTag.NotOnThisDevice(),
            new Native.TeamUndecidedReasonTag.NoLocalCopy(),
            new Native.TeamUndecidedReasonTag.Unreadable(),
            new Native.TeamUndecidedReasonTag.Refused("too_large"),
        ];

        var mapped = Mapping.Conversion(new Native.TeamConversionInfo(
            new Native.TeamConversionPhaseTag.WaitingForDecisions(),
            0,
            9,
            [
                .. reasons.Select(reason => new Native.TeamUndecidedItemInfo(
                    Native.TeamLibraryKindTag.Query, "library_query", "Q-1", "d1", null, null, null, [], false, reason)),
            ]));

        Assert.Equal(reasons.Select(reason => reason.GetType().Name), mapped.Undecided.Select(item => item.Reason.ToString()));
        Assert.Equal(Enum.GetValues<TeamUndecidedReason>().Order(), mapped.Undecided.Select(item => item.Reason).Order());
    }
}
