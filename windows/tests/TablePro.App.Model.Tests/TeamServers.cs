using System.Text.Json.Nodes;
using TablePro.Interop;

namespace TablePro.App.Model.Tests;

// What the core answers for the copies these cases hold; TeamCopyServerTests asks the core itself.
internal static class TeamServers
{
    public static TeamCopyServer? Open(string fields)
    {
        var copy = JsonNode.Parse(fields)!.AsObject();
        var type = Text(copy["type"]) ?? string.Empty;
        var driver = copy["additionalFields"] as JsonObject ?? [];
        var host = Text(copy["host"])?.Trim() ?? string.Empty;
        var port = copy["port"] is JsonValue number ? (int)number : 0;
        var tls = copy["sslConfig"] is not JsonObject settings ? TlsMode.Disable : Text(settings["mode"]) switch
        {
            "Disabled" => TlsMode.Disable,
            "Preferred" => type switch
            {
                "PostgreSQL" => TlsMode.Prefer,
                "Oracle" => TlsMode.Disable,
                _ => TlsMode.Require,
            },
            "Required" => TlsMode.Require,
            "Verify CA" => TlsMode.VerifyCa,
            _ => TlsMode.VerifyFull,
        };
        var user = Text(copy["username"]) ?? string.Empty;
        string? refused = null;
        if (type is "libSQL" or "Turso")
        {
            var tunnelled = copy["sshConfig"]?["enabled"]?.GetValueKind() == System.Text.Json.JsonValueKind.True;
            var url = Text(driver["databaseUrl"]) is { Length: > 0 } given ? new Uri(given) : null;
            (host, tls) = url is null
                ? (host, tunnelled ? tls : TlsMode.VerifyFull)
                : (url.Host, url.Scheme == "http" ? TlsMode.Disable : TlsMode.VerifyFull);
        }

        if (Text(driver["kafkaSecurityProtocol"]) is { } protocol)
        {
            tls = protocol.EndsWith("SSL", StringComparison.Ordinal) ? TlsMode.VerifyFull : TlsMode.Disable;
            user = protocol.StartsWith("SASL", StringComparison.Ordinal) ? user : string.Empty;
            refused = Text(driver["kafkaSaslMechanism"]) == "SCRAM-SHA-512" ? "config.kafka_scram_unsupported" : null;
        }

        var list = Text(driver["mongoUseSrv"]) == "true";
        return new TeamCopyServer(
            host.Length == 0 ? "localhost" : host,
            port,
            list && tls == TlsMode.Disable ? TlsMode.Require : tls,
            user,
            list,
            refused);
    }

    private static string? Text(JsonNode? value) =>
        value is JsonValue given && given.TryGetValue<string>(out var text) ? text : null;
}
