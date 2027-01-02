namespace TablePro.App.Model;

public enum MenuFocusFrom
{
    Window,
    MenuBar,
    OpenMenu,
}

// Where the keyboard was before a menu of the menu bar opened. WinUI gives a menu's title the focus first, and gives it
// back to the title once the menu closes.
public sealed class MenuFocus<T>(Func<T, bool> canTake)
    where T : class
{
    private object? _title;
    // Weak: a command that moves the keyboard itself leaves it here, and the tab it is in may close.
    private WeakReference<T>? _before;

    public T? Place => _before is { } before && before.TryGetTarget(out var place) ? place : null;

    // A title is about to take the focus. Returns what should have it instead, for a menu that closed.
    public T? Enter(object title, MenuFocusFrom from, T? old, bool isWalking)
    {
        ArgumentNullException.ThrowIfNull(title);
        if (from == MenuFocusFrom.OpenMenu && !isWalking && ReferenceEquals(title, _title))
        {
            var before = Place;
            _before = null;
            // The command may have closed or disabled it, and WinUI would leave the keyboard nowhere.
            return before is not null && canTake(before) ? before : null;
        }

        _title = title;
        if (from == MenuFocusFrom.Window)
        {
            // Whoever came to the bar with Tab stays there.
            _before = isWalking || old is null ? null : new(old);
        }

        return null;
    }
}
