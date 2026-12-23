using System.Reflection;
using System.Text.RegularExpressions;

namespace TablePro.App.Model.Tests;

// Settings > Theme is set on a window's root, so a brush read from the resources in code is Windows' and not the app's:
// dark text on a dark window. A style that names the theme resource in XAML follows its element. These read the sources.
public sealed partial class ThemeBrushTests
{
    private static readonly string Sources = typeof(ThemeBrushTests).Assembly
        .GetCustomAttributes<AssemblyMetadataAttribute>()
        .Single(attribute => attribute.Key == "Sources").Value!;

    private static readonly string[] UiProjects =
        ["TablePro.App", "TablePro.Editor", "TablePro.DataGrid", "TablePro.Terminal", "TablePro.Graphics"];

    // They still read one (#5452). A file that no longer does leaves the list.
    private static readonly string[] Waiting = ["ConnectionCue.cs", "HighlightRulesDialog.cs", "HomeView.xaml.cs"];

    [Fact]
    public void CodeReadsNoBrushFromTheResources()
    {
        var found = UiProjects.SelectMany(BrushReads).ToLookup(read => Waiting.Contains(read.File, StringComparer.Ordinal));

        Assert.Empty(found[false]);
        Assert.Equal(Waiting, found[true].Select(read => read.File).Distinct().Order(StringComparer.Ordinal));
    }

    [Theory]
    [InlineData("""Foreground = (Brush)Application.Current.Resources["TextFillColorSecondaryBrush"],""")]
    [InlineData("""Foreground = (Microsoft.UI.Xaml.Media.Brush)Application.Current.Resources["AccentButtonBackground"],""")]
    [InlineData("""block.Foreground = (Brush)Resources[key];""")]
    [InlineData("""block.Foreground = Themed("SystemFillColorCriticalBrush");""")]
    public void ABrushReadInCodeIsFound(string code) => Assert.Matches(BrushRead(), code);

    [Theory]
    [InlineData("""Style = (Style)Application.Current.Resources["SecondaryCaptionTextBlockStyle"],""")]
    [InlineData("""Background="{ThemeResource LayerFillColorDefaultBrush}" """)]
    [InlineData("""dot.Fill = EngineIcons.Brush(theme, tag.Color);""")]
    public void AStyleAndMarkupAreNot(string code) => Assert.DoesNotMatch(BrushRead(), code);

    private static IEnumerable<(string File, int Line, string Code)> BrushReads(string project)
    {
        var folder = Path.Combine(Sources, project);
        foreach (var path in Directory.EnumerateFiles(folder, "*.cs", SearchOption.AllDirectories))
        {
            if (Path.GetRelativePath(folder, path)
                .Split(Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar)
                .Any(part => part is "bin" or "obj"))
            {
                continue;
            }

            var lines = File.ReadAllLines(path);
            for (var index = 0; index < lines.Length; index++)
            {
                if (BrushRead().IsMatch(lines[index]))
                {
                    yield return (Path.GetFileName(path), index + 1, lines[index].Trim());
                }
            }
        }
    }

    // A cast of a resource to a brush, or a theme brush named in a string.
    [GeneratedRegex(@"\((?:[\w.]+\.)?(?:SolidColor)?Brush\??\)\s*(?:[\w.?]+\.)?Resources\b|""\w+Brush""")]
    private static partial Regex BrushRead();
}
