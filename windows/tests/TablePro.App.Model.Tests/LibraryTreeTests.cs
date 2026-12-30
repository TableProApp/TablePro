using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class LibraryTreeTests
{
    private static readonly Guid Work = Guid.NewGuid();
    private static readonly Guid Staging = Guid.NewGuid();

    private static SavedConnection Connection(string name, string host, Guid? group = null, string engine = "postgres") =>
        new(Guid.NewGuid(), name, engine, host, 5432, "app", "admin", TlsSettings.Disabled, GroupId: group);

    private static string EngineName(string id) => id == "postgres" ? "PostgreSQL" : id;

    private static (LibrarySnapshot Snapshot, SavedConnection Local, SavedConnection Prod, SavedConnection Stage) Library()
    {
        var local = Connection("local", "localhost");
        var prod = Connection("prod", "db.example.com", Work);
        var stage = Connection("stage", "stage.example.com", Staging);
        var snapshot = new LibrarySnapshot(
            [local, prod, stage],
            [new ConnectionGroup(Work, "Work", null, 0, null), new ConnectionGroup(Staging, "Staging", Work, 0, null)],
            [prod.Id!.Value],
            [local.Id!.Value]);
        return (snapshot, local, prod, stage);
    }

    [Fact]
    public void FavoritesAndRecentComeFirstThenEveryConnectionInItsGroup()
    {
        var (snapshot, local, prod, stage) = Library();

        var roots = LibraryTree.Build(snapshot, null, EngineName);

        Assert.Equal(
            [LibraryNodeKind.Favorites, LibraryNodeKind.Recent, LibraryNodeKind.AllConnections],
            roots.Select(root => root.Kind));
        Assert.Equal(prod.Id, Assert.Single(roots[0].Children).Id);
        Assert.Equal(local.Id, Assert.Single(roots[1].Children).Id);
        var work = roots[2].Children[0];
        Assert.Equal("Work", work.Title);
        Assert.Equal("Staging", work.Children[0].Title);
        Assert.Equal(stage.Id, work.Children[0].Children[0].Id);
        Assert.Equal(prod.Id, work.Children[1].Id);
        Assert.Equal(local.Id, roots[2].Children[1].Id);
    }

    [Fact]
    public void AFavoriteHasOneRowPerSection()
    {
        var (snapshot, _, prod, _) = Library();

        var roots = LibraryTree.Build(snapshot, null, EngineName);
        var rows = Flatten(roots).Where(node => node.Id == prod.Id).ToList();

        Assert.Equal(2, rows.Count);
        Assert.NotEqual(rows[0].Key, rows[1].Key);
    }

    [Fact]
    public void ASearchMatchesEveryWordAndKeepsOnlyTheGroupsThatHoldAMatch()
    {
        var (snapshot, _, _, stage) = Library();

        var roots = LibraryTree.Build(snapshot, "staging POSTGRES", EngineName);

        var all = Assert.Single(roots);
        Assert.Equal(LibraryNodeKind.AllConnections, all.Kind);
        var work = Assert.Single(all.Children);
        var staging = Assert.Single(work.Children);
        Assert.Equal(stage.Id, Assert.Single(staging.Children).Id);
    }

    [Fact]
    public void ASearchWithNoMatchShowsNothing()
    {
        var (snapshot, _, _, _) = Library();

        Assert.Empty(LibraryTree.Build(snapshot, "mysql", EngineName));
    }

    [Theory]
    [InlineData("fw", "firewall")]
    [InlineData("pdb", "Production DB")]
    [InlineData("prdn", "Production DB")]
    [InlineData("pg", "Production DB")]
    [InlineData("ch", "analytics")]
    [InlineData("work pdb", "Production DB")]
    [InlineData("bill", "analytics")]
    [InlineData("blg", "analytics")]
    [InlineData("rw", null)]
    [InlineData("bdp", null)]
    [InlineData("wk", null)]
    [InlineData("exl", null)]
    public void WordsNothingContainsAreReadAsAbbreviationsOfNamesEnginesAndTags(string query, string? expected)
    {
        var billing = new ConnectionTag(Guid.NewGuid(), "billing", "red");
        var snapshot = new LibrarySnapshot(
            [
                Connection("firewall", "one.example.com", engine: "sqlite"),
                Connection("Production DB", "two.example.com", Work, engine: "postgres"),
                Connection("analytics", "three.example.com", engine: "clickhouse") with { Tags = [billing.Id] },
            ],
            [new ConnectionGroup(Work, "Work", null, 0, null)],
            [],
            []) with
        {
            Tags = [billing],
        };
        string Engine(string id) => id switch
        {
            "postgres" => "PostgreSQL",
            "clickhouse" => "ClickHouse",
            _ => "SQLite",
        };

        var found = Flatten(LibraryTree.Build(snapshot, query, Engine))
            .Where(node => node.Kind == LibraryNodeKind.Connection)
            .Select(node => node.Title);

        string[] names = expected is null ? [] : [expected];
        Assert.Equal(names, found);
    }

    [Fact]
    public void AnAbbreviationGivesWayToAConnectionThatContainsTheText()
    {
        var analytics = Connection("Prod Analytics", "one.example.com");
        var payments = Connection("payments-dev", "two.example.com");
        IEnumerable<Guid?> Find(params SavedConnection[] connections) =>
            Flatten(LibraryTree.Build(new LibrarySnapshot(connections, [], [], []), "pay", EngineName))
                .Where(node => node.Kind == LibraryNodeKind.Connection)
                .Select(node => node.Id);

        Assert.Equal([payments.Id], Find(analytics, payments));
        Assert.Equal([analytics.Id], Find(analytics));
    }

    [Fact]
    public void AnEmptyLibraryStillHasItsConnectionsSection()
    {
        var empty = new LibrarySnapshot([], [], [], []);

        var root = Assert.Single(LibraryTree.Build(empty, null, EngineName));

        Assert.Equal(LibraryNodeKind.AllConnections, root.Kind);
        Assert.Empty(root.Children);
    }

    [Fact]
    public void AGroupPathNamesEveryParent()
    {
        var (snapshot, _, _, _) = Library();

        var path = LibraryTree.GroupPath(Staging, snapshot.Groups.ToDictionary(group => group.Id));

        Assert.Equal("Work / Staging", path);
    }

    [Fact]
    public void ARowDescribesWhereTheConnectionPoints()
    {
        var network = Connection("prod", "db.example.com");
        var file = new SavedConnection(Guid.NewGuid(), "app", "sqlite", string.Empty, 0, @"C:\data\app.db", string.Empty, TlsSettings.Disabled);

        Assert.Equal("admin@db.example.com:5432/app", ConnectionSearch.Describe(network, isFileEngine: false));
        Assert.Equal(@"C:\data\app.db", ConnectionSearch.Describe(file, isFileEngine: true));
    }

    [Fact]
    public void ARowCarriesItsTagsInTheLibraryOrderAndASearchMatchesThem()
    {
        var (snapshot, local, _, _) = Library();
        var billing = new ConnectionTag(Guid.NewGuid(), "billing", "red");
        var eu = new ConnectionTag(Guid.NewGuid(), "eu", "blue");
        var tagged = snapshot with
        {
            Connections = [.. snapshot.Connections.Select(connection =>
                connection.Id == local.Id ? connection with { Tags = [eu.Id, billing.Id] } : connection)],
            Tags = [billing, eu],
        };

        var roots = LibraryTree.Build(tagged, null, EngineName);
        var row = Flatten(roots).First(node => node.Id == local.Id);
        var found = LibraryTree.Build(tagged, "BILLING", EngineName);

        Assert.Equal(["billing", "eu"], row.Tags.Select(tag => tag.Name));
        Assert.Equal(local.Id, Assert.Single(Flatten(found), node => node.Kind == LibraryNodeKind.Connection).Id);
    }

    [Fact]
    public void ADropOnAGroupMovesConnectionsIntoItAndOnARowPlacesThemBeforeIt()
    {
        var (snapshot, local, prod, _) = Library();
        var rows = Flatten(LibraryTree.Build(snapshot, null, EngineName)).ToList();
        var localRow = rows.First(node => node.Id == local.Id && node.Section == LibraryTree.ConnectionsSection);
        var prodRow = rows.First(node => node.Id == prod.Id && node.Section == LibraryTree.ConnectionsSection);
        var staging = rows.First(node => node.Id == Staging);
        var all = rows.First(node => node.Kind == LibraryNodeKind.AllConnections);

        Assert.Equal(
            new LibraryDrop.MoveConnections([local.Id!.Value], Staging, null),
            LibraryDrop.Resolve([localRow], staging, snapshot.Groups),
            new DropComparer());
        Assert.Equal(
            new LibraryDrop.MoveConnections([local.Id.Value], Work, prod.Id),
            LibraryDrop.Resolve([localRow], prodRow, snapshot.Groups),
            new DropComparer());
        Assert.Equal(
            new LibraryDrop.MoveConnections([prod.Id!.Value], null, null),
            LibraryDrop.Resolve([prodRow], all, snapshot.Groups),
            new DropComparer());
        Assert.Null(LibraryDrop.Resolve([localRow], localRow, snapshot.Groups));
    }

    [Fact]
    public void ADropOnFavoritesAddsOrReordersAndRecentTakesNothing()
    {
        var (snapshot, local, prod, _) = Library();
        var rows = Flatten(LibraryTree.Build(snapshot, null, EngineName)).ToList();
        var favorites = rows.First(node => node.Kind == LibraryNodeKind.Favorites);
        var favoriteProd = rows.First(node => node.Id == prod.Id && node.Section == LibraryTree.FavoritesSection);
        var recent = rows.First(node => node.Kind == LibraryNodeKind.Recent);
        var localRow = rows.First(node => node.Id == local.Id && node.Section == LibraryTree.ConnectionsSection);

        Assert.Equal(
            new LibraryDrop.AddFavorites([local.Id!.Value], null),
            LibraryDrop.Resolve([localRow], favorites, snapshot.Groups),
            new DropComparer());
        Assert.Equal(
            new LibraryDrop.AddFavorites([local.Id.Value], prod.Id),
            LibraryDrop.Resolve([localRow], favoriteProd, snapshot.Groups),
            new DropComparer());
        Assert.Null(LibraryDrop.Resolve([localRow], recent, snapshot.Groups));
    }

    [Fact]
    public void AGroupGoesIntoAnotherButNotIntoItselfOrOntoAConnection()
    {
        var (snapshot, local, _, _) = Library();
        var rows = Flatten(LibraryTree.Build(snapshot, null, EngineName)).ToList();
        var work = rows.First(node => node.Id == Work);
        var staging = rows.First(node => node.Id == Staging);
        var all = rows.First(node => node.Kind == LibraryNodeKind.AllConnections);
        var localRow = rows.First(node => node.Id == local.Id && node.Section == LibraryTree.ConnectionsSection);

        Assert.Equal(
            new LibraryDrop.MoveGroups([Staging], null, []),
            LibraryDrop.Resolve([staging], all, snapshot.Groups),
            new DropComparer());
        Assert.Null(LibraryDrop.Resolve([work], staging, snapshot.Groups));
        Assert.Null(LibraryDrop.Resolve([work], work, snapshot.Groups));
        Assert.Null(LibraryDrop.Resolve([staging], localRow, snapshot.Groups));
    }

    [Fact]
    public void CheckingAConnectionOnOneRowChecksItsRowInEverySection()
    {
        var (snapshot, local, _, _) = Library();
        var rows = Flatten(LibraryTree.Build(snapshot, null, EngineName)).Where(node => node.Id == local.Id).ToList();
        var selection = new LibrarySelection();

        selection.Apply([rows[0]], []);

        Assert.Equal([LibraryTree.RecentSection, LibraryTree.ConnectionsSection], rows.Select(row => row.Section));
        Assert.All(rows, row => Assert.True(selection.IsChecked(row)));
        Assert.Equal(local.Id, Assert.Single(selection.Connections(snapshot)).Id);

        selection.Apply([], [rows[1]]);

        Assert.All(rows, row => Assert.False(selection.IsChecked(row)));
        Assert.Empty(selection.Connections(snapshot));
    }

    [Fact]
    public void ACheckedSectionChecksItsConnectionsEverywhereAndEachCountsOnce()
    {
        var (snapshot, local, prod, stage) = Library();
        var roots = LibraryTree.Build(snapshot, null, EngineName);
        var all = roots.Single(root => root.Kind == LibraryNodeKind.AllConnections);
        var selection = new LibrarySelection();

        selection.Apply(Flatten([all]), []);

        Assert.Equal(3, selection.Count);
        Assert.Equal([local.Id, prod.Id, stage.Id], selection.Connections(snapshot).Select(connection => connection.Id));
        Assert.True(selection.IsChecked(Flatten(roots).First(node => node.Section == LibraryTree.FavoritesSection && node.Id == prod.Id)));
        Assert.False(selection.IsChecked(Flatten(roots).First(node => node.Id == Work)));
    }

    [Fact]
    public void ATeamsConnectionsAreCheckedApartFromThisComputers()
    {
        var (snapshot, local, _, _) = Library();
        TeamConnectionRow[] team =
        [
            new("team", "0191a1b2-0000-7000-8000-0000000000a1", TeamCopies.Copy("0191a1b2-0000-7000-8000-0000000000a1", "payroll"), true, null, null),
            new("team", "0191a1b2-0000-7000-8000-0000000000a2", TeamCopies.Copy("0191a1b2-0000-7000-8000-0000000000a2", "billing"), true, null, null),
        ];
        var roots = LibraryTree.Build(snapshot, null, EngineName, team);
        var payroll = Flatten(roots).Single(node => node.TeamConnection == team[0]);
        var selection = new LibrarySelection();

        selection.Apply([payroll, Flatten(roots).First(node => node.Id == local.Id)], []);

        Assert.True(selection.IsChecked(payroll));
        Assert.True(selection.IsMixed);
        Assert.Equal([team[0]], selection.TeamRows(team));
        Assert.Equal(local.Id, Assert.Single(selection.Connections(snapshot)).Id);

        selection.Retain(LibraryTree.Build(snapshot, null, EngineName, [team[1]]));

        Assert.False(selection.IsMixed);
        Assert.Empty(selection.TeamRows(team));
        Assert.Single(selection.Connections(snapshot));
    }

    [Fact]
    public void AConnectionARebuildNoLongerShowsIsNoLongerChecked()
    {
        var (snapshot, local, _, stage) = Library();
        var selection = new LibrarySelection();
        selection.Apply(Flatten(LibraryTree.Build(snapshot, null, EngineName)), []);

        selection.Retain(LibraryTree.Build(snapshot, "staging", EngineName));

        Assert.Equal(stage.Id, Assert.Single(selection.Connections(snapshot)).Id);
        Assert.False(selection.IsChecked(Flatten(LibraryTree.Build(snapshot, null, EngineName)).First(node => node.Id == local.Id)));
    }

    [Fact]
    public void AnImportOpensTheSectionAndEveryGroupAboveTheConnectionsItWrote()
    {
        var (snapshot, local, _, stage) = Library();
        var collapsed = Keys(snapshot, LibraryNodeKind.AllConnections, LibraryNodeKind.Group);

        var reveal = LibraryTree.Reveal(snapshot, null, collapsed, [local.Id!.Value, stage.Id!.Value], EngineName);

        Assert.Equal(3, collapsed.Count);
        Assert.Empty(reveal.Collapsed);
        Assert.Equal(Row(snapshot, stage).Key, reveal.First);
        Assert.Equal(string.Empty, reveal.Query);
    }

    [Fact]
    public void AnImportLeavesFoldedTheSectionsAndGroupsHoldingNoneOfIt()
    {
        var (library, _, prod, _) = Library();
        var other = Guid.NewGuid();
        var snapshot = library with
        {
            Connections = [.. library.Connections, Connection("archive", "archive.example.com", other)],
            Groups = [.. library.Groups, new ConnectionGroup(other, "Other", null, 1, null)],
        };
        var collapsed = Keys(snapshot, LibraryNodeKind.Favorites, LibraryNodeKind.Recent, LibraryNodeKind.Group);
        var work = Flatten(LibraryTree.Build(snapshot, null, EngineName)).Single(node => node.Id == Work).Key;

        var reveal = LibraryTree.Reveal(snapshot, null, collapsed, [prod.Id!.Value], EngineName);

        Assert.Equal(5, collapsed.Count);
        Assert.Equal(collapsed.Where(key => key != work).Order(), reveal.Collapsed.Order());
        Assert.Equal(Row(snapshot, prod).Key, reveal.First);
    }

    [Fact]
    public void ASearchThatHidesAnImportedConnectionIsClearedAndOneThatShowsThemAllIsKept()
    {
        var (snapshot, local, _, stage) = Library();

        var hiding = LibraryTree.Reveal(snapshot, "staging", [], [local.Id!.Value, stage.Id!.Value], EngineName);
        var showing = LibraryTree.Reveal(snapshot, "staging", [], [stage.Id!.Value], EngineName);

        Assert.Equal(string.Empty, hiding.Query);
        Assert.Equal(Row(snapshot, stage).Key, hiding.First);
        Assert.Equal("staging", showing.Query);
    }

    [Fact]
    public void AnImportFoundByAbbreviationClearsASearchATeamsCopyContains()
    {
        var imported = Connection("Prod Analytics", "one.example.com");
        var snapshot = new LibrarySnapshot([imported], [], [], []);
        var id = Guid.NewGuid().ToString();
        TeamConnectionRow[] team = [new("team", id, TeamCopies.Copy(id, "payroll"), true, null, null)];

        var alone = LibraryTree.Reveal(snapshot, "pay", [], [imported.Id!.Value], EngineName);
        var beside = LibraryTree.Reveal(snapshot, "pay", [], [imported.Id!.Value], EngineName, team);

        Assert.Equal("pay", alone.Query);
        Assert.Equal(string.Empty, beside.Query);
    }

    private static HashSet<string> Keys(LibrarySnapshot snapshot, params LibraryNodeKind[] kinds) =>
    [
        .. Flatten(LibraryTree.Build(snapshot, null, EngineName))
            .Where(node => kinds.Contains(node.Kind))
            .Select(node => node.Key),
    ];

    private static LibraryNode Row(LibrarySnapshot snapshot, SavedConnection connection) =>
        Flatten(LibraryTree.Build(snapshot, null, EngineName))
            .Single(node => node.Section == LibraryTree.ConnectionsSection && node.Id == connection.Id);

    // The records hold lists, which compare by reference.
    private sealed class DropComparer : IEqualityComparer<LibraryDrop?>
    {
        public bool Equals(LibraryDrop? x, LibraryDrop? y) => (x, y) switch
        {
            (LibraryDrop.MoveConnections a, LibraryDrop.MoveConnections b) =>
                a.Ids.SequenceEqual(b.Ids) && a.Group == b.Group && a.Before == b.Before,
            (LibraryDrop.MoveGroups a, LibraryDrop.MoveGroups b) =>
                a.Ids.SequenceEqual(b.Ids) && a.Parent == b.Parent && a.Connections.SequenceEqual(b.Connections),
            (LibraryDrop.AddFavorites a, LibraryDrop.AddFavorites b) => a.Ids.SequenceEqual(b.Ids) && a.Before == b.Before,
            (null, null) => true,
            _ => false,
        };

        public int GetHashCode(LibraryDrop? obj) => 0;
    }

    private static IEnumerable<LibraryNode> Flatten(IEnumerable<LibraryNode> nodes) =>
        nodes.SelectMany(node => Flatten(node.Children).Prepend(node));
}
