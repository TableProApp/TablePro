using TablePro.Interop;

namespace TablePro.App.Model;

public abstract record ForeignKeyPickerEntry(string Id)
{
    public sealed record Literal(string Value) : ForeignKeyPickerEntry("literal\u0001" + Value);

    public sealed record Row(int Index, string Key, string? Label) : ForeignKeyPickerEntry("row" + Index);
}

// Pure entry-list and selection rules for the foreign key cell picker (matching macOS ForeignKeyPickerEntry).
public static class ForeignKeyPicker
{
    public static IReadOnlyList<ForeignKeyPickerEntry> BuildEntries(
        IReadOnlyList<ForeignKeyLookupRow> rows,
        string searchTerm,
        bool acceptsTypedKey)
    {
        ArgumentNullException.ThrowIfNull(rows);
        ArgumentNullException.ThrowIfNull(searchTerm);
        var trimmed = searchTerm.Trim();
        var entries = new List<ForeignKeyPickerEntry>(rows.Count + 1);
        var exactMatch = false;
        for (var index = 0; index < rows.Count; index++)
        {
            var row = rows[index];
            if (trimmed.Length > 0 && string.Equals(row.Key, trimmed, StringComparison.Ordinal))
            {
                exactMatch = true;
            }

            entries.Add(new ForeignKeyPickerEntry.Row(index, row.Key, JoinLabel(row.Labels)));
        }

        if (trimmed.Length > 0 && !exactMatch && acceptsTypedKey)
        {
            entries.Insert(0, new ForeignKeyPickerEntry.Literal(trimmed));
        }

        return entries;
    }

    public static int DefaultSelectionIndex(
        IReadOnlyList<ForeignKeyPickerEntry> entries,
        string searchTerm,
        string? currentValue)
    {
        ArgumentNullException.ThrowIfNull(entries);
        ArgumentNullException.ThrowIfNull(searchTerm);
        if (entries.Count == 0)
        {
            return -1;
        }

        if (entries[0] is ForeignKeyPickerEntry.Literal)
        {
            return 0;
        }

        var trimmed = searchTerm.Trim();
        if (trimmed.Length == 0)
        {
            if (currentValue is null)
            {
                return -1;
            }

            for (var index = 0; index < entries.Count; index++)
            {
                if (entries[index] is ForeignKeyPickerEntry.Row row
                    && string.Equals(row.Key, currentValue, StringComparison.Ordinal))
                {
                    return index;
                }
            }

            return -1;
        }

        for (var index = 0; index < entries.Count; index++)
        {
            if (entries[index] is ForeignKeyPickerEntry.Row row
                && string.Equals(row.Key, trimmed, StringComparison.Ordinal))
            {
                return index;
            }
        }

        return 0;
    }

    public static string? JoinLabel(IReadOnlyList<string?> values)
    {
        ArgumentNullException.ThrowIfNull(values);
        var parts = values.Where(value => !string.IsNullOrEmpty(value)).ToList();
        return parts.Count == 0 ? null : string.Join(", ", parts);
    }

    public static string LabelSummary(IReadOnlyList<string> selectedLabels, string noneLabel)
    {
        ArgumentNullException.ThrowIfNull(selectedLabels);
        ArgumentNullException.ThrowIfNull(noneLabel);
        return selectedLabels.Count == 0 ? noneLabel : string.Join(", ", selectedLabels);
    }
}
