using System.Text.Json.Nodes;
using TablePro.Interop;

namespace TablePro.App.Model;

// The app's settings where the host reads and writes them, on the thread that owns them.
public interface ISettingsAccess
{
    AppSettings Settings { get; }

    Task<T> OnAppThreadAsync<T>(Func<T> work);

    // A pull's settings, normalized and on disk when this returns; it throws when the file could not be written. It tells
    // the engine nothing, since the engine wrote them.
    void ApplySynced(AppSettings settings);
}

// The core's settings host on Windows (docs/decisions/0043-settings-sync.md), as the macOS app's HostSettingsCatalog:
// every category as one document, a pull's documents written, and what settings.json cannot keep as sent kept beside it.
public sealed class SyncSettingsHost(ISettingsAccess app, SettingsKeptFile keptFile, string build) : ISyncSettings
{
    // A record is at most 1 MiB (core ADR 0051, Limits). What a server can make this PC keep is bounded too: past it a
    // pull fails rather than this PC dropping a category, which would read as deleted.
    public const int MaximumDocumentBytes = 1 << 20;
    public const int MaximumKeptCategories = 512;
    public const long MaximumKeptBytes = 4 << 20;

    private SettingsKept? _kept;

    public Task<IReadOnlyList<SettingsDocument>> CategoriesAsync() => app.OnAppThreadAsync(Categories);

    public Task ApplyAsync(string category, string? document)
    {
        ArgumentNullException.ThrowIfNull(category);
        return app.OnAppThreadAsync(() =>
        {
            Apply(category, document);
            return true;
        });
    }

    private IReadOnlyList<SettingsDocument> Categories()
    {
        var kept = Kept();
        var before = kept.Copy();
        TryKeptWithThisBuild(kept);
        var reported = new List<SettingsDocument>();
        foreach (var category in SettingsCatalog.Categories)
        {
            if (kept.Report(category, SettingsCatalog.Document(app.Settings, category)) is { } document)
            {
                reported.Add(new SettingsDocument(category, document.ToJsonString()));
            }
        }

        foreach (var category in kept.Entries.Keys.Where(category => !SettingsCatalog.Names(category)).ToList())
        {
            if (kept.Report(category, null) is { } document)
            {
                reported.Add(new SettingsDocument(category, document.ToJsonString()));
            }
        }

        Save(kept, before);
        return reported;
    }

    // Null removes the category, which the engine asks only for a theme or a column layout; this app has neither, so
    // only a kept category of a newer build goes.
    private void Apply(string category, string? document)
    {
        var kept = Kept();
        var before = kept.Copy();
        if (document is null)
        {
            kept.Forget(category);
            Save(kept, before);
            return;
        }

        if (document.Length > MaximumDocumentBytes)
        {
            throw new InvalidDataException("a settings document is over its budget");
        }

        Write(kept, category, JsonNode.Parse(document));
        // Measured on what would be kept after this pull, so a replay of a kept category is never refused.
        if (kept.Entries.Count > MaximumKeptCategories || kept.Bytes > MaximumKeptBytes)
        {
            throw new InvalidDataException("the kept settings are over their budget");
        }

        if (kept.Entries.Count > 0 && before.Entries.Count == 0)
        {
            kept.TriedBuild = build;
        }

        Save(kept, before);
    }

    private void Write(SettingsKept kept, string category, JsonNode? sent)
    {
        if (!SettingsCatalog.Names(category))
        {
            kept.RecordDocument(category, sent, null);
            return;
        }

        if (sent is not JsonObject options)
        {
            kept.RecordDocument(category, sent, SettingsCatalog.Document(app.Settings, category));
            return;
        }

        app.ApplySynced(SettingsCatalog.Apply(app.Settings, category, options));
        kept.RecordOptions(category, options, SettingsCatalog.Document(app.Settings, category));
    }

    // A newer build may read what an older one kept, so each build offers the kept values to settings.json once. Only
    // what settings.json still holds as it was gets the kept value, so no edit made here is written over.
    private void TryKeptWithThisBuild(SettingsKept kept)
    {
        if (kept.Entries.Count == 0 || kept.TriedBuild == build)
        {
            return;
        }

        foreach (var category in kept.Entries.Keys.Where(SettingsCatalog.Names).ToList())
        {
            var local = SettingsCatalog.Document(app.Settings, category);
            if (kept.Report(category, local) is { } document)
            {
                Write(kept, category, document);
            }
        }

        kept.TriedBuild = build;
    }

    private SettingsKept Kept() => _kept ??= keptFile.Read();

    private void Save(SettingsKept kept, SettingsKept before)
    {
        _kept = kept;
        if (!kept.SameAs(before))
        {
            keptFile.Write(kept);
        }
    }
}
