using System.Text.Json.Serialization;
using TablePro.Interop;

namespace TablePro.App.Model;

// The team's query a tab edits, as the tab last took or saved it. A session keeps it with the tab.
public sealed record TeamQueryOrigin
{
    public required string TeamId { get; init; }

    public required string Id { get; init; }

    public string Name { get; init; } = string.Empty;

    // The person's own last save counts, sent or not, so the next one doesn't meet it as someone else's change.
    public string Query { get; init; } = string.Empty;

    public string? Keyword { get; init; }

    public string? FolderId { get; init; }

    public string? ConnectionId { get; init; }

    public long SortOrder { get; init; }

    // The last save is in conflict or was refused. The library shows its text all the same, so the tab says it isn't
    // saved, whatever the text.
    [JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingDefault)]
    public bool Unsettled { get; init; }

    // The text of a save whose end isn't known. Once the library shows it, it is this person's own and no one else's change.
    [JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingNull)]
    public string? Sent { get; init; }

    public static TeamQueryOrigin Of(TeamQuery query)
    {
        ArgumentNullException.ThrowIfNull(query);
        return new TeamQueryOrigin
        {
            TeamId = query.Team,
            Id = query.Id,
            Name = query.Name,
            Query = query.Sql,
            Keyword = query.Keyword,
            FolderId = query.FolderId,
            ConnectionId = query.ConnectionId,
            SortOrder = query.SortOrder,
        };
    }

    public bool Is(TeamQuery query)
    {
        ArgumentNullException.ThrowIfNull(query);
        return TeamId == query.Team && string.Equals(Id, query.Id, StringComparison.OrdinalIgnoreCase);
    }

    public TeamQueryEdit Edit() => new(Id, Name, Query, Keyword, FolderId, ConnectionId, SortOrder);

    public bool IsUnsaved(string text) => Unsettled || !SameText(Query, text);

    // What the tab becomes now that the team's query is current. Text is null where the person's own stays. Seen says the
    // person just chose between their text and the team's.
    public (TeamQueryOrigin Origin, string? Text) Following(TeamQuery current, string text, bool held, bool seen = false)
    {
        ArgumentNullException.ThrowIfNull(current);
        if (held)
        {
            return (this with { Unsettled = true }, null);
        }

        var next = Of(current);
        if (SameText(next.Query, text))
        {
            return (next, null);
        }

        // A conflict settled for the team's version was read, and their own save was theirs, so the next save starts from
        // what the team has.
        if ((Unsettled && seen) || (Sent is { } sent && SameText(next.Query, sent)))
        {
            return (next, null);
        }

        // An edit discarded elsewhere leaves the old start, so a teammate's newer text shows as a conflict and isn't
        // written over.
        var settled = this with { Unsettled = false };
        return settled.IsUnsaved(text) ? (settled, null) : (next, next.Query);
    }

    // The editor keeps a line break as one character, and the team's text may hold two.
    internal static bool SameText(string one, string other) =>
        one == other || one.ReplaceLineEndings("\n") == other.ReplaceLineEndings("\n");
}
