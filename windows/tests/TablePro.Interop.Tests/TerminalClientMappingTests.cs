using Native = TablePro.Interop.Native;

namespace TablePro.Interop.Tests;

// What the core names reaches the app as the same engine or client, never the fallback another one maps to.
public sealed class TerminalClientMappingTests
{
    [Fact]
    public void EachEngineTheCoreOffersKeepsItsName()
    {
        (Native.TerminalCliEngine Native, TerminalClientEngine App)[] engines =
        [
            (Native.TerminalCliEngine.Postgres, TerminalClientEngine.Postgres),
            (Native.TerminalCliEngine.Redis, TerminalClientEngine.Redis),
            (Native.TerminalCliEngine.MongoDb, TerminalClientEngine.MongoDb),
            (Native.TerminalCliEngine.ClickHouse, TerminalClientEngine.ClickHouse),
            (Native.TerminalCliEngine.SqlServer, TerminalClientEngine.SqlServer),
            (Native.TerminalCliEngine.Oracle, TerminalClientEngine.Oracle),
        ];

        foreach (var (engine, expected) in engines)
        {
            var offer = Mapping.TerminalOffer(new Native.TerminalCliOffer(
                engine,
                ["client"],
                Native.ToolFamilyKind.Other,
                Native.TerminalCliRoute.Direct,
                Gate: new Native.TerminalCliGate.Run(),
                RunsFiles: false,
                Relayed: false));

            Assert.Equal(expected, offer.Engine);
        }
    }

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public void AnSshTunnelsOfferSaysWhetherTheCoreRelaysItsClient(bool relayed)
    {
        var offer = Mapping.TerminalOffer(new Native.TerminalCliOffer(
            Native.TerminalCliEngine.Postgres,
            ["psql"],
            Native.ToolFamilyKind.Postgres,
            Native.TerminalCliRoute.SshTunnel,
            Gate: new Native.TerminalCliGate.Run(),
            RunsFiles: true,
            Relayed: relayed));

        Assert.Equal((TerminalRoute.SshTunnel, relayed), (offer.Route, offer.Relayed));
    }

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public void AnOfferKeepsWhetherItsClientRunsFiles(bool runsFiles)
    {
        var offer = Mapping.TerminalOffer(new Native.TerminalCliOffer(
            Native.TerminalCliEngine.Sqlite,
            ["sqlite3"],
            Native.ToolFamilyKind.Sqlite,
            Native.TerminalCliRoute.Direct,
            Gate: new Native.TerminalCliGate.Run(),
            RunsFiles: runsFiles,
            Relayed: false));

        Assert.Equal(runsFiles, offer.RunsFiles);
    }

    [Fact]
    public void AScriptReachesTheCoreWithItsTabsDatabase()
    {
        var script = Mapping.TerminalScript(new TerminalScript("SELECT 1", "shop"));

        Assert.NotNull(script);
        Assert.Equal("SELECT 1", script.Sql);
        Assert.Equal("shop", script.Database);
        Assert.Null(script.Schema);
        Assert.Null(Mapping.TerminalScript(null));
    }

    [Fact]
    public void AScriptPrintsItsSizeAndNeverItsSql()
    {
        var open = new TerminalClientOpen(TerminalProbe.Options(), "/usr/bin/psql", "/tmp", Confirmed: true)
        {
            Script = new TerminalScript("SELECT 'secret'", "shop"),
        };

        Assert.DoesNotContain("secret", open.ToString(), StringComparison.Ordinal);
        Assert.Equal("TerminalScript { Length = 15, Database = shop }", open.Script.ToString());
    }

    [Fact]
    public void ARefusalNamesTheClientTheCoreNamed()
    {
        (Native.TerminalCliClient Native, TerminalClientName App)[] clients =
        [
            (Native.TerminalCliClient.Sqlite3, TerminalClientName.Sqlite3),
            (Native.TerminalCliClient.Mongosh, TerminalClientName.Mongosh),
            (Native.TerminalCliClient.ClickHouseClient, TerminalClientName.ClickHouseClient),
            (Native.TerminalCliClient.Sqlcmd, TerminalClientName.Sqlcmd),
            (Native.TerminalCliClient.SqlcmdUnidentified, TerminalClientName.SqlcmdUnidentified),
            (Native.TerminalCliClient.Sqlplus, TerminalClientName.Sqlplus),
        ];

        foreach (var (client, expected) in clients)
        {
            var failure = Mapping.TerminalFailure(new Native.TerminalFailureInfo(null, client, null));

            Assert.Equal(expected, failure.Client);
        }
    }
}
