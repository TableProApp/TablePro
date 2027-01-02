using TablePro.Interop;

namespace TablePro.App.Model;

public sealed record EngineSection(EngineCategory Category, IReadOnlyList<DatabaseEngine> Engines);

// Families in the core's order, as the macOS app lists them.
public static class EngineCatalog
{
    public const string MySqlId = "mysql";
    public const string MariaDbId = "mariadb";
    public const string MariaDbRecordedType = "MariaDB";

    // MariaDB shares the MySQL driver, so the chooser lists it beside MySQL as its own entry.
    public static IReadOnlyList<DatabaseEngine> WithAliases(IReadOnlyList<DatabaseEngine> engines)
    {
        ArgumentNullException.ThrowIfNull(engines);
        if (engines.Any(engine => string.Equals(engine.Id, MariaDbId, StringComparison.OrdinalIgnoreCase)))
        {
            return engines;
        }

        var mysql = engines.FirstOrDefault(engine =>
            string.Equals(engine.Id, MySqlId, StringComparison.OrdinalIgnoreCase));
        if (mysql is null)
        {
            return engines;
        }

        var mariaDb = mysql with { Id = MariaDbId, DisplayName = MariaDbRecordedType };
        return [.. engines, mariaDb];
    }

    public static string DisplayId(string engineId, string? recordedType) =>
        string.Equals(engineId, MySqlId, StringComparison.OrdinalIgnoreCase)
        && string.Equals(recordedType, MariaDbRecordedType, StringComparison.OrdinalIgnoreCase)
            ? MariaDbId
            : engineId;

    public static string? DisplayName(string engineId, string? recordedType) =>
        DisplayId(engineId, recordedType) == MariaDbId ? MariaDbRecordedType : null;

    public static string DriverId(string displayEngineId) =>
        string.Equals(displayEngineId, MariaDbId, StringComparison.OrdinalIgnoreCase) ? MySqlId : displayEngineId;

    public static string? RecordedTypeFor(string displayEngineId) =>
        string.Equals(displayEngineId, MariaDbId, StringComparison.OrdinalIgnoreCase) ? MariaDbRecordedType : null;

    public static string? RecordedTypeForUrl(string? url) =>
        url is not null && url.TrimStart().StartsWith("mariadb://", StringComparison.OrdinalIgnoreCase)
            ? MariaDbRecordedType
            : null;

    public static IReadOnlyList<EngineSection> Sections(IEnumerable<DatabaseEngine> engines, string? query)
    {
        ArgumentNullException.ThrowIfNull(engines);
        var text = query?.Trim() ?? string.Empty;
        return
        [
            .. engines
                .Where(engine => engine.DisplayName.Contains(text, StringComparison.CurrentCultureIgnoreCase))
                .GroupBy(engine => engine.Category)
                .OrderBy(group => group.Key)
                .Select(group => new EngineSection(
                    group.Key,
                    [.. group.OrderBy(engine => engine.DisplayName, StringComparer.CurrentCulture)])),
        ];
    }
}
