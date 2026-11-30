using System.Text.Json;
using System.Text.Json.Nodes;
using System.Text.Json.Serialization;

namespace TablePro.App.Model;

// One value a pull sent and what this PC held right after it, as JSON text; Held is null when it held nothing.
public sealed record KeptValue(string Sent, string? Held);

public sealed record KeptEntry
{
    // A category this build does not name, kept whole.
    public KeptValue? Document { get; init; }

    // Options this build does not hold as sent: one a newer build added, or a value Normalized clamps.
    public Dictionary<string, KeptValue>? Options { get; init; }
}

// Sent back as pulled until an edit here, so the diff never reads it as an edit (core 0066, macOS HostSettingsKept).
public sealed class SettingsKept
{
    public Dictionary<string, KeptEntry> Entries { get; init; } = new(StringComparer.Ordinal);

    // The build that last offered the kept values to settings.json; a newer one may read them.
    public string? TriedBuild { get; set; }

    [JsonIgnore]
    public long Bytes => Entries.Sum(entry => entry.Key.Length + Size(entry.Value));

    public SettingsKept Copy() => new()
    {
        Entries = new Dictionary<string, KeptEntry>(Entries, StringComparer.Ordinal),
        TriedBuild = TriedBuild,
    };

    public bool SameAs(SettingsKept other)
    {
        ArgumentNullException.ThrowIfNull(other);
        return TriedBuild == other.TriedBuild
            && Entries.Count == other.Entries.Count
            && Entries.All(entry => other.Entries.TryGetValue(entry.Key, out var kept) && Same(entry.Value, kept));
    }

    // After a pull wrote `sent` to a named category and settings.json held `held`.
    public void RecordOptions(string category, JsonObject sent, JsonObject held)
    {
        ArgumentNullException.ThrowIfNull(sent);
        ArgumentNullException.ThrowIfNull(held);
        var kept = new Dictionary<string, KeptValue>(StringComparer.Ordinal);
        foreach (var (key, value) in sent)
        {
            var heldValue = held[key];
            if (!JsonNode.DeepEquals(value, heldValue))
            {
                kept[key] = new KeptValue(Text(value), heldValue is null ? null : Text(heldValue));
            }
        }

        Set(category, kept.Count == 0 ? null : new KeptEntry { Options = kept });
    }

    public void RecordDocument(string category, JsonNode? sent, JsonNode? held) =>
        Set(category, JsonNode.DeepEquals(sent, held)
            ? null
            : new KeptEntry { Document = new KeptValue(Text(sent), held is null ? null : Text(held)) });

    // The document to report for a category whose store holds `local`, null when it holds none.
    public JsonNode? Report(string category, JsonNode? local)
    {
        if (!Entries.TryGetValue(category, out var entry))
        {
            return local;
        }

        if (entry.Document is { } document)
        {
            if (!JsonNode.DeepEquals(local, Parse(document.Held)))
            {
                Entries.Remove(category);
                return local;
            }

            return Parse(document.Sent);
        }

        if (local is not JsonObject options || entry.Options is not { } kept)
        {
            Entries.Remove(category);
            return local;
        }

        var reported = (JsonObject)options.DeepClone();
        var still = new Dictionary<string, KeptValue>(StringComparer.Ordinal);
        foreach (var (key, value) in kept)
        {
            if (JsonNode.DeepEquals(reported[key], Parse(value.Held)))
            {
                reported[key] = Parse(value.Sent);
                still[key] = value;
            }
        }

        Set(category, still.Count == 0 ? null : entry with { Options = still });
        return reported;
    }

    public void Forget(string category) => Entries.Remove(category);

    // An edit here ends what was kept for each option it changed, even one set back before the next read.
    public void Edited(string category, IReadOnlyList<string> options)
    {
        ArgumentNullException.ThrowIfNull(options);
        if (options.Count == 0 || !Entries.TryGetValue(category, out var entry))
        {
            return;
        }

        if (entry.Options is not { } kept)
        {
            Entries.Remove(category);
            return;
        }

        var still = kept.Where(option => !options.Contains(option.Key, StringComparer.Ordinal))
            .ToDictionary(option => option.Key, option => option.Value, StringComparer.Ordinal);
        Set(category, still.Count == 0 ? null : entry with { Options = still });
    }

    private void Set(string category, KeptEntry? entry)
    {
        if (entry is null)
        {
            Entries.Remove(category);
        }
        else
        {
            Entries[category] = entry;
        }
    }

    private static string Text(JsonNode? node) => node?.ToJsonString() ?? "null";

    private static JsonNode? Parse(string? text) => text is null ? null : JsonNode.Parse(text);

    private static long Size(KeptEntry entry) =>
        (entry.Document is { } document ? Size(document) : 0)
        + (entry.Options?.Sum(option => option.Key.Length + Size(option.Value)) ?? 0);

    private static long Size(KeptValue value) => value.Sent.Length + (value.Held?.Length ?? 0);

    private static bool Same(KeptEntry left, KeptEntry right) =>
        left.Document == right.Document
        && (left.Options is null
            ? right.Options is null
            : right.Options is not null
                && left.Options.Count == right.Options.Count
                && left.Options.All(option =>
                    right.Options.TryGetValue(option.Key, out var other) && option.Value == other));
}

// An unreadable file fails the pass: read as empty, a category only it holds would go up as deleted.
public sealed class SettingsKeptFile(string path)
{
    public string Path { get; } = path;

    public SettingsKept Read()
    {
        if (!File.Exists(Path))
        {
            return new SettingsKept();
        }

        using var stream = File.OpenRead(Path);
        return JsonSerializer.Deserialize(stream, ModelJson.Default.SettingsKept)
            ?? throw new JsonException("the kept settings file holds no object");
    }

    public void Write(SettingsKept kept)
    {
        ArgumentNullException.ThrowIfNull(kept);
        JsonFile.Write(Path, kept, ModelJson.Default.SettingsKept);
    }
}
