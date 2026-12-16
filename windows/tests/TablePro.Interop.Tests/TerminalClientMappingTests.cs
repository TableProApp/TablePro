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
            Relayed: relayed));

        Assert.Equal((TerminalRoute.SshTunnel, relayed), (offer.Route, offer.Relayed));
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
