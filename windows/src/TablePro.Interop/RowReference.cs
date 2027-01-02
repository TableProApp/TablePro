namespace TablePro.Interop;

// Why a key the row holds cannot be followed with a filter; Subject names the key, table or column it is about.
public enum ReferenceRefusal
{
    UnevenKey,
    UnknownSchema,
    NoFilterText,
    ComparedOtherwise,
}

// A key a row leads somewhere by, named for a menu; Key and Referencing are what TableKeys.Follow takes back.
// Columns are the key's columns in the table that holds it.
public sealed record RowReferenceChoice(
    int Key,
    bool Referencing,
    string KeyName,
    TableName Table,
    IReadOnlyList<string> Columns);

// Referenced: the row's keys that hold a column. Referencing: other tables' keys that point at the row.
public sealed record RowReferences(
    IReadOnlyList<RowReferenceChoice> Referenced,
    IReadOnlyList<RowReferenceChoice> Referencing)
{
    public static RowReferences None { get; } = new([], []);

    public bool IsEmpty => Referenced.Count == 0 && Referencing.Count == 0;
}

// The rows a chosen key leads to, or why a filter cannot reach them.
public abstract record FollowedReference
{
    private FollowedReference()
    {
    }

    public sealed record Rows(TableName Table, TableFilter Filter) : FollowedReference;

    public sealed record Refused(ReferenceRefusal Refusal, string Subject) : FollowedReference;
}

public sealed record ForeignKeyTarget(string KeyName, TableName RefTable, string Column, string RefColumn);

public sealed record ForeignKeyLookupColumn(string Name, string TypeName, bool Searchable);

// Storage: what CellEdit.Stored takes with the key, as a column of any type would keep a typed number as text.
public sealed record ForeignKeyLookupRow(
    string Key, IReadOnlyList<string?> Labels, StorageClass Storage = StorageClass.Declared);

// ShownLabels: the columns read beside each key. TermSearched is false when none of them can match the term. LeftOut
// counts the rows not listed because no text names their key exactly. KeyChecked is false when a row whose key is the
// term can be missing from Rows; one that is there comes first.
public sealed record ForeignKeyLookupResult(
    IReadOnlyList<ForeignKeyLookupRow> Rows,
    IReadOnlyList<ForeignKeyLookupColumn> Columns,
    IReadOnlyList<string> ShownLabels,
    bool AcceptsTypedKey,
    bool TermSearched,
    bool KeyChecked,
    bool HasMore,
    int LeftOut,
    StorageClass TypedKeyStorage = StorageClass.Declared);
