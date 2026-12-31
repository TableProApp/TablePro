using System.Text.Json.Nodes;
using System.Text.Json.Serialization;
using TablePro.Interop;

namespace TablePro.App.Model;

// What PostHog's person carries, under the keys the macOS and Linux apps set.
public sealed record UsagePerson(string AppVersion, string OsVersion, string Architecture, string Locale);

public sealed record UsageDataSetup(string? Key, string StateFile, UsagePerson Person)
{
    // PostHog's EU ingestion host, as every TablePro app sends to.
    public Uri Host { get; init; } = new("https://eu.i.posthog.com");
}

// What stays beside settings.json between launches.
public sealed record UsageDataState
{
    public string AnonymousId { get; set; } = string.Empty;

    // The account PostHog knows this install as, until a reset.
    public string? Identified { get; set; }

    public DateOnly? OpenedOn { get; set; }

    public IReadOnlyList<string> SentOnce { get; set; } = [];

    internal static UsageDataState Fresh() => new() { AnonymousId = NewId() };

    internal static string NewId() => Guid.NewGuid().ToString("D");
}

// The usage data of docs/decisions/0062-usage-data.md, with the events and rules of the macOS and Linux apps. Called on
// one thread; the sender works on its own.
public sealed class UsageData : IAsyncDisposable
{
    // Restored connections open first, so app_opened counts them; then it looks each hour for a new day.
    public static readonly TimeSpan OpenedDelay = TimeSpan.FromSeconds(10);
    public static readonly TimeSpan OpenedInterval = TimeSpan.FromHours(1);

    // How long quitting waits for what is still being sent.
    private static readonly TimeSpan ExitLimit = TimeSpan.FromSeconds(2);

    private readonly string _stateFile;
    private readonly UsagePerson _person;
    private readonly TimeProvider _time;
    private readonly PostHogSender _sender;
    private readonly HashSet<string> _gates = new(StringComparer.Ordinal);
    private UsageDataState _state;
    // Until the account has restored, a launch resets no identity it has not checked.
    private bool _accountKnown;
    private string? _account;
    private bool _signedIn;
    private string? _identifiedThisRun;

    private UsageData(string key, UsageDataSetup setup, HttpMessageHandler? handler, TimeProvider time)
    {
        _stateFile = setup.StateFile;
        _person = setup.Person;
        _time = time;
        _sender = new PostHogSender(key, setup.Host, handler);
        if (JsonFile.Read(_stateFile, ModelJson.Default.UsageDataState) is { AnonymousId.Length: > 0 } kept)
        {
            _state = kept with { SentOnce = kept.SentOnce ?? [] };
        }
        else
        {
            _state = UsageDataState.Fresh();
            Save();
        }
    }

    public bool IsSharing { get; private set; }

    // Null without a project key, which only a release build has: there is then nothing to send and nothing to switch.
    public static UsageData? Create(UsageDataSetup setup, HttpMessageHandler? handler = null, TimeProvider? time = null)
    {
        ArgumentNullException.ThrowIfNull(setup);
        return setup.Key?.Trim() is { Length: > 0 } key
            ? new UsageData(key, setup, handler, time ?? TimeProvider.System)
            : null;
    }

    // Off stops everything at once and drops what waits, the $identify too, so on again sends that again.
    public void SetSharing(bool sharing)
    {
        if (sharing == IsSharing)
        {
            return;
        }

        IsSharing = sharing;
        _sender.SetOpen(sharing);
        if (sharing)
        {
            Reconcile();
        }
        else
        {
            _identifiedThisRun = null;
        }
    }

    // Each status once the account has restored. An account on a company server is never a PostHog person.
    public void FollowAccount(AccountStatus status, bool isProduction)
    {
        ArgumentNullException.ThrowIfNull(status);
        if (status.State == AccountState.SignedIn)
        {
            _signedIn = true;
            // No ID until the server names the account, as over the device limit: the identity kept then stands.
            if (isProduction && status.AccountId is null)
            {
                return;
            }

            _account = isProduction ? status.AccountId : null;
        }
        else
        {
            // Only the person's own sign-out goes out as the account; one the server ended may be of a deleted account.
            if (_signedIn && status.SignedOutBy == SignOutCause.Requested)
            {
                Capture("signed_out");
            }

            _signedIn = false;
            _account = null;
        }

        _accountKnown = true;
        Reconcile();
    }

    // After FollowAccount has the account, so the event goes out as it.
    public void SignedIn() => Capture("signed_in", ("method", "interactive"));

    // Once a local day. The engines of the open connections, one for each.
    public void AppOpened(IReadOnlyCollection<string> engineIds)
    {
        ArgumentNullException.ThrowIfNull(engineIds);
        var today = DateOnly.FromDateTime(_time.GetLocalNow().DateTime);
        if (!IsSharing || _state.OpenedOn == today)
        {
            return;
        }

        _state = _state with { OpenedOn = today };
        Save();
        var types = engineIds.Select(DatabaseType).Distinct(StringComparer.Ordinal).Order(StringComparer.Ordinal);
        Capture(
            "app_opened",
            ("database_types", new JsonArray([.. types.Select(type => (JsonNode)JsonValue.Create(type))])),
            ("connection_count", engineIds.Count));
    }

    public void ConnectionAttempted(string engineId) => CaptureOnce("connection_attempted", engineId);

    public void ConnectionSucceeded(string engineId) => CaptureOnce("connection_succeeded", engineId);

    public void QueryExecuted(string engineId) => CaptureOnce("first_query_executed", engineId);

    // Once per feature and launch.
    public void FeatureGateShown(string feature, FeatureAccess access)
    {
        ArgumentNullException.ThrowIfNull(feature);
        if (_gates.Add(feature))
        {
            Capture("feature_gate_shown", ("feature", feature), ("reason", Reason(access)));
        }
    }

    // Source is the core's code for the place the link was clicked.
    public void UpgradeClicked(string source) => Capture("upgrade_clicked", ("source", source));

    // No properties: the count of days used stays on this computer.
    public void SupportAskShown() => Capture("support_ask_shown");

    // Answer is the core's code for it.
    public void SupportAskAnswered(string answer) => Capture("support_ask_answered", ("answer", answer));

    public ValueTask DisposeAsync() => _sender.CloseAsync(ExitLimit);

    // macOS's names, so a breakdown by type reads the same from every app; an engine without one there goes by its ID.
    internal static string DatabaseType(string engineId) => engineId switch
    {
        "bigquery" => "BigQuery",
        "bigtable" => "Bigtable",
        "cassandra" => "Cassandra",
        "clickhouse" => "ClickHouse",
        "cloudflared1" => "Cloudflare D1",
        "cloudflarer2sql" => "Cloudflare R2 SQL",
        "duckdb" => "DuckDB",
        "elasticsearch" => "Elasticsearch",
        "etcd" => "etcd",
        "firestore" => "Firestore",
        "hana" => "SAP HANA",
        "influxdb" => "InfluxDB",
        "kafka" => "Apache Kafka",
        "kingbasees" => "KingbaseES",
        "libsql" => "libSQL",
        "memcached" => "Memcached",
        "mongodb" => "MongoDB",
        "mssql" => "SQL Server",
        "mysql" => "MySQL",
        "neo4j" => "Neo4j",
        "oracle" => "Oracle",
        "postgres" => "PostgreSQL",
        "qdrant" => "Qdrant",
        "redis" => "Redis",
        "snowflake" => "Snowflake",
        "spanner" => "Spanner",
        "sqlite" => "SQLite",
        "starrocks" => "StarRocks",
        "surrealdb" => "SurrealDB",
        "trino" => "Trino",
        "typesense" => "Typesense",
        "weaviate" => "Weaviate",
        _ => engineId,
    };

    private static string Reason(FeatureAccess access) => access switch
    {
        FeatureAccess.Available => "available",
        FeatureAccess.SignedOut => "signed_out",
        FeatureAccess.NotIncluded => "not_included",
        FeatureAccess.Expired => "expired",
        FeatureAccess.DeviceLimitReached => "device_limit_reached",
        _ => "refresh_failed",
    };

    // While sharing, PostHog's person follows the account: a new anonymous ID when it changed, an $identify once a run.
    private void Reconcile()
    {
        if (!IsSharing || !_accountKnown)
        {
            return;
        }

        if (_state.Identified is { } identified && identified != _account)
        {
            _state = _state with { Identified = null, AnonymousId = UsageDataState.NewId() };
            _identifiedThisRun = null;
            Save();
        }

        if (_account is not { } account || _identifiedThisRun == account)
        {
            return;
        }

        _identifiedThisRun = account;
        if (_state.Identified != account)
        {
            _state = _state with { Identified = account };
            Save();
        }

        Send("$identify", account, new JsonObject
        {
            ["$anon_distinct_id"] = _state.AnonymousId,
            ["$set"] = new JsonObject
            {
                ["app_version"] = _person.AppVersion,
                ["os_version"] = _person.OsVersion,
                ["architecture"] = _person.Architecture,
                ["locale"] = _person.Locale,
            },
        });
    }

    // As on macOS, the first one counts whether it went out or sharing was off.
    private void CaptureOnce(string name, string engineId)
    {
        ArgumentNullException.ThrowIfNull(engineId);
        if (_state.SentOnce.Contains(name, StringComparer.Ordinal))
        {
            return;
        }

        _state = _state with { SentOnce = [.. _state.SentOnce, name] };
        Save();
        Capture(name, ("database_type", DatabaseType(engineId)));
    }

    private void Capture(string name, params ReadOnlySpan<(string Key, JsonNode Value)> properties)
    {
        if (!IsSharing)
        {
            return;
        }

        var all = new JsonObject();
        foreach (var (key, value) in properties)
        {
            all[key] = value;
        }

        if (_state.Identified is null)
        {
            // An anonymous event makes no person.
            all["$process_person_profile"] = false;
        }

        Send(name, _state.Identified ?? _state.AnonymousId, all);
    }

    private void Send(string name, string distinctId, JsonObject properties)
    {
        properties["$lib"] = "tablepro-windows";
        properties["$lib_version"] = _person.AppVersion;
        properties["$app_version"] = _person.AppVersion;
        properties["$os"] = "Windows";
        properties["$os_version"] = _person.OsVersion;
        _sender.Enqueue(name, distinctId, properties, _time.GetUtcNow());
    }

    private void Save()
    {
        try
        {
            JsonFile.Write(_stateFile, _state, ModelJson.Default.UsageDataState);
        }
        catch (Exception exception) when (exception is IOException or UnauthorizedAccessException)
        {
            // This run keeps it in memory, and the next change writes it again.
        }
    }
}
