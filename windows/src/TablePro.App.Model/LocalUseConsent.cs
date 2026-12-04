using TablePro.Interop;

namespace TablePro.App.Model;

public sealed record LocalUseApprovalFile
{
    // Connection id, then destination, then the sorted uses approved there.
    public Dictionary<string, Dictionary<string, List<string>>> Approvals { get; set; } = [];
}

// What a team row would use of this computer at one destination, approved by the person, as the macOS app's
// ConnectionApprovalStore keeps localCredentials. Kept in the data folder, never synced. A new use or another
// destination asks again; there is no trust on first use. A damaged file approves nothing.
public sealed class LocalUseApprovals
{
    private readonly string _path;
    private readonly Lock _lock = new();
    private Dictionary<string, Dictionary<string, List<string>>>? _approvals;

    public LocalUseApprovals(string path)
    {
        ArgumentException.ThrowIfNullOrEmpty(path);
        _path = path;
    }

    // Each use as the approval names it, with the server it signs in to.
    public static string Key(LocalUse use) => use switch
    {
        LocalUse.SshAgent agent => "ssh.agent@" + Server(agent.Host, agent.Port),
        LocalUse.SshKeyFile key => "ssh.key=" + key.Path + "@" + Server(key.Host, key.Port),
        LocalUse.SshDefaultKeys keys => "ssh.default_keys@" + Server(keys.Host, keys.Port),
        LocalUse.SshProfile profile => "ssh.profile=" + profile.Id,
        LocalUse.File file => "file=" + file.Path,
        _ => throw new ArgumentOutOfRangeException(nameof(use)),
    };

    public bool IsApproved(string connection, string destination, IReadOnlyCollection<LocalUse> uses)
    {
        ArgumentException.ThrowIfNullOrEmpty(connection);
        ArgumentException.ThrowIfNullOrEmpty(destination);
        ArgumentNullException.ThrowIfNull(uses);
        if (uses.Count == 0)
        {
            return true;
        }

        lock (_lock)
        {
            return Approvals().GetValueOrDefault(Id(connection))?.GetValueOrDefault(destination) is { } approved
                && uses.All(use => approved.Contains(Key(use), StringComparer.Ordinal));
        }
    }

    public void Approve(string connection, string destination, IReadOnlyCollection<LocalUse> uses)
    {
        ArgumentException.ThrowIfNullOrEmpty(connection);
        ArgumentException.ThrowIfNullOrEmpty(destination);
        ArgumentNullException.ThrowIfNull(uses);
        if (uses.Count == 0)
        {
            return;
        }

        lock (_lock)
        {
            var approvals = Approvals();
            if (!approvals.TryGetValue(Id(connection), out var destinations))
            {
                destinations = new Dictionary<string, List<string>>(StringComparer.Ordinal);
                approvals[Id(connection)] = destinations;
            }

            destinations[destination] =
            [
                .. (destinations.GetValueOrDefault(destination) ?? []).Concat(uses.Select(Key))
                    .Distinct(StringComparer.Ordinal)
                    .Order(StringComparer.Ordinal),
            ];
            Write(approvals);
        }
    }

    // A row deleted from its team, or a team this account left, takes its approvals with it.
    public void Retain(IReadOnlyCollection<string> connections)
    {
        ArgumentNullException.ThrowIfNull(connections);
        var kept = connections.Select(Id).ToHashSet(StringComparer.Ordinal);
        lock (_lock)
        {
            var approvals = Approvals();
            var gone = approvals.Keys.Where(id => !kept.Contains(id)).ToList();
            if (gone.Count == 0)
            {
                return;
            }

            foreach (var id in gone)
            {
                approvals.Remove(id);
            }

            Write(approvals);
        }
    }

    private static string Server(string host, int port) => host + ":" + port.ToString(System.Globalization.CultureInfo.InvariantCulture);

    // The team stores ids byte for byte and matches them without case.
    private static string Id(string connection) => connection.ToLowerInvariant();

    private Dictionary<string, Dictionary<string, List<string>>> Approvals() =>
        _approvals ??= new Dictionary<string, Dictionary<string, List<string>>>(
            (JsonFile.Read(_path, ModelJson.Default.LocalUseApprovalFile)?.Approvals ?? [])
                .Where(entry => entry.Value is not null)
                .ToDictionary(
                    entry => entry.Key,
                    entry => new Dictionary<string, List<string>>(
                        entry.Value.Where(pair => pair.Value is not null), StringComparer.Ordinal)),
            StringComparer.Ordinal);

    // A file another program holds keeps the approval for this run, and the next one asks again.
    private void Write(Dictionary<string, Dictionary<string, List<string>>> approvals)
    {
        try
        {
            JsonFile.Write(_path, new LocalUseApprovalFile { Approvals = approvals }, ModelJson.Default.LocalUseApprovalFile);
        }
        catch (Exception exception) when (exception is IOException or UnauthorizedAccessException)
        {
        }
    }
}

// The question before a team row's first connect that would sign in with this computer's own credentials; Connection
// is the team's copy, which names the server it signs in to.
public sealed record LocalUseQuestion(SavedConnection Connection, IReadOnlyList<LocalUse> Uses);

public enum LocalUseAnswer
{
    Connect,
    Cancel,
}

// Only a connect the person starts asks; a restore or a reconnect refuses an unapproved row with
// LocalUseConsent.NeedsPerson, as the macOS app's needsPerson does.
public sealed class LocalUseConsent
{
    private readonly LocalUseApprovals _approvals;

    public LocalUseConsent(LocalUseApprovals approvals)
    {
        ArgumentNullException.ThrowIfNull(approvals);
        _approvals = approvals;
    }

    public static CoreError NeedsPerson { get; } = new(
        "app.local_use.needs_person",
        ["app.local_use.needs_person"],
        "a row that signs in with this computer's credentials waits for the person to connect it",
        null,
        null);

    public static CoreError Declined { get; } = new(
        "app.local_use.declined",
        ["app.local_use.declined"],
        "signing in with this computer's credentials was not approved",
        null,
        null);

    // Null when the connect may go on; else why not. Uses reads what the row uses now, so a change while the
    // question was open asks again about what changed.
    public async Task<CoreError?> CheckAsync(
        TeamConnectionRow row,
        Func<IReadOnlyList<LocalUse>> uses,
        bool byPerson,
        Func<LocalUseQuestion, Task<LocalUseAnswer>> ask)
    {
        ArgumentNullException.ThrowIfNull(row);
        ArgumentNullException.ThrowIfNull(uses);
        ArgumentNullException.ThrowIfNull(ask);
        var destination = TeamConnections.Destination(row);
        var asked = uses();
        while (!_approvals.IsApproved(row.Id, destination, asked))
        {
            if (!byPerson)
            {
                return NeedsPerson;
            }

            if (await ask(new LocalUseQuestion(row.Connection, asked)).ConfigureAwait(true) != LocalUseAnswer.Connect)
            {
                return Declined;
            }

            var now = uses();
            if (!now.ToHashSet().SetEquals(asked))
            {
                asked = now;
                continue;
            }

            _approvals.Approve(row.Id, destination, asked);
        }

        return null;
    }
}
