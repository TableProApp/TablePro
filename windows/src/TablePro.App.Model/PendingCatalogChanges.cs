using TablePro.Interop;

namespace TablePro.App.Model;

public enum PendingObjectChange
{
    None,
    Truncate,
    Drop,
}

// What holds objects and is dropped whole; a keyspace is a database here.
public enum PendingContainer
{
    Schema,
    Database,
}

// An object the tree lists, by what names it to the server; a table and a view of one name are two objects, as a schema
// and a database of one name are. A schema or database has no kind.
public readonly record struct PendingObject(
    string? Schema,
    string Name,
    ObjectKind? Kind,
    PendingContainer? Container = null)
{
    public static PendingObject OfSchema(string name) => new(null, name, null, PendingContainer.Schema);

    public static PendingObject OfDatabase(string name) => new(null, name, null, PendingContainer.Database);

    public static PendingObject Of(ObjectEntry entry)
    {
        ArgumentNullException.ThrowIfNull(entry);
        return new PendingObject(entry.Schema, entry.Name, entry.Kind);
    }

    public TableName Table => new(Schema, Name);
}

// A held change a save ran.
public readonly record struct PendingLanded(PendingObject Target, PendingObjectChange Change);

// Emptying and dropping held until Save, one change per object, schema or database, as the Mac holds them in its
// sidebar. The core orders and runs them as one change (PlanCatalogChanges).
public sealed class PendingCatalogChanges
{
    private readonly List<(PendingObject Object, CatalogOperation Operation)> _staged = [];

    public event EventHandler? Changed;

    public int Count => _staged.Count;

    public bool IsEmpty => _staged.Count == 0;

    // In the order they were staged.
    public IReadOnlyList<CatalogOperation> Operations => [.. _staged.Select(staged => staged.Operation)];

    public IReadOnlyList<PendingObject> Objects => [.. _staged.Select(staged => staged.Object)];

    public IReadOnlyList<PendingObject> Truncated => Of(PendingObjectChange.Truncate);

    public IReadOnlyList<PendingObject> Dropped => Of(PendingObjectChange.Drop);

    public PendingObjectChange StateOf(PendingObject target)
    {
        foreach (var (staged, operation) in _staged)
        {
            if (staged == target)
            {
                return Change(operation);
            }
        }

        return PendingObjectChange.None;
    }

    // A truncate takes the place of a drop staged on the same object, and the other way round, as the Mac's do.
    public void Stage(PendingObject target, CatalogOperation operation)
    {
        ArgumentNullException.ThrowIfNull(operation);
        if (Change(operation) == PendingObjectChange.None)
        {
            throw new ArgumentException("Only emptying and dropping wait for Save.", nameof(operation));
        }

        var index = _staged.FindIndex(staged => staged.Object == target);
        if (index >= 0)
        {
            _staged[index] = (target, operation);
        }
        else
        {
            _staged.Add((target, operation));
        }

        Changed?.Invoke(this, EventArgs.Empty);
    }

    public bool Unstage(PendingObject target)
    {
        if (_staged.RemoveAll(staged => staged.Object == target) == 0)
        {
            return false;
        }

        Changed?.Invoke(this, EventArgs.Empty);
        return true;
    }

    // The changes a save ran, each taken out once, so a second Save never runs one again.
    public IReadOnlyList<PendingLanded> ForgetLanded(IEnumerable<CatalogOperation> landed)
    {
        ArgumentNullException.ThrowIfNull(landed);
        List<PendingLanded> forgotten = [];
        foreach (var operation in landed)
        {
            var index = _staged.FindIndex(staged => staged.Operation == operation);
            if (index >= 0)
            {
                forgotten.Add(new PendingLanded(_staged[index].Object, Change(operation)));
                _staged.RemoveAt(index);
            }
        }

        if (forgotten.Count > 0)
        {
            Changed?.Invoke(this, EventArgs.Empty);
        }

        return forgotten;
    }

    // What a save that may have run in part leaves: the drops of objects the catalog no longer lists are done.
    public IReadOnlyList<PendingLanded> ForgetDropped(Func<PendingObject, bool> gone)
    {
        ArgumentNullException.ThrowIfNull(gone);
        return ForgetLanded([
            .. _staged
                .Where(staged => Change(staged.Operation) == PendingObjectChange.Drop && gone(staged.Object))
                .Select(staged => staged.Operation),
        ]);
    }

    public void Clear()
    {
        if (_staged.Count == 0)
        {
            return;
        }

        _staged.Clear();
        Changed?.Invoke(this, EventArgs.Empty);
    }

    private List<PendingObject> Of(PendingObjectChange change) =>
        [.. _staged.Where(staged => Change(staged.Operation) == change).Select(staged => staged.Object)];

    private static PendingObjectChange Change(CatalogOperation operation) => operation switch
    {
        CatalogOperation.TruncateTable => PendingObjectChange.Truncate,
        CatalogOperation.DropTable or CatalogOperation.DropObject or CatalogOperation.DropSchema
            or CatalogOperation.DropDatabase => PendingObjectChange.Drop,
        _ => PendingObjectChange.None,
    };
}
