using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace TablePro.App.Views;

// Tip is the whole of a text that may be cut, shown as its tooltip while it is.
public static class CutText
{
    public static readonly DependencyProperty TipProperty = DependencyProperty.RegisterAttached(
        "Tip", typeof(string), typeof(CutText), new PropertyMetadata(null, OnTipChanged));

    public static string? GetTip(TextBlock block)
    {
        ArgumentNullException.ThrowIfNull(block);
        return (string?)block.GetValue(TipProperty);
    }

    public static void SetTip(TextBlock block, string? value)
    {
        ArgumentNullException.ThrowIfNull(block);
        block.SetValue(TipProperty, value);
    }

    // A recycled row takes another text and can stay cut, which raises no IsTextTrimmedChanged.
    private static void OnTipChanged(DependencyObject sender, DependencyPropertyChangedEventArgs args)
    {
        if (sender is TextBlock block)
        {
            block.IsTextTrimmedChanged -= OnTrimmedChanged;
            block.IsTextTrimmedChanged += OnTrimmedChanged;
            Show(block);
        }
    }

    private static void OnTrimmedChanged(TextBlock sender, IsTextTrimmedChangedEventArgs args) => Show(sender);

    private static void Show(TextBlock block) =>
        ToolTipService.SetToolTip(block, block.IsTextTrimmed ? GetTip(block) : null);
}
