using System.Text.Json;
using System.Text.Json.Nodes;
using TablePro.Interop;

namespace TablePro.App.Model;

// What the person reads before a restore, besides what it changes.
public enum RestoreNote
{
    AsksPassword,
    UnsentEditGivesWay,
    AnswersReview,
}

// What follows an answer of the core about an item's history, besides its text.
public enum HistoryStep
{
    None,

    // The access is read again, and with none left the history closes.
    AccessAgain,
    LoadAgain,
    Review,
    Conflict,
    SignIn,
    ApproveDevice,
}

public static class ItemVersions
{
    public static HistoryStep Next(string code) => code switch
    {
        "sync.not_found" or "sync.vault_role_required" or TeamLibraryModel.NotWritable => HistoryStep.AccessAgain,
        "sync.changed" or TeamLibraryModel.ItemGone => HistoryStep.LoadAgain,
        "sync.team_library.needs_approval" => HistoryStep.Review,
        TeamLibraryModel.InConflict => HistoryStep.Conflict,
        "sync.interactive_sign_in_required" => HistoryStep.SignIn,
        "sync.device_not_approved" => HistoryStep.ApproveDevice,
        _ => HistoryStep.None,
    };

    public static HistoryStep Next(TeamPublishOutcome outcome, CoreError? refused) => (outcome, refused) switch
    {
        (_, { } error) => Next(error.Code),
        (TeamPublishOutcome.Conflicts, _) => HistoryStep.Conflict,
        (TeamPublishOutcome.NotWritable, _) => HistoryStep.AccessAgain,
        _ => HistoryStep.None,
    };

    // Whether the vault already has the item like this, which an old copy of it can't say.
    public static bool IsCurrent(ItemHistoryRead read, ItemVersion version)
    {
        ArgumentNullException.ThrowIfNull(read);
        ArgumentNullException.ThrowIfNull(version);
        return read is { MayBeOld: false, History.Current: { } current } && version.Item is { } item
            && Alike(current, Restored(current, item));
    }

    // Where the version the person looked at stands in a list read again, which may have a new one on top.
    public static int Place(ItemHistory history, string? digest, int before)
    {
        ArgumentNullException.ThrowIfNull(history);
        var versions = history.Versions;
        var at = Math.Clamp(before, 0, Math.Max(0, versions.Count - 1));
        if (digest is null || versions.Count == 0 || versions[at].Digest == digest)
        {
            return at;
        }

        for (var index = 0; index < versions.Count; index++)
        {
            if (versions[index].Digest == digest)
            {
                return index;
            }
        }

        return at;
    }

    // Whether the question the person answered would read otherwise now.
    public static bool Moved(ItemHistoryRead shown, ItemHistoryRead now, string digest)
    {
        ArgumentNullException.ThrowIfNull(shown);
        ArgumentNullException.ThrowIfNull(now);
        bool AsksPassword(ItemHistoryRead read) =>
            read.History.Versions.Any(version => version.Digest == digest && version.AsksPassword);
        var same = (shown.History.Current, now.History.Current) switch
        {
            ({ } before, { } after) => Alike(before, after),
            (null, null) => true,
            _ => false,
        };
        return !same || (now.History.UnsentEdit && !shown.History.UnsentEdit)
            || (AsksPassword(now) && !AsksPassword(shown));
    }

    public static bool CanRestore(ItemHistoryRead read, ItemVersion version)
    {
        ArgumentNullException.ThrowIfNull(version);
        return version is { State: ItemVersionState.Readable, Digest: not null } && !IsCurrent(read, version);
    }

    // A deleted item comes back whole, and so reads a connection this computer has no copy of: there is no address here
    // to tell the new one from.
    public static bool ShowsWhole(ItemHistoryRead read, TeamItem version)
    {
        ArgumentNullException.ThrowIfNull(read);
        ArgumentNullException.ThrowIfNull(version);
        return read.History.Current is null || (version.Kind == TeamItemKind.Connection && read.Local is null);
    }

    // The rows of the approval review, so a restore asks about a connection in the same words and leaves out nothing it
    // would ask about. NameOf gives a folder's or a connection's name by its id. EveryField, as the restore question
    // asks: what a connection's version sets shows whether it changes or not.
    public static IReadOnlyList<ApprovalRow> Rows(
        ItemHistoryRead read,
        TeamItem version,
        ApprovalLookup lookup,
        Func<TeamItemRef, string?> nameOf,
        bool everyField = false)
    {
        ArgumentNullException.ThrowIfNull(nameOf);
        var whole = ShowsWhole(read, version);
        var rows = SyncApprovalItems.Compare(
            Kind(version.Kind),
            whole ? null : read.History.Current?.FieldsJson,
            whole ? version.FieldsJson : Restored(read.History.Current, version).FieldsJson,
            lookup,
            everyField && version.Kind == TeamItemKind.Connection);
        return version.Kind == TeamItemKind.Connection
            ? rows
            : [.. rows.Where(row => !whole || row.Id != "/sort_order").Select(row => Named(row, nameOf))];
    }

    public static IReadOnlyList<RestoreNote> Notes(
        ItemHistoryRead read,
        ItemVersion version,
        string vault,
        IReadOnlyList<RecordApproval> waiting)
    {
        ArgumentNullException.ThrowIfNull(read);
        ArgumentNullException.ThrowIfNull(version);
        ArgumentNullException.ThrowIfNull(waiting);
        var notes = new List<RestoreNote>();
        if (version.AsksPassword)
        {
            notes.Add(RestoreNote.AsksPassword);
        }

        if (read.History.UnsentEdit)
        {
            notes.Add(RestoreNote.UnsentEditGivesWay);
        }

        // A value refused earlier is in no list, and only tells this computer's copy from the vault's. An unsent edit
        // does too, and has its own note.
        var differs = read is { Local: { } local, History: { UnsentEdit: false, Current: { } current } }
            && SyncApprovalItems.Compare(Kind(current.Kind), current.FieldsJson, local.FieldsJson, ApprovalLookup.None)
                .Any(row => !NeverComesHere(row.Id));
        if (version.Item is { } item && (differs || waiting.Any(approval => approval.Record.Scope == vault
            && approval.Record.Kind == Kind(item.Kind)
            && string.Equals(approval.Record.RecordId, item.Id, StringComparison.OrdinalIgnoreCase))))
        {
            notes.Add(RestoreNote.AnswersReview);
        }

        return notes;
    }

    public static string? Name(TeamItem? item)
    {
        if (item is null)
        {
            return null;
        }

        try
        {
            using var document = JsonDocument.Parse(item.FieldsJson);
            return document.RootElement.ValueKind == JsonValueKind.Object
                && document.RootElement.TryGetProperty("name", out var name) && name.ValueKind == JsonValueKind.String
                ? SyncApprovalItems.Title(name.GetString())
                : null;
        }
        catch (JsonException)
        {
            return null;
        }
    }

    // What a team's copy may hold and no computer takes from it.
    private static bool NeverComesHere(string member) =>
        member is "/startupCommands" or "/localOnly" or "/tunnelCommand/command" or "/tunnelCommand/executablePath";

    // A restore leaves what this build doesn't know as the vault has it, where the version has nothing to say of it.
    private static TeamItem Restored(TeamItem? current, TeamItem version)
    {
        if (Members(current?.FieldsJson) is not { } held || Members(version.FieldsJson) is not { } fields)
        {
            return version;
        }

        var known = KnownMembers(version.Kind);
        var kept = held.Where(member => !known.Contains(member.Key) && !fields.ContainsKey(member.Key)).ToList();
        foreach (var (name, value) in kept)
        {
            fields[name] = value?.DeepClone();
        }

        return kept.Count == 0 ? version : version with { FieldsJson = fields.ToJsonString() };
    }

    private static JsonObject? Members(string? fields)
    {
        try
        {
            return fields is null ? null : JsonNode.Parse(fields) as JsonObject;
        }
        catch (JsonException)
        {
            return null;
        }
    }

    // The members the core's schema names (tablepro-records, schema/team.rs).
    public static IReadOnlyList<string> KnownMembers(TeamItemKind kind) => kind switch
    {
        TeamItemKind.Connection =>
        [
            "name", "type", "host", "port", "database", "username", "sshConfig", "sslConfig", "color", "iconName",
            "sshProfileId", "safeModeLevel", "aiPolicy", "connectTimeoutSeconds", "queryTimeoutSeconds",
            "additionalFields", "redisDatabase", "tunnelCommand", "startupCommands", "localOnly",
        ],
        TeamItemKind.Folder => ["name", "parent_client_id", "sort_order"],
        _ => ["name", "query", "keyword", "folder_client_id", "connection_client_id", "sort_order"],
    };

    private static bool Alike(TeamItem one, TeamItem other) =>
        SyncApprovalItems.Compare(Kind(one.Kind), one.FieldsJson, other.FieldsJson, ApprovalLookup.None).Count == 0;

    private static string Kind(TeamItemKind kind) => kind switch
    {
        TeamItemKind.Connection => "library_connection",
        TeamItemKind.Folder => "library_folder",
        _ => "library_query",
    };

    private static ApprovalRow Named(ApprovalRow row, Func<TeamItemRef, string?> nameOf)
    {
        TeamItemKind? kind = row.Id switch
        {
            "/folder_client_id" or "/parent_client_id" => TeamItemKind.Folder,
            "/connection_client_id" => TeamItemKind.Connection,
            _ => null,
        };
        if (kind is not { } of)
        {
            return row;
        }

        // An item whose folder is gone comes back at the top level; a connection's id stays as the query keeps it.
        ApprovalValue Shown(ApprovalValue value) => value is not ApprovalValue.Text { Value: var id }
            ? value
            : nameOf(new TeamItemRef(of, id)) is { } name
                ? new ApprovalValue.Text(SyncApprovalItems.Visible(name))
                : of == TeamItemKind.Folder ? new ApprovalValue.Word(ApprovalWord.NotSet) : value;
        var from = row.From is { } old ? Shown(old) : null;
        var to = Shown(row.To);
        return row with { From = from, To = to, ChangedOutOfSight = from is not null && from == to };
    }
}
