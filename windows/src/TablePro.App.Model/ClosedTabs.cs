namespace TablePro.App.Model;

public sealed record ClosedTab(SessionTab Tab, int Index);

public sealed class ClosedTabs
{
    public const int Limit = 20;

    private readonly List<ClosedTab> _closed = [];
    private int _room = Limit;

    public int Count => _closed.Count;

    public void Push(SessionTab tab, int index)
    {
        ArgumentNullException.ThrowIfNull(tab);
        _closed.Insert(0, new ClosedTab(tab, Math.Max(0, index)));
        if (_closed.Count > _room)
        {
            _closed.RemoveRange(_room, _closed.Count - _room);
        }
    }

    // One command that closes more tabs than are kept can bring each of them back, until another tab closes.
    public void KeepRoomFor(int tabs) => _room = Math.Max(Limit, tabs);

    public void KeepUsualRoom() => _room = Limit;

    public ClosedTab? Pop()
    {
        if (_closed.Count == 0)
        {
            return null;
        }

        var last = _closed[0];
        _closed.RemoveAt(0);
        return last;
    }

    public void Clear() => _closed.Clear();
}
