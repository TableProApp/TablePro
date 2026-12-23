namespace TablePro.App.Model;

public enum ObjectReadKind
{
    Tree,
    Schema,
    Filter,
    Databases,
}

// Schema names the one that could not be read; Retry reads the same thing again.
public sealed record ObjectReadFailure(ObjectReadKind Kind, string? Schema, string Message, Func<Task> Retry);

// What the object pane says besides its rows: a read under way, one that failed, or a database with nothing in it.
public sealed class ObjectReads
{
    private readonly HashSet<Read> _running = [];
    private readonly List<ObjectReadFailure> _failures = [];
    private bool _isEmpty;

    public event EventHandler? Changed;

    public bool IsReading => _running.Count > 0;

    // The newest; one it covers shows again once that is settled.
    public ObjectReadFailure? Failure => _failures.Count > 0 ? _failures[^1] : null;

    // A read that failed says nothing about what the database holds.
    public bool IsEmpty => _isEmpty && !_failures.Exists(failure => failure.Kind == ObjectReadKind.Tree);

    // Disposed however the read ends, a throw included.
    public IDisposable Begin()
    {
        var read = new Read(this);
        _running.Add(read);
        Changed?.Invoke(this, EventArgs.Empty);
        return read;
    }

    // Kept while it is read again, so the reason stays up until there is an answer.
    public void Fail(ObjectReadFailure failure)
    {
        ArgumentNullException.ThrowIfNull(failure);
        Forget(failure.Kind, failure.Schema);
        _failures.Add(failure);
        Changed?.Invoke(this, EventArgs.Empty);
    }

    public void Succeed(ObjectReadKind kind, string? schema = null)
    {
        if (Forget(kind, schema) > 0)
        {
            Changed?.Invoke(this, EventArgs.Empty);
        }
    }

    // A new tree has none of the rows the old failures were about. The filter reads apart from it.
    public void TreeRead(bool isEmpty)
    {
        _isEmpty = isEmpty;
        _failures.RemoveAll(failure => failure.Kind != ObjectReadKind.Filter);
        Changed?.Invoke(this, EventArgs.Empty);
    }

    public void Dismiss()
    {
        if (_failures.Count > 0)
        {
            _failures.RemoveAt(_failures.Count - 1);
            Changed?.Invoke(this, EventArgs.Empty);
        }
    }

    // The session ended: a read still running is no longer the pane's.
    public void Reset()
    {
        _running.Clear();
        _failures.Clear();
        _isEmpty = false;
        Changed?.Invoke(this, EventArgs.Empty);
    }

    private int Forget(ObjectReadKind kind, string? schema) =>
        _failures.RemoveAll(failure => failure.Kind == kind && failure.Schema == schema);

    private void End(Read read)
    {
        if (_running.Remove(read))
        {
            Changed?.Invoke(this, EventArgs.Empty);
        }
    }

    private sealed class Read(ObjectReads reads) : IDisposable
    {
        public void Dispose() => reads.End(this);
    }
}
