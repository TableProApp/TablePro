using System.Reflection;
using System.Text.RegularExpressions;
using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed partial class ItemHistoryTests
{
    private const string Vault = "team_shop";

    private static readonly DateTimeOffset Monday = new(2027, 1, 4, 9, 0, 0, TimeSpan.Zero);

    private static readonly TeamItemRef Query = new(TeamItemKind.Query, "q-1");

    private static readonly DatabaseEngine Postgres = new("postgres", "PostgreSQL", DataModel.Relational, 5432, [])
    {
        SupportedTlsModes = [TlsMode.Disable, TlsMode.Require, TlsMode.VerifyFull],
    };

    private static readonly ApprovalLookup Lookup = new(
        type => type == "PostgreSQL" ? Postgres : null, key => key == "databaseUrl", (_, _) => true)
    {
        Server = TeamServers.Open,
    };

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
    public async Task ADeletedItemCanComeBackOnlyFromAnEncryptedVaultThatTookAllOfIt()
    {
        var access = new ItemHistoryAccess.Available(true, false, false);
        var q2 = Query with { Id = "q-2" };
        async Task<bool> ReadAsync(ItemHistoryAccess history, TeamEncryptionState? state, params (string, TeamItemRef)[] items)
        {
            _calls.Teams = [_calls.Teams[0] with { Encryption = state is { } known ? new TeamEncryption(known) : null }];
            return (await OpenedAsync(history)).CanRestoreDeleted(items);
        }

        Assert.True(await ReadAsync(access, TeamEncryptionState.Sealed, (Vault, Query), (Vault, q2)));
        Assert.False(await ReadAsync(access, TeamEncryptionState.Sealed, (Vault, Query), ("other", Query)));
        Assert.False(await ReadAsync(new ItemHistoryAccess.Unavailable(), TeamEncryptionState.Sealed, (Vault, Query)));
        foreach (var state in new TeamEncryptionState?[] { null, TeamEncryptionState.Off, TeamEncryptionState.Sealing })
        {
            Assert.False(await ReadAsync(access, state, (Vault, Query)));
        }

        _calls.Teams = [_calls.Teams[0] with { Encryption = new TeamEncryption(TeamEncryptionState.Sealed), WaitingItems = 1 }];
        Assert.False((await OpenedAsync(access)).CanRestoreDeleted([(Vault, Query)]));

        _calls.Teams = [_calls.Teams[0] with { WaitingItems = 0 }];
        var stale = await OpenedAsync(access);
        _calls.Fails["unsent"] = SyncErrors.Of("sync.state_io");
        await stale.RefreshAsync();
        Assert.False(stale.CanRestoreDeleted([(Vault, Query)]));
        _calls.Fails.Clear();

        _calls.Unsent.Add(new UnsentTeamEdit(Vault, Query with { Id = "Q-1" }, "Orders", false, UnsentTeamEditState.Refused,
            "sync.team_library.too_large"));
        Assert.False(await ReadAsync(access, TeamEncryptionState.Sealed, (Vault, Query)));
        Assert.False(await ReadAsync(access, TeamEncryptionState.Sealed, (Vault, q2), (Vault, Query)));
        Assert.True(await ReadAsync(access, TeamEncryptionState.Sealed, (Vault, q2)));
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
        _calls.Teams = [_calls.Teams[0] with { Encryption = new TeamEncryption(TeamEncryptionState.Sealed) }];

        var library = await OpenedAsync(new ItemHistoryAccess.Available(true, true, false));

        Assert.False(library.CanRestore(Vault));
        Assert.False(library.CanRestoreDeleted([(Vault, Query)]));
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
        var (outcome, _) = await library.RestoreVersionAsync(vault, Query, Shown, "d1");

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

        var (outcome, refused) = await library.RestoreVersionAsync(library.Destination(Vault), Query, Shown, "d1");

        Assert.IsType(expected, outcome);
        Assert.Null(refused);
        Assert.Contains($"restore {Vault} Query q-1 d1 over nothing", _calls.Calls);
    }

    // The outcome of an edit words sync.changed as another sign-in, and a restore means another version.
    [Fact]
    public async Task ARefusedRestoreKeepsTheCoresOwnError()
    {
        var library = await OpenedAsync(new ItemHistoryAccess.Available(true, true, true));
        _calls.Fails["restore"] = SyncErrors.Of("sync.changed");

        var (outcome, refused) = await library.RestoreVersionAsync(library.Destination(Vault), Query, Shown, "d1");

        Assert.Equal("sync.changed", refused?.Code);
        Assert.Equal(HistoryStep.LoadAgain, ItemVersions.Next(outcome, refused));
    }

    [Fact]
    public async Task TheVersionsAreReadAfterASync()
    {
        var library = await OpenedAsync(new ItemHistoryAccess.Available(true, true, true));

        await library.ReadHistoryAsync(library.Destination(Vault), Query);

        var calls = _calls.Calls.ToList();
        Assert.InRange(calls.IndexOf("sync now"), 0, calls.IndexOf($"versions {Vault} Query q-1") - 1);
    }

    [Fact]
    public async Task WithoutTheServerNoVersionShowsAndNoneIsRestored()
    {
        var library = await OpenedAsync(new ItemHistoryAccess.Available(true, true, true));
        void Offline() => _calls.Fails["sync"] = _calls.Fails["versions"] = SyncErrors.Of("sync.network");

        Offline();
        var (read, failure) = await library.ReadHistoryAsync(library.Destination(Vault), Query);
        Offline();
        var (_, refused) = await library.RestoreVersionAsync(library.Destination(Vault), Query, Shown, "d1");

        Assert.Null(read);
        Assert.Equal("sync.network", failure?.Code);
        Assert.Equal("sync.network", refused?.Code);
        Assert.DoesNotContain(_calls.Calls, call => call.StartsWith("restore", StringComparison.Ordinal));
    }

    // A pass answers the first failure of any scope, which may be none of this vault's.
    [Fact]
    public async Task AFailedSyncStillShowsTheVersionsAndRestores()
    {
        var library = await OpenedAsync(new ItemHistoryAccess.Available(true, true, true));
        var version = Version("""{"name":"Orders"}""");
        _calls.History = new ItemHistory(version.Item, false, [version]);

        _calls.Fails["sync"] = SyncErrors.Of("sync.server");
        var (read, failure) = await library.ReadHistoryAsync(library.Destination(Vault), Query);

        Assert.Null(failure);
        Assert.NotNull(read);
        Assert.True(read.MayBeOld);
        Assert.False(ItemVersions.IsCurrent(read, version));
        Assert.True(ItemVersions.CanRestore(read, version));
        Assert.True(ItemVersions.IsCurrent(read with { MayBeOld = false }, version));

        _calls.Fails["sync"] = SyncErrors.Of("sync.server");
        var (_, refused) = await library.RestoreVersionAsync(library.Destination(Vault), Query, read, "d1");

        Assert.Null(refused);
        Assert.Contains($"restore {Vault} Query q-1 d1 over nothing", _calls.Calls);
    }

    // A colleague can write between the read and the restore, and only the core sees that.
    [Fact]
    public async Task ARestoreNamesTheCopyThePersonSaw()
    {
        var library = await OpenedAsync(new ItemHistoryAccess.Available(true, true, true));
        var now = Item(TeamItemKind.Query, """{"name":"Orders"}""");
        var version = Version("""{"name":"Old"}""");
        var shown = new ItemHistoryRead(new ItemHistory(now, false, [version], "c1"), null);
        _calls.History = shown.History with { CurrentDigest = "c2" };
        _calls.Fails["restore"] = SyncErrors.Of("sync.changed");

        var (outcome, refused) = await library.RestoreVersionAsync(library.Destination(Vault), Query, shown, "d1");

        Assert.Contains($"restore {Vault} Query q-1 d1 over c1", _calls.Calls);
        Assert.Equal(HistoryStep.LoadAgain, ItemVersions.Next(outcome, refused));
    }

    [Theory]
    [InlineData("d2", 1, 2)]
    [InlineData("d1", 1, 1)]
    [InlineData("gone", 1, 1)]
    [InlineData(null, 9, 2)]
    public void TheListReadAgainKeepsTheVersionThePersonLookedAt(string? digest, int before, int expected)
    {
        ItemVersion Of(string each) => Version("""{"name":"Orders"}""") with { Digest = each };
        var history = new ItemHistory(null, false, [Of("d0"), Of("d1"), Of("d2")]);

        Assert.Equal(expected, ItemVersions.Place(history, digest, before));
        Assert.Equal(0, ItemVersions.Place(new ItemHistory(null, false, []), digest, before));
    }

    [Theory]
    [InlineData("""{"name":"Orders","query":"SELECT 1"}""", """{"name":"Orders","query":"SELECT 2"}""")]
    [InlineData("""{"name":"Orders"}""", null)]
    [InlineData(null, """{"name":"Orders"}""")]
    public async Task ACopyThatChangedDuringTheQuestionIsLookedAtAgain(string? shown, string? now)
    {
        ItemHistory With(string? fields) => new(fields is null ? null : Item(TeamItemKind.Query, fields), false, []);
        var library = await OpenedAsync(new ItemHistoryAccess.Available(true, true, true));
        _calls.History = With(now);

        var (outcome, refused) = await library.RestoreVersionAsync(
            library.Destination(Vault), Query, new ItemHistoryRead(With(shown), null), "d1");

        Assert.Equal("sync.changed", refused?.Code);
        Assert.Equal(HistoryStep.LoadAgain, ItemVersions.Next(outcome, refused));
        Assert.DoesNotContain(_calls.Calls, call => call.StartsWith("restore", StringComparison.Ordinal));
    }

    [Fact]
    public void AQuestionThatWouldLoseMoreNowIsAskedAgain()
    {
        var version = Version("""{"name":"Orders"}""");
        ItemHistoryRead With(bool unsent, bool asks) =>
            new(new ItemHistory(null, unsent, [version with { AsksPassword = asks }]), null);

        Assert.True(ItemVersions.Moved(With(false, false), With(true, false), "d1"));
        Assert.True(ItemVersions.Moved(With(false, false), With(false, true), "d1"));
        Assert.False(ItemVersions.Moved(With(true, true), With(false, false), "d1"));
    }

    [Theory]
    [InlineData("plan", "sync.license_expired")]
    [InlineData("role", "sync.vault_role_required")]
    [InlineData("history", "sync.not_found")]
    [InlineData("vault", "sync.not_found")]
    public async Task WhatEndedDuringTheQuestionRestoresNothing(string ended, string code)
    {
        var library = await OpenedAsync(new ItemHistoryAccess.Available(true, true, true));
        var vault = library.Destination(Vault);
        switch (ended)
        {
            case "plan":
                _calls.Statuses = [new TeamScopeStatus(Vault, null, true, false, null)];
                break;
            case "role":
                _calls.HistoryAccess[Vault] = new ItemHistoryAccess.Available(false, false, false);
                break;
            case "history":
                _calls.HistoryAccess[Vault] = new ItemHistoryAccess.Unavailable();
                break;
            default:
                _calls.Teams = [];
                break;
        }

        var (_, refused) = await library.RestoreVersionAsync(vault, Query, Shown, "d1");

        Assert.Equal(code, refused?.Code);
        Assert.DoesNotContain(_calls.Calls, call => call.StartsWith("restore", StringComparison.Ordinal));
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

    [Fact]
    public void TheRestoreQuestionShowsAllTheVersionSetsWhateverChanges()
    {
        const string Now = """
            {"name":"Prod","type":"PostgreSQL","host":"db.one","port":5432,"username":"app","database":"shop",
             "color":"Red","sshConfig":{"enabled":true,"host":"bastion"},"additionalFields":{"databaseUrl":"postgres://db.one/shop"},
             "sslConfig":{"mode":"Required"},"safeModeLevel":"silent",
             "aiPolicy":"alwaysAllow","newerField":"x","iconName":"bolt","queryTimeoutSeconds":30,
             "connectTimeoutSeconds":5}
            """;
        var version = Version(Now.Replace("silent", "readOnly", StringComparison.Ordinal), TeamItemKind.Connection);
        var read = Read(Item(TeamItemKind.Connection, Now), version);

        var rows = ItemVersions.Rows(read, version.Item!, Lookup, _ => null, everyField: true);

        Assert.Equal(["/safeModeLevel"], Rows(read, version).Select(row => row.Id));
        Assert.Equal(
            [
                "/type", "/host", "/port", "/database", "/username", "/additionalFields/databaseUrl",
                "/sshConfig/enabled", "/sshConfig/host", "/sslConfig/mode", "/safeModeLevel",
                "/aiPolicy", "/newerField",
            ],
            rows.Select(row => row.Id));
        Assert.Equal(["/safeModeLevel"], rows.Where(row => row.From is not null).Select(row => row.Id));
        Assert.Equal(new ApprovalValue.Text("db.one"), rows[1].To);
    }

    [Theory]
    [InlineData("""{"type":"PostgreSQL","color":"Blue"}""", false)]
    [InlineData("""{"type":"PostgreSQL","color":"Blue","host":" "}""", false)]
    [InlineData("""{"type":"PostgreSQL","host":""}""", true)]
    public void TheRestoreQuestionSaysThatABlankHostIsLocalhost(string then, bool changes)
    {
        var now = changes
            ? """{"type":"PostgreSQL","host":"db.one"}"""
            : then.Replace("Blue", "Red", StringComparison.Ordinal);
        var version = Version(then, TeamItemKind.Connection);

        var rows = ItemVersions.Rows(
            Read(Item(TeamItemKind.Connection, now), version), version.Item!, Lookup, _ => null, everyField: true);

        var host = Assert.Single(rows, row => row.Id == "/host");
        Assert.Equal(new ApprovalValue.Word(ApprovalWord.Localhost), host.To);
        Assert.Equal(changes ? new ApprovalValue.Text("db.one") : null, host.From);
    }

    [Theory]
    [InlineData("""{"enabled":true,"host":"bastion"}""", ApprovalWord.On)]
    [InlineData("""{"enabled":false}""", null)]
    public void TheRestoreQuestionSaysWhenNoTunnelIsLeft(string ssh, ApprovalWord? was)
    {
        var rows = Question(
            $$"""{"type":"PostgreSQL","host":"db","sshConfig":{{ssh}}}""", """{"type":"PostgreSQL","host":"db"}""");

        var tunnel = Assert.Single(rows, row => row.Id == "/sshConfig/enabled");
        Assert.Equal(new ApprovalValue.Word(ApprovalWord.Off), tunnel.To);
        Assert.Equal(was is { } word ? new ApprovalValue.Word(word) : null, tunnel.From);
    }

    [Fact]
    public void AVersionWithATunnelPresetIsNotWithoutATunnel()
    {
        const string Preset = """{"type":"PostgreSQL","host":"db","tunnelCommand":{"method":"kubectl"}}""";

        Assert.DoesNotContain(Question(Preset, Preset), row => row.Id == "/sshConfig/enabled");
    }

    [Theory]
    [InlineData("""{"type":"PostgreSQL"}""", """{"type":"PostgreSQL"}""", null)]
    [InlineData("""{"type":"PostgreSQL","safeModeLevel":"silent"}""", """{"type":"PostgreSQL"}""", null)]
    [InlineData(
        """{"type":"PostgreSQL","safeModeLevel":"readOnly"}""", """{"type":"PostgreSQL"}""", ApprovalWord.SafeModeReadOnly)]
    public void TheRestoreQuestionSaysThatNoSafeModeIsOff(string now, string then, ApprovalWord? was)
    {
        var mode = Assert.Single(Question(now, then), row => row.Id == "/safeModeLevel");

        Assert.Equal(new ApprovalValue.Word(ApprovalWord.SafeModeOff), mode.To);
        Assert.Equal(was is { } word ? new ApprovalValue.Word(word) : null, mode.From);
    }

    // No mode is off, and settings without one are checked in full.
    [Theory]
    [InlineData(null, """{"mode":"Disabled"}""", null, ApprovalWord.TlsDisable)]
    [InlineData("""{"mode":"Verify Identity"}""", """{"caCertificatePath":"/ca"}""", null, ApprovalWord.TlsVerifyFull)]
    [InlineData(
        """{"caCertificatePath":"/ca"}""", """{"mode":"Disabled"}""", ApprovalWord.TlsVerifyFull, ApprovalWord.TlsDisable)]
    [InlineData(null, """{"caCertificatePath":"/ca"}""", ApprovalWord.TlsDisable, ApprovalWord.TlsVerifyFull)]
    [InlineData(
        """{"mode":"Required"}""", """{"caCertificatePath":"/ca"}""", ApprovalWord.TlsRequire, ApprovalWord.TlsVerifyFull)]
    public void AnEncryptionRowComparesWhatEachCopyOpensWith(
        string? now, string then, ApprovalWord? was, ApprovalWord expected)
    {
        static string Copy(string? tls) => $$"""{"type":"PostgreSQL","host":"db","sslConfig":{{tls ?? "null"}}}""";
        var version = Version(Copy(then), TeamItemKind.Connection);

        foreach (var rows in new[]
        {
            Question(Copy(now), Copy(then)), Rows(Read(Item(TeamItemKind.Connection, Copy(now)), version), version),
        })
        {
            var mode = rows.SingleOrDefault(row => row.Id == "/sslConfig/mode");
            Assert.Equal(new ApprovalValue.Word(expected), mode?.To);
            Assert.Equal(was is { } word ? new ApprovalValue.Word(word) : null, mode?.From);
            Assert.False(mode?.ChangedOutOfSight);
        }
    }

    [Theory]
    [InlineData(
        "sslConfig", """{"mode":"Verify Identity"}""", "/sslConfig/mode", ApprovalWord.TlsVerifyFull, ApprovalWord.TlsDisable)]
    [InlineData("sshConfig", """{"enabled":true}""", "/sshConfig/enabled", ApprovalWord.On, ApprovalWord.Off)]
    [InlineData(
        "tunnelCommand",
        """{"method":"kubectl"}""",
        "/tunnelCommand/method",
        ApprovalWord.TunnelKubectl,
        ApprovalWord.NotSet)]
    public void TheRestoreQuestionNamesWhatTheVersionTakesAway(
        string member, string now, string field, ApprovalWord was, ApprovalWord expected)
    {
        const string Then = """{"type":"PostgreSQL","host":"db"}""";
        var held = $$"""{"type":"PostgreSQL","host":"db","{{member}}":{{now}}}""";

        var row = Assert.Single(Question(held, Then), row => row.Id == field);
        Assert.Equal(new ApprovalValue.Word(was), row.From);
        Assert.Equal(new ApprovalValue.Word(expected), row.To);
    }

    [Fact]
    public void AFieldOnlyTheVaultsCopyHasAndThisBuildDoesNotKnowStaysAsItIs()
    {
        const string Now = """{"type":"PostgreSQL","host":"db","newer":{"a":1},"color":"Red"}""";
        var version = Version("""{"type":"PostgreSQL","host":"db"}""", TeamItemKind.Connection);
        var read = Read(Item(TeamItemKind.Connection, Now), version);
        var same = Version("""{"type":"PostgreSQL","host":"db","color":"Red"}""", TeamItemKind.Connection);

        Assert.Equal(["/color"], Rows(read, version).Select(row => row.Id));
        var kept = Assert.Single(Question(Now, version.Item!.FieldsJson), row => row.Id == "/newer/a");
        Assert.Null(kept.From);
        Assert.Equal(new ApprovalValue.Text("1"), kept.To);
        Assert.True(ItemVersions.IsCurrent(read, same));
        Assert.False(ItemVersions.CanRestore(read, same));
    }

    [Theory]
    [InlineData(TeamItemKind.Connection, "LIBRARY_CONNECTION")]
    [InlineData(TeamItemKind.Folder, "LIBRARY_FOLDER")]
    [InlineData(TeamItemKind.Query, "LIBRARY_QUERY")]
    public void TheKnownMembersAreTheCoresSchema(TeamItemKind kind, string schema)
    {
        var sources = typeof(ItemHistoryTests).Assembly.GetCustomAttributes<AssemblyMetadataAttribute>()
            .Single(attribute => attribute.Key == "Sources").Value!;
        var text = File.ReadAllText(
            Path.Combine(sources, "..", "..", "core", "crates", "records", "src", "schema", "team.rs"));
        var list = text[text.IndexOf($"const {schema}: ", StringComparison.Ordinal)..];
        list = list[..list.IndexOf("\n];", StringComparison.Ordinal)];

        Assert.Equal(
            SchemaField().Matches(list).Select(match => match.Groups["name"].Value)
                .Order(StringComparer.Ordinal),
            ItemVersions.KnownMembers(kind).Order(StringComparer.Ordinal));
    }

    [Fact]
    public void TheRestoreQuestionSaysWhenAConnectionGoesWithoutTls()
    {
        const string Now = """{"name":"Prod","type":"PostgreSQL","host":"db.one","color":"Red"}""";
        var version = Version(Now.Replace("Red", "Blue", StringComparison.Ordinal), TeamItemKind.Connection);

        var rows = ItemVersions.Rows(
            Read(Item(TeamItemKind.Connection, Now), version), version.Item!, Lookup, _ => null, everyField: true);

        Assert.Equal(
            new ApprovalValue.Word(ApprovalWord.TlsDisable), Assert.Single(rows, row => row.Id == "/sslConfig/mode").To);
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

    // A value refused before is in no list of what waits.
    [Fact]
    public void TheQuestionSaysWhenThisComputersCopyIsNotTheVaults()
    {
        var version = Version("""{"name":"Prod","host":"db.old"}""", TeamItemKind.Connection);
        var read = new ItemHistoryRead(
            new ItemHistory(Item(TeamItemKind.Connection, """{"name":"Prod","host":"db.new"}"""), false, [version]),
            Item(TeamItemKind.Connection, """{"name":"Prod","host":"db.old"}"""));

        Assert.Equal([RestoreNote.AnswersReview], ItemVersions.Notes(read, version, Vault, []));
        Assert.Empty(ItemVersions.Notes(read with { Local = read.History.Current }, version, Vault, []));
        Assert.Equal(
            [RestoreNote.UnsentEditGivesWay],
            ItemVersions.Notes(read with { History = read.History with { UnsentEdit = true } }, version, Vault, []));
    }

    [Fact]
    public void WhatNoComputerTakesFromATeamIsNoDifference()
    {
        var version = Version("""{"name":"Prod"}""", TeamItemKind.Connection);
        var current = Item(
            TeamItemKind.Connection,
            """
            {"name":"Prod","startupCommands":"SET x = 1","localOnly":true,
             "tunnelCommand":{"method":"custom","command":"ssh","executablePath":"/bin/ssh"}}
            """);
        var local = Item(TeamItemKind.Connection, """{"name":"Prod","tunnelCommand":{"method":"custom"}}""");

        Assert.Empty(ItemVersions.Notes(
            new ItemHistoryRead(new ItemHistory(current, false, [version]), local), version, Vault, []));
    }

    [Theory]
    [InlineData("""{"name":" Orders "}""", "Orders")]
    [InlineData("""{"name":""}""", null)]
    [InlineData("not json", null)]
    [InlineData("""{"name":"Ana\nProd"}""", "Ana<U+000A>Prod")]
    public void ADeletedItemIsCalledByItsLastName(string fields, string? expected) =>
        Assert.Equal(expected, ItemVersions.Name(Item(TeamItemKind.Query, fields)));

    [Fact]
    public void ALongNameIsCutShort() =>
        Assert.Equal(new string('a', 80) + "...", SyncApprovalItems.Title(new string('a', 81)));

    [GeneratedRegex("""(?:field|placed)\(\s*"(?<name>[^"]+)""")]
    private static partial Regex SchemaField();

    private static ItemHistoryRead Shown => new(new ItemHistory(null, false, []), null);

    private static IReadOnlyList<ApprovalRow> Question(string now, string then)
    {
        var version = Version(then, TeamItemKind.Connection);
        return ItemVersions.Rows(
            Read(Item(TeamItemKind.Connection, now), version), version.Item!, Lookup, _ => null, everyField: true);
    }

    private static IReadOnlyList<ApprovalRow> Rows(ItemHistoryRead read, ItemVersion version) =>
        ItemVersions.Rows(read, version.Item!, Lookup, _ => null);

    private static TeamItem Item(TeamItemKind kind, string fields) => new(kind, "q-1", fields, null, null);

    private static ItemVersion Version(string fields, TeamItemKind kind = TeamItemKind.Query) =>
        new(Monday, VaultFixture.Ana, "Ana's laptop", false, ItemVersionState.Readable, Item(kind, fields), "d1");

    private static ItemHistoryRead Read(TeamItem? current, ItemVersion version) =>
        new(new ItemHistory(current, false, [version]), current);
}
