using System.Reflection;
using System.Text.RegularExpressions;
using System.Xml.Linq;

namespace TablePro.App.Model.Tests;

// The list, the pages and the palette name each other by text that no compiler checks, so these read the sources.
public sealed partial class SettingsPagesTests
{
    private const string PageSuffix = "Page/Content";
    private const string HeaderSuffix = "Header/Text";

    private static readonly XNamespace Xaml = "http://schemas.microsoft.com/winfx/2006/xaml";

    private static readonly string AppSources = Path.Combine(
        typeof(SettingsPagesTests).Assembly
            .GetCustomAttributes<AssemblyMetadataAttribute>()
            .Single(attribute => attribute.Key == "Sources").Value!,
        "TablePro.App");

    private static readonly XDocument View = XDocument.Load(Path.Combine(AppSources, "Views", "SettingsView.xaml"));

    [Theory]
    [InlineData("general", SettingsPage.General)]
    [InlineData("appearance", SettingsPage.Appearance)]
    [InlineData("notifications", SettingsPage.Notifications)]
    [InlineData("editor", SettingsPage.Editor)]
    [InlineData("keyboard", SettingsPage.Editor)]
    [InlineData("data", SettingsPage.Data)]
    [InlineData("ai", SettingsPage.Assistant)]
    [InlineData("mcp", SettingsPage.Mcp)]
    [InlineData("sync", SettingsPage.Sync)]
    [InlineData("account", SettingsPage.Account)]
    [InlineData("license", SettingsPage.Account)]
    public void ALinkOpensThePageItsPaneIsOn(string pane, SettingsPage page) =>
        Assert.Equal(page, SettingsPages.ForLink(pane));

    [Theory]
    [InlineData(null)]
    [InlineData("plugins")]
    [InlineData("MCP")]
    public void ALinkToAPaneThisAppLacksNamesNoPage(string? pane) => Assert.Null(SettingsPages.ForLink(pane));

    [Fact]
    public void EveryPageIsInTheListAndHasItsContent()
    {
        var pages = Enum.GetNames<SettingsPage>();

        Assert.Equal(pages, ListItems().Select(Tag));
        Assert.Equal(pages, Pages().Select(Tag));
    }

    [Fact]
    public void EveryCardIsOnAPage()
    {
        static bool IsCard(XElement element) => element.Name.LocalName.EndsWith("SettingsCard", StringComparison.Ordinal)
            || element.Name.LocalName.EndsWith("SettingsExpander", StringComparison.Ordinal);

        Assert.Equal(View.Descendants().Count(IsCard), Pages().Descendants().Count(IsCard));
    }

    // The palette says where each setting is, and opens the page its card is on.
    [Fact]
    public void EverySettingInThePaletteIsOnThePageAndUnderTheSectionItNames()
    {
        var entries = PaletteEntry().Matches(File.ReadAllText(Path.Combine(AppSources, "Services", "PaletteSettings.cs")));
        var problems = new List<string>();
        foreach (Match entry in entries)
        {
            var card = entry.Groups["card"].Value;
            card = card == "DataFolder" ? "DataFolderCard" : card.Trim('"');
            var section = entry.Groups["section"].Value;
            var page = Pages().SingleOrDefault(candidate => candidate.Descendants()
                .Any(element => element.Attribute(Xaml + "Name")?.Value == card));
            var names = page is null
                ? null
                : section.EndsWith(PageSuffix, StringComparison.Ordinal)
                    ? ListItems().Single(item => Tag(item) == Tag(page)).Attribute(Xaml + "Uid")?.Value + "/Content"
                    : page.Elements()
                        .TakeWhile(element => !element.DescendantsAndSelf()
                            .Any(inner => inner.Attribute(Xaml + "Name")?.Value == card))
                        .Select(element => element.Attribute(Xaml + "Uid")?.Value + "/Text")
                        .LastOrDefault(uid => uid.EndsWith(HeaderSuffix, StringComparison.Ordinal));
            if (Tag(page) != entry.Groups["page"].Value)
            {
                problems.Add($"{card} is on {Tag(page) ?? "no page"}, not {entry.Groups["page"].Value}");
            }

            if (names != section)
            {
                problems.Add($"{card} is under {names ?? "no page"}, not {section}");
            }
        }

        Assert.NotEmpty(entries);
        Assert.Empty(problems);
    }

    private static IEnumerable<XElement> ListItems() =>
        View.Descendants().Where(element => element.Name.LocalName == "NavigationViewItem");

    private static IEnumerable<XElement> Pages() =>
        View.Descendants().Single(element => element.Attribute(Xaml + "Name")?.Value == "PagesHost").Elements();

    private static string? Tag(XElement? element) => element?.Attribute("Tag")?.Value;

    [GeneratedRegex(@"^\s*\((?<card>""\w+Card""|DataFolder), SettingsPage\.(?<page>\w+), ""(?<section>[^""]+)""\),", RegexOptions.Multiline)]
    private static partial Regex PaletteEntry();
}
