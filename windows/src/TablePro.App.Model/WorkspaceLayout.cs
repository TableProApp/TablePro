namespace TablePro.App.Model;

// How a workspace of some width lays out its object pane, its tabs and the pane beside them. The widths are the
// Fluent size classes: small up to 640 effective pixels, medium up to 1007.
public sealed class WorkspaceLayout
{
    public const double MediumWidth = 641;
    public const double LargeWidth = 1008;
    public const double SidePaneWidth = 320;

    // What the tabs need for a grid or an editor to stay usable beside the panes.
    public const double MinContentWidth = 360;

    private double _width = LargeWidth;
    private double _objectsWidth = ObjectPane.DefaultWidth;

    public SidePaneState Objects { get; } = new(wanted: true);

    public SidePaneState Side { get; } = new(wanted: false);

    // A narrower window shows less of the pane but never changes the width the user gave it.
    public double ObjectsWidth
    {
        get => Math.Min(_objectsWidth, MaxObjectsWidth);
        set
        {
            _objectsWidth = ObjectPane.Clamp(value);
            Fit();
        }
    }

    public double MaxObjectsWidth => _width < LargeWidth ? ObjectPane.CompactMaxWidth : ObjectPane.MaxWidth;

    public void Resize(double width)
    {
        _width = width;
        Fit();
    }

    public void ToggleObjects()
    {
        if (Objects.IsOpen)
        {
            Objects.Hide();
            Fit();
        }
        else
        {
            ShowObjects();
        }
    }

    // Two overlays do not fit over each other, so the newer one takes the place.
    public void ShowObjects()
    {
        Objects.Show();
        Fit();
        if (Objects.IsOverlay && Side.IsOverlay)
        {
            Side.Hide();
        }
    }

    public void ShowSide()
    {
        Side.Show();
        if (Objects.IsOverlay && Side.IsOverlay)
        {
            Objects.Hide();
        }
    }

    private void Fit()
    {
        Objects.Fit(overlay: _width < MediumWidth);
        var beside = !Objects.IsOverlay && Objects.IsOpen ? ObjectsWidth : 0;
        Side.Fit(overlay: _width - beside - SidePaneWidth < MinContentWidth);
    }
}
