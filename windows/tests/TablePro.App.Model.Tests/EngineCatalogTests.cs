using TablePro.App.Model;
using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class EngineCatalogTests
{
    private static DatabaseEngine Engine(string id, string name, int? port = 3306) => new(
        id, name, DataModel.Relational, port, [], EngineCategory.Relational);

    [Fact]
    public void WithAliasesAddsMariaDbBesideMySqlOnce()
    {
        var mysql = Engine("mysql", "MySQL", 3306);
        var postgres = Engine("postgres", "PostgreSQL", 5432);

        var once = EngineCatalog.WithAliases([mysql, postgres]);
        var twice = EngineCatalog.WithAliases(once);

        Assert.Equal(3, once.Count);
        Assert.Equal(3, twice.Count);
        var mariaDb = Assert.Single(once, engine => engine.Id == EngineCatalog.MariaDbId);
        Assert.Equal("MariaDB", mariaDb.DisplayName);
        Assert.Equal(3306, mariaDb.DefaultPort);
    }

    [Fact]
    public void WithAliasesSkipsMariaDbWhenMySqlIsMissing()
    {
        var engines = EngineCatalog.WithAliases([Engine("sqlite", "SQLite", null)]);

        Assert.DoesNotContain(engines, engine => engine.Id == EngineCatalog.MariaDbId);
    }

    [Fact]
    public void SectionsFindsMariaDbBySearchQuery()
    {
        var engines = EngineCatalog.WithAliases([Engine("mysql", "MySQL"), Engine("postgres", "PostgreSQL", 5432)]);

        var sections = EngineCatalog.Sections(engines, "maria");

        var section = Assert.Single(sections);
        var mariaDb = Assert.Single(section.Engines);
        Assert.Equal(EngineCatalog.MariaDbId, mariaDb.Id);
        Assert.Equal("MariaDB", mariaDb.DisplayName);
    }

    [Fact]
    public void DisplayHelpersMapMariaDbOverMySqlDriver()
    {
        Assert.Equal("mariadb", EngineCatalog.DisplayId("mysql", "MariaDB"));
        Assert.Equal("mariadb", EngineCatalog.DisplayId("mysql", "mariadb"));
        Assert.Equal("mysql", EngineCatalog.DisplayId("mysql", null));
        Assert.Equal("postgres", EngineCatalog.DisplayId("postgres", "MariaDB"));
        Assert.Equal("MariaDB", EngineCatalog.DisplayName("mysql", "MariaDB"));
        Assert.Null(EngineCatalog.DisplayName("mysql", null));
        Assert.Equal("mysql", EngineCatalog.DriverId("mariadb"));
        Assert.Equal("postgres", EngineCatalog.DriverId("postgres"));
        Assert.Equal("MariaDB", EngineCatalog.RecordedTypeFor("mariadb"));
        Assert.Null(EngineCatalog.RecordedTypeFor("mysql"));
    }

    [Fact]
    public void ConnectionDraftPreservesAndComparesRecordedType()
    {
        var mysql = Engine("mysql", "MySQL", 3306);
        var saved = new SavedConnection(
            Guid.NewGuid(),
            "Local MariaDB",
            "mysql",
            "localhost",
            3306,
            "app",
            "root",
            TlsSettings.Disabled)
        {
            RecordedType = EngineCatalog.MariaDbRecordedType,
        };

        var draft = ConnectionDraft.From(saved, mysql);
        Assert.Equal("MariaDB", draft.RecordedType);
        Assert.Equal("MariaDB", draft.ToConnection().RecordedType);

        var different = ConnectionDraft.From(saved, mysql);
        different.RecordedType = null;
        Assert.False(draft.HoldsTheSameAs(different));
        Assert.Equal("MariaDB", EngineCatalog.RecordedTypeForUrl("mariadb://localhost/app"));
        Assert.Equal("MariaDB", EngineCatalog.RecordedTypeForUrl("  MARIADB://localhost/app"));
        Assert.Null(EngineCatalog.RecordedTypeForUrl("mysql://localhost/app"));

        var blank = ConnectionDraft.New(mysql);
        blank.Host = string.Empty;
        blank.Database = string.Empty;
        blank.RecordedType = EngineCatalog.MariaDbRecordedType;
        Assert.Equal("mariadb", blank.SuggestedName());
    }

    [Fact]
    public void LibraryTreeSearchMatchesMariaDbByRecordedType()
    {
        var maria = new SavedConnection(
            Guid.NewGuid(),
            "Local",
            "mysql",
            "localhost",
            3306,
            "app",
            "root",
            TlsSettings.Disabled)
        {
            RecordedType = EngineCatalog.MariaDbRecordedType,
        };
        var snapshot = new LibrarySnapshot([maria], [], [], []);

        var roots = LibraryTree.Build(
            snapshot,
            "mariadb",
            (id, recorded) => EngineCatalog.DisplayName(id, recorded) ?? id);

        var section = Assert.Single(roots);
        var node = Assert.Single(section.Children);
        Assert.Equal(maria.Id, node.Id);
    }
}
