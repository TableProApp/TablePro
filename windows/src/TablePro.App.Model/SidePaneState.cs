namespace TablePro.App.Model;

// A pane at a workspace's edge: beside the content where there is room, over it where there is not. An overlay closes
// by itself, on a click outside it or a resize, so what the user wants beside the content is kept apart from it.
public sealed class SidePaneState(bool wanted)
{
    private bool _overlayOpen;

    public bool IsOverlay { get; private set; }

    public bool Wanted { get; private set; } = wanted;

    public bool IsOpen => IsOverlay ? _overlayOpen : Wanted;

    public void Fit(bool overlay)
    {
        if (overlay != IsOverlay)
        {
            IsOverlay = overlay;
            _overlayOpen = false;
        }
    }

    public void Show()
    {
        if (IsOverlay)
        {
            _overlayOpen = true;
        }
        else
        {
            Wanted = true;
        }
    }

    // The user put it away. Over the content that says nothing about a wider window.
    public void Hide()
    {
        if (IsOverlay)
        {
            _overlayOpen = false;
        }
        else
        {
            Wanted = false;
        }
    }

    public void Toggle()
    {
        if (IsOpen)
        {
            Hide();
        }
        else
        {
            Show();
        }
    }

    // What it showed is gone, so a wider window does not bring it back either.
    public void Drop()
    {
        _overlayOpen = false;
        Wanted = false;
    }
}
