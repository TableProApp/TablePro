using System.Reflection;
using System.Text.RegularExpressions;

namespace TablePro.App.Model.Tests;

// A TextBox that takes no line break keeps only the first line of the text it is given, so AcceptsReturn goes before
// Text. These read the sources.
public sealed partial class TextBoxOrderTests
{
    private static readonly string App = Path.Combine(
        typeof(TextBoxOrderTests).Assembly
            .GetCustomAttributes<AssemblyMetadataAttribute>()
            .Single(attribute => attribute.Key == "Sources").Value!,
        "TablePro.App");

    [Fact]
    public void NoTextComesBeforeTheBoxTakesLineBreaks() => Assert.Empty(
        Directory.EnumerateFiles(App, "*.cs", SearchOption.AllDirectories)
            .Where(path => !Path.GetRelativePath(App, path).StartsWith("obj", StringComparison.Ordinal))
            .Where(path => TextFirst().IsMatch(File.ReadAllText(path)))
            .Select(Path.GetFileName));

    [Theory]
    [InlineData("new TextBox { Text = saved, IsReadOnly = true, AcceptsReturn = true }", true)]
    [InlineData("new TextBox { AcceptsReturn = true, Text = saved }", false)]
    [InlineData("new TextBox { Text = name }; var other = new TextBox { AcceptsReturn = true }", false)]
    public void ItsOrderIsFound(string code, bool textFirst) => Assert.Equal(textFirst, TextFirst().IsMatch(code));

    [GeneratedRegex(@"new TextBox(?:\(\))?\s*\{(?:(?!AcceptsReturn|\};|new TextBox).)*?\bText = (?:(?!\};|new TextBox).)*?AcceptsReturn", RegexOptions.Singleline)]
    private static partial Regex TextFirst();
}
