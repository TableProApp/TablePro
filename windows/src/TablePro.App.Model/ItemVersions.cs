using System.Text.Json;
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

    // Whether the vault already has the item like this.
    public static bool IsCurrent(ItemHistoryRead read, ItemVersion version)
    {
        ArgumentNullException.ThrowIfNull(read);
        ArgumentNullException.ThrowIfNull(version);
        return read.History.Current is { } current && version.Item is { } item
            && SyncApprovalItems.Compare(Kind(item.Kind), current.FieldsJson, item.FieldsJson, ApprovalLookup.None).Count == 0;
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
    // would ask about. NameOf gives a folder's or a connection's name by its id.
    public static IReadOnlyList<ApprovalRow> Rows(
        ItemHistoryRead read,
        TeamItem version,
        ApprovalLookup lookup,
        Func<TeamItemRef, string?> nameOf)
    {
        ArgumentNullException.ThrowIfNull(nameOf);
        var whole = ShowsWhole(read, version);
        var rows = SyncApprovalItems.Compare(
            Kind(version.Kind), whole ? null : read.History.Current?.FieldsJson, version.FieldsJson, lookup);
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

        if (version.Item is { } item && waiting.Any(approval => approval.Record.Scope == vault
            && approval.Record.Kind == Kind(item.Kind)
            && string.Equals(approval.Record.RecordId, item.Id, StringComparison.OrdinalIgnoreCase)))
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
                && name.GetString()?.Trim() is { Length: > 0 } text
                ? SyncApprovalItems.Visible(text)
                : null;
        }
        catch (JsonException)
        {
            return null;
        }
    }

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
