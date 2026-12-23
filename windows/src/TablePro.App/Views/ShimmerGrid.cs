using Microsoft.UI.Composition;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Hosting;
using System.Numerics;

namespace TablePro.App.Views;

internal sealed partial class ShimmerGrid : Control
{
    private const int RowCount = 8;
    private const float RowHeight = 32f;
    private const float RowGap = 1f;
    private const float HeaderHeight = 36f;
    private const float HighlightFraction = 0.3f;

    private Compositor? _compositor;
    private ContainerVisual? _container;

    public ShimmerGrid()
    {
        Loaded += OnLoaded;
        Unloaded += OnUnloaded;
        ActualThemeChanged += (_, _) => BuildRows();
    }

    private void OnLoaded(object sender, RoutedEventArgs e)
    {
        if (_compositor is not null)
        {
            return;
        }

        var visual = ElementCompositionPreview.GetElementVisual(this);
        _compositor = visual.Compositor;
        _container = _compositor.CreateContainerVisual();
        _container.Clip = _compositor.CreateInsetClip();
        ElementCompositionPreview.SetElementChildVisual(this, _container);
        BuildRows();
    }

    private void OnUnloaded(object sender, RoutedEventArgs e)
    {
        // A tab moved to another window can hear its old window's Unloaded after the new one's Loaded.
        if (IsLoaded)
        {
            return;
        }

        if (_container is not null)
        {
            ElementCompositionPreview.SetElementChildVisual(this, null);
            _container.Dispose();
            _container = null;
        }

        _compositor = null;
    }

    protected override Windows.Foundation.Size ArrangeOverride(Windows.Foundation.Size finalSize)
    {
        var result = base.ArrangeOverride(finalSize);
        if (_container is not null)
        {
            _container.Size = new Vector2((float)finalSize.Width, (float)finalSize.Height);
            BuildRows();
        }

        return result;
    }

    private void BuildRows()
    {
        if (_compositor is null || _container is null)
        {
            return;
        }

        _container.Children.RemoveAll();
        var width = (float)ActualWidth;
        if (width <= 0)
        {
            return;
        }

        var baseColor = ActualTheme == ElementTheme.Dark
            ? Windows.UI.Color.FromArgb(20, 255, 255, 255)
            : Windows.UI.Color.FromArgb(16, 0, 0, 0);
        var highlightColor = ActualTheme == ElementTheme.Dark
            ? Windows.UI.Color.FromArgb(40, 255, 255, 255)
            : Windows.UI.Color.FromArgb(32, 0, 0, 0);

        var highlightWidth = width * HighlightFraction;
        var y = HeaderHeight;
        for (var i = 0; i < RowCount; i++)
        {
            if (y + RowHeight > ActualHeight)
            {
                break;
            }

            var row = _compositor.CreateContainerVisual();
            row.Size = new Vector2(width, RowHeight);
            row.Offset = new Vector3(0, y, 0);
            row.Clip = _compositor.CreateInsetClip();

            var bg = _compositor.CreateSpriteVisual();
            bg.Size = new Vector2(width, RowHeight);
            bg.Brush = _compositor.CreateColorBrush(baseColor);
            row.Children.InsertAtBottom(bg);

            var highlight = _compositor.CreateSpriteVisual();
            highlight.Size = new Vector2(highlightWidth, RowHeight);
            highlight.Brush = _compositor.CreateColorBrush(highlightColor);

            var sweep = _compositor.CreateVector3KeyFrameAnimation();
            sweep.InsertKeyFrame(0f, new Vector3(-highlightWidth, 0, 0));
            sweep.InsertKeyFrame(1f, new Vector3(width, 0, 0));
            sweep.Duration = TimeSpan.FromMilliseconds(1500);
            sweep.IterationBehavior = AnimationIterationBehavior.Forever;
            sweep.DelayTime = TimeSpan.FromMilliseconds(i * 50);
            highlight.StartAnimation("Offset", sweep);

            row.Children.InsertAtTop(highlight);
            _container.Children.InsertAtTop(row);
            y += RowHeight + RowGap;
        }
    }
}
