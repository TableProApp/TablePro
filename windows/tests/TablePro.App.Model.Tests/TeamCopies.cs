using System.Text.Json;
using TablePro.Interop;
using Native = TablePro.Interop.Native;

namespace TablePro.App.Model.Tests;

// A team's copy of a connection as the core hands one over: its record, and the fields the team stores.
internal static class TeamCopies
{
    public static TeamConnectionCopy Copy(
        string id,
        string name,
        string host = "db.internal",
        int port = 5432,
        string user = "app") =>
        new(
            new Native.LibraryConnectionRecord(
                Mapping.Record(new SavedConnection(Guid.Parse(id), name, "postgres", host, port, "shop", user, TlsSettings.Disabled)),
                new Native.ConnectionDetailsRecord(null, null, [], null, null, null, null, null, []),
                new Native.DeviceSettingsRecord(false, false, "team", null, null, null, null, null)),
            JsonSerializer.Serialize(new Dictionary<string, object>
            {
                ["name"] = name,
                ["type"] = "PostgreSQL",
                ["host"] = host,
                ["port"] = port,
                ["database"] = "shop",
                ["username"] = user,
            }));

    public static TeamItem Item(TeamConnectionCopy copy, string? by = null, DateTimeOffset? at = null) =>
        new(TeamItemKind.Connection, copy.Connection.Id!.Value.ToString().ToUpperInvariant(), "{}", by, at, copy);
}
