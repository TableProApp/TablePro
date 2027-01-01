using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class ItemHistoryTests
{
    private const string Vault = "team_shop";

    private static readonly DateTimeOffset Monday = new(2027, 1, 4, 9, 0, 0, TimeSpan.Zero);

    private static readonly TeamItemRef Query = new(TeamItemKind.Query, "q-1");

    private static readonly DatabaseEngine Postgres = new("postgres", "PostgreSQL", DataModel.Relational, 5432, []);

    private static readonly ApprovalLookup Lookup = new(
        type => type == "PostgreSQL" ? Postgres : null, key => key == "databaseUrl");

    private readonly FakeTeamCalls _calls = new()
    {
        Teams = [new TeamLibraryTeam(Vault, "Shop", TeamRole.Editor, true, [Item(Query.Kind, """{"name":"Orders"}""")])],
    };

    private string? _session = "session-1";

    private TeamLibraryModel Library(StepUpRetry? stepUp = null) =>
        new(() => Task.FromResult<ITeamCalls>(_calls), () => _session, stepUp);

    private async Task<TeamLibraryModel> OpenedAsync(ItemHistoryAccess access, StepUpRetry? stepUp = null)
    {
        _calls.HistoryAccess[Vault] = access;
        var library = Library(stepUp);
        await library.RefreshAsync();
        return library;
    }

    [Fact]
    public async Task NothingShowsUntilAServerSaidWhatTheHistoryAllows()
    {
        var unknown = await OpenedAsync(new ItemHistoryAccess.Unknown());
        var none = await OpenedAsync(new ItemHistoryAccess.Unavailable());
        var open = await OpenedAsync(new ItemHistoryAccess.Available(true, false, false));

        Assert.Null(unknown.HistoryOf(Vault));
        Assert.Null(none.HistoryOf(Vault));
        Assert.False(none.CanRestore(Vault));
        Assert.Equal(new ItemHistoryAccess.Available(true, false, false), open.HistoryOf(Vault));
        Assert.True(open.CanRestore(Vault));
    }

    [Fact]
    public async Task AFailedReadOfTheAccessLeavesTheLibraryAsItIs()
    {
        _calls.Fails["history-access"] = SyncErrors.Of("sync.server");

        var library = await OpenedAsync(new ItemHistoryAccess.Available(true, true, true));

        Assert.Single(library.Teams);
        Assert.Null(library.LoadFailure);
        Assert.Null(library.HistoryOf(Vault));
    }

    [Fact]
    public async Task AnEndedPlanRestoresNothingAndStillClears()
    {
        _calls.Statuses = [new TeamScopeStatus(Vault, null, true, false, null)];

        var library = await OpenedAsync(new ItemHistoryAccess.Available(true, true, false));

        Assert.False(library.CanRestore(Vault));
        Assert.True(library.HistoryOf(Vault)?.CanClear);
    }

    [Fact]
    public async Task TheVersionsComeWithThisComputersOwnCopy()
    {
        var library = await OpenedAsync(new ItemHistoryAccess.Available(true, true, true));
        _calls.History = new ItemHistory(null, false, [Version("""{"name":"Old"}""")]);

        var (read, failure) = await library.ReadHistoryAsync(library.Destination(Vault), Query with { Id = "Q-1" });
        var (gone, _) = await library.ReadHistoryAsync(library.Destination(Vault), Query with { Id = "q-2" });

        Assert.Null(failure);
        Assert.NotNull(read?.Local);
        Assert.Same(_calls.History, read.History);
        Assert.Null(gone?.Local);
    }

    [Fact]
    public async Task AnotherSignInReadsAndChangesNothing()
    {
        var library = await OpenedAsync(new ItemHistoryAccess.Available(true, true, true));
        var vault = library.Destination(Vault);
        _session = "session-2";

        var (read, failure) = await library.ReadHistoryAsync(vault, Query);
        var (outcome, _) = await library.RestoreVersionAsync(vault, Query, "d1");

        Assert.Null(read);
        Assert.Equal(KeyErrors.Changed.Code, failure?.Code);
        Assert.Equal(KeyErrors.Changed.Code, (await library.ClearHistoryAsync(vault, Query))?.Code);
        Assert.Same(TeamPublishOutcome.SignedOut.Instance, outcome);
        Assert.DoesNotContain(_calls.Calls, call => call.StartsWith("restore", StringComparison.Ordinal)
            || call.StartsWith("clear", StringComparison.Ordinal) || call.StartsWith("versions", StringComparison.Ordinal));
    }

    [Theory]
    [InlineData(1, 0, 0, typeof(TeamPublishOutcome.Published))]
    [InlineData(0, 0, 0, typeof(TeamPublishOutcome.Unchanged))]
    [InlineData(1, 1, 0, typeof(TeamPublishOutcome.Queued))]
    [InlineData(1, 0, 1, typeof(TeamPublishOutcome.Conflicts))]
    public async Task ARestoreReadsAsAnyEditOfTheVault(int edits, int unsent, int conflicts, Type expected)
    {
        var library = await OpenedAsync(new ItemHistoryAccess.Available(true, true, true));
        _calls.Restored = new TeamPublish(edits, conflicts, unsent, null);

        var (outcome, refused) = await library.RestoreVersionAsync(library.Destination(Vault), Query, "d1");

        Assert.IsType(expected, outcome);
        Assert.Null(refused);
        Assert.Contains($"restore {Vault} Query q-1 d1", _calls.Calls);
    }

    // The outcome of an edit words sync.changed as another sign-in, and a restore means another version.
    [Fact]
    public async Task ARefusedRestoreKeepsTheCoresOwnError()
    {
        var library = await OpenedAsync(new ItemHistoryAccess.Available(true, true, true));
        _calls.Fails["restore"] = SyncErrors.Of("sync.changed");

        var (outcome, refused) = await library.RestoreVersionAsync(library.Destination(Vault), Query, "d1");

        Assert.Equal("sync.changed", refused?.Code);
        Assert.Equal(HistoryStep.LoadAgain, ItemVersions.Next(outcome, refused));
    }

    [Fact]
    public async Task ClearingAsksForAFreshSignInWhenTheServerWantsOne()
    {
        var asked = 0;
        var library = await OpenedAsync(
            new ItemHistoryAccess.Available(true, true, true),
            new StepUpRetry(_ =>
            {
                asked++;
                return Task.CompletedTask;
            }));
        _calls.Fails["clear-history"] = SyncErrors.Of("sync.step_up_required") with { StepUp = new StepUpChallenge([], null) };

        Assert.Null(await library.ClearHistoryAsync(library.Destination(Vault), Query));
        Assert.Null(await library.ClearHistoryAsync(library.Destination(Vault), null));

        Assert.Equal(1, asked);
        Assert.Equal(
            [$"clear-history {Vault} Query q-1", $"clear-history {Vault} Query q-1", $"clear-history {Vault}"],
            _calls.Calls.Where(call => call.StartsWith("clear", StringComparison.Ordinal)));
    }

    [Theory]
    [InlineData("sync.network", HistoryStep.None)]
    [InlineData("sync.not_found", HistoryStep.AccessAgain)]
    [InlineData("sync.changed", HistoryStep.LoadAgain)]
    [InlineData("sync.team_library.needs_approval", HistoryStep.Review)]
    [InlineData("sync.team_library.in_conflict", HistoryStep.Conflict)]
    [InlineData("sync.team_library.item_gone", HistoryStep.LoadAgain)]
    [InlineData("sync.team_library.id_case_collision", HistoryStep.None)]
    [InlineData("sync.team_library.not_writable", HistoryStep.AccessAgain)]
    [InlineData("sync.team_library.not_pulled", HistoryStep.None)]
    [InlineData("sync.vault_role_required", HistoryStep.AccessAgain)]
    [InlineData("sync.interactive_sign_in_required", HistoryStep.SignIn)]
    [InlineData("sync.device_not_approved", HistoryStep.ApproveDevice)]
    public void EachRefusalLeadsToWhatSettlesIt(string code, HistoryStep expected) =>
        Assert.Equal(expected, ItemVersions.Next(code));

    [Fact]
    public void AChangedConnectionShowsOnlyWhatDiffersFromTheVaultsCopy()
    {
        const string Now = """
            {"name":"Prod","type":"PostgreSQL","host":"db.new","port":5432,"sshConfig":{"enabled":true,"host":"jump"},
             "sslConfig":{"mode":"Verify Identity"},"additionalFields":{"usePgpass":"false"}}
            """;
        const string Then = """
            {"name":"Prod","type":"PostgreSQL","host":"db.old","port":5432,"sshConfig":{"enabled":true,"host":"bastion"},
             "additionalFields":{"usePgpass":"true"},"color":"Red"}
            """;
        var version = Version(Then, TeamItemKind.Connection);
        var read = Read(Item(TeamItemKind.Connection, Now), version);

        var rows = Rows(read, version);

        Assert.Equal(
            ["/host", "/additionalFields/usePgpass", "/sshConfig/host", "/sslConfig/mode", "/color"],
            rows.Select(row => row.Id));
        Assert.Equal((new ApprovalValue.Text("db.new"), new ApprovalValue.Text("db.old")), (rows[0].From, rows[0].To));
        Assert.True(ItemVersions.CanRestore(read, version));
    }

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public void AConnectionWithNoCopyToCompareWithShowsItsWholeAddress(bool deleted)
    {
        var version = Version("""{"name":"Prod","type":"PostgreSQL","host":"db.old","port":5432}""", TeamItemKind.Connection);
        var now = Item(TeamItemKind.Connection, """{"name":"Prod","type":"PostgreSQL","host":"db.old","port":5433}""");
        var read = new ItemHistoryRead(new ItemHistory(deleted ? null : now, false, [version]), null);

        var rows = Rows(read, version);

        Assert.All(rows, row => Assert.Null(row.From));
        Assert.Equal(["/type", "/host", "/port", "/sslConfig/mode", "/name"], rows.Select(row => row.Id));
    }

    [Fact]
    public void AVersionLikeTheVaultsCopyHasNothingToRestore()
    {
        var version = Version("""{"query":"SELECT 1","name":"Orders"}""");
        var read = Read(Item(TeamItemKind.Query, """{"name":"Orders","query":"SELECT 1","keyword":null}"""), version);

        Assert.True(ItemVersions.IsCurrent(read, version));
        Assert.False(ItemVersions.CanRestore(read, version));
        Assert.Empty(Rows(read, version));
    }

    [Theory]
    [InlineData(ItemVersionState.Deleted)]
    [InlineData(ItemVersionState.Unreadable)]
    public void OnlyAReadableVersionRestores(ItemVersionState state)
    {
        var version = new ItemVersion(Monday, VaultFixture.Ana, null, false, state);

        Assert.False(ItemVersions.CanRestore(Read(null, version), version));
    }

    [Fact]
    public void AQuerysFolderAndConnectionReadByNameAndItsTextWhole()
    {
        var version = Version("""{"name":"Orders","query":"SELECT 1\nFROM a","folder_client_id":"f-1","connection_client_id":"c-9"}""");
        var read = Read(
            Item(TeamItemKind.Query, """{"name":"Orders","query":"SELECT 2","folder_client_id":"f-gone","sort_order":1}"""),
            version);

        var rows = ItemVersions.Rows(read, version.Item!, Lookup, item => item.Id == "f-1" ? "Reports" : null)
            .ToDictionary(row => row.Id, StringComparer.Ordinal);

        Assert.Equal(new ApprovalValue.Word(ApprovalWord.NotSet), rows["/folder_client_id"].From);
        Assert.Equal(new ApprovalValue.Text("Reports"), rows["/folder_client_id"].To);
        Assert.Equal(new ApprovalValue.Text("c-9"), rows["/connection_client_id"].To);
        Assert.Equal(new ApprovalValue.Code("SELECT 1\nFROM a"), rows["/query"].To);
    }

    [Fact]
    public void ADeletedQueryComesBackWithoutSayingWhereItStoodInItsFolder()
    {
        var version = Version("""{"name":"Orders","query":"SELECT 1","sort_order":3}""");

        Assert.Equal(["/name", "/query"], Rows(Read(null, version), version).Select(row => row.Id));
    }

    [Fact]
    public void TheQuestionNamesWhatTheRestoreTakesWithIt()
    {
        var version = Version("""{"name":"Orders"}""") with { AsksPassword = true };
        RecordApproval waiting = new(new SyncRecord(Vault, "library_query", "Q-1"), "Orders", false, "d", []);
        RecordApproval other = new(new SyncRecord("team_other", "library_query", "q-1"), "Orders", false, "d", []);
        var read = new ItemHistoryRead(new ItemHistory(null, true, [version]), null);

        Assert.Equal(
            [RestoreNote.AsksPassword, RestoreNote.UnsentEditGivesWay, RestoreNote.AnswersReview],
            ItemVersions.Notes(read, version, Vault, [other, waiting]));
        Assert.Empty(ItemVersions.Notes(Read(null, version), version with { AsksPassword = false }, Vault, [other]));
    }

    [Theory]
    [InlineData("""{"name":" Orders "}""", "Orders")]
    [InlineData("""{"name":""}""", null)]
    [InlineData("not json", null)]
    public void ADeletedItemIsCalledByItsLastName(string fields, string? expected) =>
        Assert.Equal(expected, ItemVersions.Name(Item(TeamItemKind.Query, fields)));

    private static IReadOnlyList<ApprovalRow> Rows(ItemHistoryRead read, ItemVersion version) =>
        ItemVersions.Rows(read, version.Item!, Lookup, _ => null);

    private static TeamItem Item(TeamItemKind kind, string fields) => new(kind, "q-1", fields, null, null);

    private static ItemVersion Version(string fields, TeamItemKind kind = TeamItemKind.Query) =>
        new(Monday, VaultFixture.Ana, "Ana's laptop", false, ItemVersionState.Readable, Item(kind, fields), "d1");

    private static ItemHistoryRead Read(TeamItem? current, ItemVersion version) =>
        new(new ItemHistory(current, false, [version]), current);
}
