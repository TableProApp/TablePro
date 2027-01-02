using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class TableMemoriesTests : IDisposable
{
    private static readonly TableName Orders = new("public", "orders");
    private static readonly TableFilter Open = new(
        FilterCombinator.And,
        [new FilterRule("status", FilterOperator.Equal, new FilterValue.One("open"))],
        null);
    private static readonly ColumnLayout Hidden = ColumnLayout.Default with { Hidden = ["note"] };
    private static readonly TeamLibraryOwner Ann = new("https://api.example.com", "ann");
    private static readonly TeamLibraryOwner Ben = new("https://api.example.com", "ben");

    private readonly string _directory = Directory.CreateTempSubdirectory("tablepro-memories-").FullName;

    public void Dispose() => Directory.Delete(_directory, recursive: true);

    private string File(string name) => Path.Combine(_directory, name);

    private (TableMemories All, TableFilterMemory Filters, ColumnLayoutMemory Layouts) Start()
    {
        var filters = new TableFilterMemory(File("filters.json"));
        var layouts = new ColumnLayoutMemory(File("layouts.json"));
        return (new TableMemories([filters, layouts], File("owner.json")), filters, layouts);
    }

    private TeamTablesFile Noted() => System.Text.Json.JsonSerializer.Deserialize<TeamTablesFile>(
        System.IO.File.ReadAllText(File("owner.json")),
        System.Text.Json.JsonSerializerOptions.Web)!;

    private static string Key(Guid id) => TableFilterMemory.ConnectionKey(id, null);

    private static string Key(string team, string item) =>
        TableFilterMemory.ConnectionKey(new SessionTeamRow { Team = team, Item = item });

    // A folder in the file's place refuses each write, on every platform.
    private void Block(string name)
    {
        System.IO.File.Move(File(name), File(name + ".kept"));
        Directory.CreateDirectory(File(name));
    }

    private void Unblock(string name)
    {
        Directory.Delete(File(name));
        System.IO.File.Move(File(name + ".kept"), File(name));
    }

    private static TeamView Team(string id, TeamAccess? access = null, params string[] items) =>
        new(id, id, TeamRole.Editor, true, [], [],
            [.. items.Select(item => new TeamConnectionRow(id, item, null!, true, null, null))],
            Encryption: access is null ? null : new TeamEncryption(TeamEncryptionState.Sealed),
            Access: access);

    private static TeamScopeStatus Synced(string id, bool read = true) =>
        new(id, read ? DateTimeOffset.UnixEpoch : null, false, false, null);

    // The core's list of what other devices deleted, and what it was told is cleared.
    private sealed class Elsewhere(params Guid[] deleted)
    {
        public List<Guid> Listed { get; } = [.. deleted];

        public List<Guid> PlansForgotten { get; } = [];

        public Task RunAsync(TableMemories all, params Guid[] held)
        {
            var library = new LibraryDeletions([.. Listed], held.ToHashSet());
            return DeletedConnectionCleanup.PurgeElsewhereAsync(
                library.DeletedElsewhere,
                id =>
                {
                    PlansForgotten.Add(id);
                    return Task.CompletedTask;
                },
                all.ForgetDeleted(library),
                ids =>
                {
                    Listed.RemoveAll(ids.Contains);
                    return Task.CompletedTask;
                });
        }
    }

    [Fact]
    public async Task AConnectionAnotherDeviceDeletedLeavesNothing()
    {
        var (all, filters, layouts) = Start();
        var (kept, gone) = (Guid.NewGuid(), Guid.NewGuid());
        foreach (var id in new[] { kept, gone })
        {
            filters.Remember(Key(id), "shop", Orders, Open);
            layouts.Remember(Key(id), "shop", Orders, Hidden);
        }

        var file = TableFilterMemory.ConnectionKey(null, "C:\\shop.sqlite");
        filters.Remember(file, null, Orders, Open);
        var elsewhere = new Elsewhere(gone);

        await elsewhere.RunAsync(all);

        (_, filters, layouts) = Start();
        Assert.Null(filters.Recall(Key(gone), "shop", Orders));
        Assert.True(layouts.Recall(Key(gone), "shop", Orders).IsDefault);
        Assert.NotNull(filters.Recall(Key(kept), "shop", Orders));
        Assert.NotNull(filters.Recall(file, null, Orders));
        Assert.Empty(elsewhere.Listed);
    }

    // As after a sync reset or an account change: the library lost the connection, and nobody deleted it.
    [Fact]
    public async Task AConnectionThatOnlyLeftTheLibraryKeepsItsOwn()
    {
        var (all, filters, _) = Start();
        var left = Guid.NewGuid();
        filters.Remember(Key(left), "shop", Orders, Open);

        await new Elsewhere().RunAsync(all);

        Assert.NotNull(Start().Filters.Recall(Key(left), "shop", Orders));
    }

    [Fact]
    public async Task ADeletionElsewhereStaysListedUntilEveryFileLetGo()
    {
        var (all, filters, _) = Start();
        var gone = Guid.NewGuid();
        filters.Remember(Key(gone), "shop", Orders, Open);
        var elsewhere = new Elsewhere(gone);
        Block("filters.json");

        await elsewhere.RunAsync(all);
        Assert.Equal([gone], elsewhere.Listed);

        Unblock("filters.json");
        (all, _, _) = Start();
        await elsewhere.RunAsync(all);
        Assert.Empty(elsewhere.Listed);
        Assert.Null(Start().Filters.Recall(Key(gone), "shop", Orders));
    }

    [Fact]
    public async Task AFileThatRefusesTheDeleteIsSaidAndTheNextStartTriesAgain()
    {
        var (all, filters, _) = Start();
        var deleted = Guid.NewGuid();
        filters.Remember(Key(deleted), "shop", Orders, Open);
        Block("filters.json");

        Assert.False(all.ForgetConnection(deleted));

        Unblock("filters.json");
        (all, filters, _) = Start();
        Assert.NotNull(filters.Recall(Key(deleted), "shop", Orders));
        await new Elsewhere().RunAsync(all);
        Assert.Null(Start().Filters.Recall(Key(deleted), "shop", Orders));
    }

    [Fact]
    public async Task AConnectionBothHeldAndListedAsDeletedKeepsItsOwn()
    {
        var (all, filters, _) = Start();
        var both = Guid.NewGuid();
        filters.Remember(Key(both), "shop", Orders, Open);
        var elsewhere = new Elsewhere(both);

        await elsewhere.RunAsync(all, both);
        (all, _, _) = Start();
        await elsewhere.RunAsync(all, both);

        Assert.NotNull(Start().Filters.Recall(Key(both), "shop", Orders));
        Assert.Empty(elsewhere.PlansForgotten);
        Assert.Equal([both], elsewhere.Listed);
    }

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public async Task WhatAnOpenTabWritesAfterTheDeletionGoesAtTheNextStart(bool deletedHere)
    {
        var (all, _, layouts) = Start();
        var gone = Guid.NewGuid();
        layouts.Remember(Key(gone), "shop", Orders, Hidden);
        var elsewhere = deletedHere ? new Elsewhere() : new Elsewhere(gone);
        if (deletedHere)
        {
            Assert.True(all.ForgetConnection(gone));
        }

        await elsewhere.RunAsync(all);
        Assert.True(layouts.Recall(Key(gone), "shop", Orders).IsDefault);
        layouts.Remember(Key(gone), "shop", Orders, Hidden);
        await elsewhere.RunAsync(all);
        Assert.False(layouts.Recall(Key(gone), "shop", Orders).IsDefault);

        (all, _, _) = Start();
        await elsewhere.RunAsync(all);
        (_, _, layouts) = Start();
        Assert.True(layouts.Recall(Key(gone), "shop", Orders).IsDefault);
        Assert.Empty(Noted().Deleted);
    }

    // The launch clears the files in the background.
    [Fact]
    public async Task ASignInAndADeletionDuringTheLaunchsCleanupAreKept()
    {
        var (before, deleted) = (Guid.NewGuid(), Guid.NewGuid());
        var (all, _, _) = Start();
        all.FollowTeamOwner(Ann);
        all.ForgetConnection(before);
        var memory = new BusyMemory();
        all = new TableMemories([memory], File("owner.json"));
        var meanwhile = Task.CompletedTask;
        memory.Forgetting = () =>
        {
            memory.Forgetting = null;
            meanwhile = Task.Run(() =>
            {
                all.FollowTeamOwner(Ben);
                all.ForgetConnection(deleted);
            });
            meanwhile.Wait(TimeSpan.FromSeconds(1));
        };

        await new Elsewhere().RunAsync(all);
        await meanwhile;

        var noted = Noted();
        Assert.EndsWith("|ben", noted.Owner, StringComparison.Ordinal);
        Assert.Equal([deleted], noted.Deleted);
    }

    private sealed class BusyMemory : ITableMemory
    {
        public Action? Forgetting { get; set; }

        public IReadOnlyList<string> Connections() => [];

        public bool ForgetConnections(IReadOnlyCollection<string> connections)
        {
            Forgetting?.Invoke();
            return true;
        }

        public void CarryConnection(string before, string after, bool keep)
        {
        }
    }

    // As after a restored backup.
    [Fact]
    public async Task AConnectionTheLibraryHasAgainKeepsItsOwn()
    {
        var (all, filters, _) = Start();
        var back = Guid.NewGuid();
        filters.Remember(Key(back), "shop", Orders, Open);
        Block("filters.json");
        Assert.False(all.ForgetConnection(back));
        Unblock("filters.json");

        (all, _, _) = Start();
        await new Elsewhere().RunAsync(all, back);
        (all, _, _) = Start();
        await new Elsewhere().RunAsync(all);

        Assert.NotNull(Start().Filters.Recall(Key(back), "shop", Orders));
    }

    [Fact]
    public void ATeamsDeletedConnectionAndALeftTeamAreForgotten()
    {
        var (all, filters, _) = Start();
        foreach (var key in new[] { Key("team_a", "one"), Key("team_a", "two"), Key("team_left", "one") })
        {
            filters.Remember(key, "shop", Orders, Open);
        }

        all.ForgetGoneTeamRows([Team("team_a", null, "ONE")], [Synced("team_a")], ["personal", "team_a"]);

        Assert.NotNull(filters.Recall(Key("team_a", "one"), "shop", Orders));
        Assert.Null(filters.Recall(Key("team_a", "two"), "shop", Orders));
        Assert.Null(filters.Recall(Key("team_left", "one"), "shop", Orders));
    }

    [Fact]
    public void ATeamThatIsNotReadOrCannotBeOpenedKeepsAll()
    {
        var (all, filters, _) = Start();
        filters.Remember(Key("team_new", "one"), "shop", Orders, Open);
        filters.Remember(Key("team_shut", "one"), "shop", Orders, Open);

        all.ForgetGoneTeamRows(
            [Team("team_new"), Team("team_shut", TeamAccess.NoTeamKey)],
            [Synced("team_new", read: false), Synced("team_shut")],
            ["team_new", "team_shut"]);

        Assert.NotNull(filters.Recall(Key("team_new", "one"), "shop", Orders));
        Assert.NotNull(filters.Recall(Key("team_shut", "one"), "shop", Orders));
    }

    // A computer whose sync state was reset lists no team until the server answers.
    [Fact]
    public void NoTeamIsLeftBeforeTheServerAnswered()
    {
        var (all, filters, _) = Start();
        filters.Remember(Key("team_a", "one"), "shop", Orders, Open);

        all.ForgetGoneTeamRows([], [], []);
        Assert.NotNull(filters.Recall(Key("team_a", "one"), "shop", Orders));

        // The teams were read just before the answer came.
        all.ForgetGoneTeamRows([], [], ["personal", "team_a"]);
        Assert.NotNull(filters.Recall(Key("team_a", "one"), "shop", Orders));

        all.ForgetGoneTeamRows([], [], ["personal"]);
        Assert.Null(filters.Recall(Key("team_a", "one"), "shop", Orders));
    }

    // 14 days after the last answer the library is hidden: it isn't read, and it says nothing of what is gone.
    [Fact]
    public async Task AHiddenTeamLibraryKeepsAllAndASignOutForgetsIt()
    {
        var (all, filters, _) = Start();
        all.FollowTeamOwner(Ann);
        filters.Remember(Key("team_a", "one"), "shop", Orders, Open);
        var calls = new FakeTeamCalls { Scopes = ["personal"] };
        var library = new TeamLibraryModel(() => Task.FromResult<ITeamCalls>(calls), () => "session-1");
        library.FollowSignIn();
        all.ForgetGoneTeamRows(library);
        Assert.NotNull(filters.Recall(Key("team_a", "one"), "shop", Orders));

        await library.RefreshAsync();
        calls.Fails["teams"] = new CoreError("network", ["network"], "offline", null, null);
        await library.RefreshAsync();
        Assert.NotNull(library.LoadFailure);
        all.ForgetGoneTeamRows(library);
        Assert.NotNull(filters.Recall(Key("team_a", "one"), "shop", Orders));

        Assert.True(all.ForgetTeams());
        Assert.Null(filters.Recall(Key("team_a", "one"), "shop", Orders));
    }

    [Fact]
    public void ASecondAccountNeverGetsTheFirstOnesTeamEntries()
    {
        var (all, filters, _) = Start();
        var saved = Guid.NewGuid();
        filters.Remember(Key("team_a", "one"), "shop", Orders, Open);
        filters.Remember(Key(saved), "shop", Orders, Open);

        // Entries from before an account was noted belong to the one signed in.
        all.FollowTeamOwner(Ann);
        Assert.NotNull(filters.Recall(Key("team_a", "one"), "shop", Orders));

        // The sign-in ended by itself, and the app started again meanwhile.
        (all, filters, _) = Start();
        all.FollowTeamOwner(Ann);
        Assert.NotNull(filters.Recall(Key("team_a", "one"), "shop", Orders));
        all.FollowTeamOwner(Ben);

        Assert.Null(filters.Recall(Key("team_a", "one"), "shop", Orders));
        Assert.NotNull(filters.Recall(Key(saved), "shop", Orders));
    }

    [Fact]
    public void WhatASignOutCouldNotTakeOutIsForgottenAtTheNextStart()
    {
        var (all, filters, _) = Start();
        all.FollowTeamOwner(Ann);
        filters.Remember(Key("team_a", "one"), "shop", Orders, Open);
        Block("filters.json");

        Assert.False(all.ForgetTeams());

        Unblock("filters.json");
        (all, filters, _) = Start();
        Assert.NotNull(filters.Recall(Key("team_a", "one"), "shop", Orders));
        all.ForgetSignedOutTeams();
        Assert.Null(Start().Filters.Recall(Key("team_a", "one"), "shop", Orders));
    }

    [Fact]
    public void AnAccountSwitchAFileRefusedIsDoneAtTheNextStart()
    {
        var (all, filters, _) = Start();
        all.FollowTeamOwner(Ann);
        filters.Remember(Key("team_a", "one"), "shop", Orders, Open);
        Block("filters.json");
        all.FollowTeamOwner(Ben);
        all.FollowTeamOwner(Ben);

        Unblock("filters.json");
        (all, filters, _) = Start();
        all.FollowTeamOwner(Ben);

        Assert.Null(filters.Recall(Key("team_a", "one"), "shop", Orders));
    }

    [Fact]
    public void AFileSavedAsAConnectionTakesItsEntriesAlongAndATeamsCopyLeavesItsOwn()
    {
        var (all, filters, layouts) = Start();
        var file = new SessionConnection { FilePath = "C:\\shop.sqlite" };
        var copy = new SessionConnection { TeamRow = new SessionTeamRow { Team = "team_a", Item = "one" } };
        foreach (var opened in new[] { file, copy })
        {
            filters.Remember(TableFilterMemory.ConnectionKey(opened), "shop", Orders, Open);
            layouts.Remember(TableFilterMemory.ConnectionKey(opened), "shop", Orders, Hidden);
        }

        var (first, second) = (Guid.NewGuid(), Guid.NewGuid());
        all.Become(file, first);
        all.Become(copy, second);

        (_, filters, layouts) = Start();
        Assert.NotNull(filters.Recall(Key(first), "shop", Orders));
        Assert.False(layouts.Recall(Key(second), "shop", Orders).IsDefault);
        Assert.Null(filters.Recall(TableFilterMemory.ConnectionKey(file), "shop", Orders));
        Assert.NotNull(filters.Recall(TableFilterMemory.ConnectionKey(copy), "shop", Orders));
    }

    // The tab stays open while its file is saved as a connection, and goes on under the new key.
    [Fact]
    public void AnOpenTabFollowsItsConnectionToTheNewKey()
    {
        var (_, filters, _) = Start();
        var connection = "file:C:\\shop.sqlite";
        var tab = filters.For(() => connection, "shop");
        tab.Remember(Orders, Open);

        connection = "id:1";
        tab.Remember(Orders, Open);

        Assert.NotNull(filters.Recall("id:1", "shop", Orders));
    }
}
