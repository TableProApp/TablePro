using System.Globalization;
using System.Reflection;
using System.Text.RegularExpressions;
using System.Xml.Linq;

namespace TablePro.App.Model.Tests;

// Every word the app shows comes from Strings/en-US/Resources.resw (docs/decisions/0021-localization.md). These read
// the sources, so a word typed into XAML, set on a control in code or picked by comparing a count with one fails here.
public sealed partial class LocalizationTests
{
    private static readonly string Sources = typeof(LocalizationTests).Assembly
        .GetCustomAttributes<AssemblyMetadataAttribute>()
        .Single(attribute => attribute.Key == "Sources").Value!;

    private static readonly string StringsFile =
        Path.Combine(Sources, "TablePro.App", "Strings", "en-US", "Resources.resw");

    private static readonly string[] UiProjects = ["TablePro.App", "TablePro.Editor", "TablePro.DataGrid", "TablePro.Terminal"];

    private static readonly HashSet<string> ShownAttributes = new(StringComparer.Ordinal)
    {
        "Text", "Content", "Header", "Title", "Label", "Description", "PlaceholderText", "Message", "Subtitle",
        "PaneTitle", "PrimaryButtonText", "SecondaryButtonText", "CloseButtonText", "KeyboardAcceleratorTextOverride",
        "OnContent", "OffContent", "AccessKey", "ToolTipService.ToolTip", "AutomationProperties.Name",
        "AutomationProperties.HelpText", "AutomationProperties.FullDescription",
        "AutomationProperties.LocalizedControlType", "AutomationProperties.ItemStatus",
    };

    private static readonly XNamespace Xaml = "http://schemas.microsoft.com/winfx/2006/xaml";

    private static readonly Lazy<Dictionary<string, string>> s_strings = new(ReadStrings);

    private static readonly Lazy<string> s_wordList =
        new(() => File.ReadAllText(Path.Combine(Sources, "..", "docs", "wording.md")));

    // The app doesn't merge ThemedStyles.xaml, so asking its own resources for one of these ends the app.
    [Fact]
    public void AThemedStyleIsNeverAskedOfTheAppsResources()
    {
        var styles = XDocument.Load(Path.Combine(Sources, "TablePro.App", "Resources", "ThemedStyles.xaml")).Root!
            .Elements().Select(style => style.Attribute(Xaml + "Key")!.Value).ToList();
        Assert.NotEmpty(styles);

        var found = Files("*.cs")
            .Where(file => styles.Any(style => File.ReadAllText(file).Contains($"Resources[\"{style}\"]", StringComparison.Ordinal)))
            .Select(Relative);

        Assert.Empty(found);
    }

    [Fact]
    public void XamlTypesNoWordsOfItsOwn()
    {
        var found = new List<string>();
        foreach (var file in Files("*.xaml"))
        {
            foreach (var element in XDocument.Load(file).Descendants())
            {
                found.AddRange(element.Attributes()
                    .Where(attribute => attribute.Name.Namespace == XNamespace.None
                        && ShownAttributes.Contains(attribute.Name.LocalName)
                        && !attribute.Value.StartsWith('{')
                        && HasWords(attribute.Value))
                    .Select(attribute => $"{Relative(file)}: {attribute.Name.LocalName}=\"{attribute.Value}\""));
                // A resource such as a Color holds a value, not a word.
                if (element.Attribute(Xaml + "Key") is null)
                {
                    found.AddRange(element.Nodes().OfType<XText>()
                        .Where(text => HasWords(text.Value))
                        .Select(text => $"{Relative(file)}: <{element.Name.LocalName}>{text.Value.Trim()}"));
                }
            }
        }

        Assert.Empty(found);
    }

    // MakePri refuses both, and only a build on Windows runs it.
    [Fact]
    public void NoStringTakesTheNameOfAnotherOrOfAUid()
    {
        var names = XDocument.Load(StringsFile).Root!.Elements("data")
            .Select(data => data.Attribute("name")!.Value).ToList();
        var twice = names.GroupBy(name => name, StringComparer.OrdinalIgnoreCase)
            .Where(group => group.Count() > 1).Select(group => group.Key);
        var scopes = names.SelectMany(ScopesOf).ToHashSet(StringComparer.OrdinalIgnoreCase);
        var clashes = names.Where(scopes.Contains);

        Assert.Empty(twice);
        Assert.Empty(clashes);
        Assert.Equal("A", ScopesOf("A.[using:Microsoft.UI.Xaml.Automation]AutomationProperties.Name").First());
    }

    // Every part before a dot, but the dots of a namespace in brackets.
    private static IEnumerable<string> ScopesOf(string name)
    {
        var depth = 0;
        for (var at = 0; at < name.Length; at++)
        {
            depth += name[at] switch { '[' => 1, ']' => -1, _ => 0 };
            if (name[at] == '.' && depth == 0)
            {
                yield return name[..at];
            }
        }
    }

    [Fact]
    public void EveryUidHasItsStrings()
    {
        var properties = s_strings.Value.Keys
            .Where(name => name.Contains('.', StringComparison.Ordinal))
            .Select(name => name[..name.IndexOf('.', StringComparison.Ordinal)])
            .ToHashSet(StringComparer.OrdinalIgnoreCase);
        var missing = Files("*.xaml")
            .SelectMany(file => XDocument.Load(file).Descendants()
                .Select(element => element.Attribute(Xaml + "Uid")?.Value)
                .OfType<string>()
                .Where(uid => !properties.Contains(uid))
                .Select(uid => $"{Relative(file)}: x:Uid=\"{uid}\""))
            .ToList();

        Assert.Empty(missing);
    }

    // WinUI gives the items of a menu that is no scope no letter after Alt with the menu's own.
    [Fact]
    public void EveryMenuInTheBarIsAnAccessKeyScope()
    {
        var menus = XDocument.Load(Path.Combine(Sources, "TablePro.App", "MainWindow.xaml")).Descendants()
            .Where(element => element.Name.LocalName == "MenuBarItem")
            .ToList();

        Assert.NotEmpty(menus);
        Assert.All(menus, menu => Assert.Equal("True", menu.Attribute("IsAccessKeyScope")?.Value));
    }

    // Alt walks the menu bar by these letters, and two items with one letter leave it nowhere to go.
    [Fact]
    public void EveryMenuBarItemHasAnAccessKeyThatNoOtherItemInItsMenuHas()
    {
        var menus = XDocument.Load(Path.Combine(Sources, "TablePro.App", "MainWindow.xaml")).Descendants()
            .Where(element => element.Name.LocalName is "MenuBar" or "MenuBarItem" or "MenuFlyoutSubItem")
            .ToList();
        var problems = new List<string>();
        foreach (var menu in menus)
        {
            var taken = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
            foreach (var item in menu.Elements().Where(element => element.Name.LocalName.EndsWith("Item", StringComparison.Ordinal)))
            {
                var name = item.Attribute(Xaml + "Name")?.Value ?? item.Name.LocalName;
                if (!s_strings.Value.TryGetValue(item.Attribute(Xaml + "Uid")?.Value + ".AccessKey", out var key)
                    || string.IsNullOrWhiteSpace(key))
                {
                    problems.Add($"{name} has no access key");
                }
                else if (!taken.TryAdd(key, name))
                {
                    problems.Add($"{name} and {taken[key]} both have {key}");
                }
            }
        }

        Assert.NotEmpty(menus);
        Assert.Empty(problems);
    }

    [Fact]
    public void CodeSetsNoWordsOnControls()
    {
        var found = new List<string>();
        foreach (var file in Files("*.cs"))
        {
            var code = File.ReadAllText(file);
            foreach (var match in ShownAssignment().Matches(code).Concat(ShownSetter().Matches(code)))
            {
                if (IsWorded(match.Groups["literal"].Value))
                {
                    found.Add($"{Relative(file)}:{Line(code, match.Index)}: {match.Value}");
                }
            }
        }

        Assert.Empty(found);
    }

    [Fact]
    public void ACountPicksItsFormByThePluralRulesNotByComparingItWithOne()
    {
        var found = Files("*.cs")
            .SelectMany(file =>
            {
                var code = File.ReadAllText(file);
                return EnglishPlural().Matches(code).Select(match => $"{Relative(file)}:{Line(code, match.Index)}: {match.Value}");
            })
            .ToList();

        Assert.Empty(found);
    }

    [Fact]
    public void EnterNeverSaysThatComparedWordsMatch()
    {
        var found = Files("*.cs")
            .SelectMany(file =>
            {
                var code = File.ReadAllText(file);
                return MatchAsDefault().Matches(code).Select(match => $"{Relative(file)}:{Line(code, match.Index)}: {match.Value}");
            })
            .ToList();

        Assert.Empty(found);
    }

    // A connection's edit and a query's publish both show it.
    [Fact]
    public void APublishThatChangedNothingNamesNoKindOfItem()
    {
        var text = s_strings.Value["TeamPublishUnchanged"];
        Assert.DoesNotContain("quer", text, StringComparison.OrdinalIgnoreCase);
        Assert.DoesNotContain("connection", text, StringComparison.OrdinalIgnoreCase);
    }

    [Fact]
    public void EveryNameTheCodeReadsIsInTheStrings()
    {
        var strings = s_strings.Value;
        var problems = new List<string>();
        foreach (var file in Files("*.cs"))
        {
            var code = File.ReadAllText(file);
            foreach (Match match in StringsCall().Matches(code))
            {
                var name = match.Groups["name"].Value;
                var plural = match.Groups["method"].Value == "Plural";
                var where = $"{Relative(file)}:{Line(code, match.Index)}";
                foreach (var form in plural ? new[] { name + "_one", name + "_other" } : [name])
                {
                    if (!strings.TryGetValue(form, out var value))
                    {
                        problems.Add($"{where}: no string {form}");
                    }
                    else if (match.Groups["method"].Value != "Get" && !Formats(value))
                    {
                        problems.Add($"{where}: {form} is not a format: {value}");
                    }
                }
            }
        }

        Assert.Empty(problems);
    }

    [Fact]
    public void EveryFeatureSettingsListsHasItsNameAndDescription()
    {
        var missing = PlanFeatures.OnWindows
            .SelectMany(feature => new[] { "PlanFeature_" + feature.Code, "PlanFeatureDescription_" + feature.Code })
            .Where(name => !s_strings.Value.ContainsKey(name))
            .ToList();

        Assert.Empty(missing);
    }

    [Theory]
    [InlineData("TeamLibraryNotice_RotationBlocked")]
    [InlineData("Error_sync_team_library_rotation_blocked")]
    public void AKeyChangeThisVersionCannotFinishSaysToUpdate(string name) =>
        Assert.Contains("Update TablePro.", s_strings.Value[name], StringComparison.Ordinal);

    // This app has no table or database favorites, so a switch that doesn't say so looks like one that does nothing.
    [Theory]
    [InlineData("SyncTableFavoritesCard.Description")]
    [InlineData("SyncDatabaseFavoritesCard.Description")]
    public void AFavoritesSwitchSaysWhereItsFavoritesComeFrom(string name) =>
        Assert.Contains("Mac app", s_strings.Value.GetValueOrDefault(name), StringComparison.Ordinal);

    // The core refuses these connections here, since this PC cannot run what they open through.
    [Theory]
    [InlineData("config.duckdb_not_a_file")]
    [InlineData("config.oracle_network_encryption")]
    [InlineData("config.iam_sign_in_unsupported")]
    [InlineData("config.kafka_scram_unsupported")]
    [InlineData("config.mongo_sign_in_unsupported")]
    [InlineData("config.password_needs_tls")]
    [InlineData("config.redis_mode_unsupported")]
    [InlineData("config.trino_jwt_unsupported")]
    [InlineData("transport.tunnel_command_unsupported")]
    [InlineData("ssh.open_ssh_client_missing")]
    public void EveryCodeForAConnectionThisPcCannotOpenIsWorded(string code) =>
        Assert.Contains("Error_" + code.Replace('.', '_'), s_strings.Value);

    [Theory]
    [InlineData("config.access_token_missing")]
    [InlineData("config.access_token_invalid")]
    [InlineData("config.access_token_needs_tls")]
    [InlineData("driver.access_token_refused")]
    public void EveryCodeAnAccessTokenEndsWithIsWorded(string code) =>
        Assert.Contains("Error_" + code.Replace('.', '_'), s_strings.Value);

    [Theory]
    [InlineData("redirect.unreadable")]
    [InlineData("redirect.not_forwarded")]
    [InlineData("redirect.needs_tls")]
    [InlineData("redirect.too_many")]
    [InlineData("unsupported.minimum_version")]
    [InlineData("unsupported.password_verifier")]
    public void EveryCodeAnOracleLoginEndsWithIsWorded(string code) =>
        Assert.Contains("Error_" + code.Replace('.', '_'), s_strings.Value);

    [Theory]
    [InlineData("Error_redirect_not_forwarded_address")]
    [InlineData("Error_redirect_needs_tls_address")]
    public void ARedirectNamesTheAddressItWentTo(string name) =>
        Assert.Contains("{0}", s_strings.Value[name], StringComparison.Ordinal);

    [Theory]
    [InlineData("ffi.export_bad_path")]
    [InlineData("ffi.restore_bad_path")]
    public void EveryCodeForAPathThatIsNotWholeIsWorded(string code) =>
        Assert.Contains("Error_" + code.Replace('.', '_'), s_strings.Value);

    [Fact]
    public void AnUnreachableSupabaseHostNamesTheSessionPooler() =>
        Assert.Contains("Session pooler", s_strings.Value["Error_connect_supabase_direct_host"], StringComparison.Ordinal);

    [Theory]
    [InlineData("storage.connection_file_moved")]
    [InlineData("storage.iam_needs_tls")]
    public void EveryCodeASaveOfTheFormIsRefusedWithIsWorded(string code) =>
        Assert.Contains("Error_" + code.Replace('.', '_'), s_strings.Value);

    [Theory]
    [InlineData("Error_driver_file_access_off")]
    [InlineData("Error_driver_file_access_off_path")]
    public void AStatementKeptFromAnotherFileSaysWhichOptionLetsIt(string name) =>
        Assert.Contains(s_strings.Value["FileAccessCard.Header"], s_strings.Value[name], StringComparison.Ordinal);

    [Fact]
    public void AQuestionAboutOneObjectAsksByItsNameInCurlyQuotes()
    {
        var questions = s_strings.Value.Where(entry => ObjectQuestion().IsMatch(entry.Key)).ToList();

        Assert.NotEmpty(questions);
        Assert.All(questions, entry => Assert.EndsWith(" “{0}”?", entry.Value, StringComparison.Ordinal));
    }

    [Fact]
    public void EveryPluralFormHasTheOtherForm()
    {
        var strings = s_strings.Value;
        var missing = strings.Keys
            // An error is named by its code, such as redirect.too_many.
            .Where(name => PluralForm().IsMatch(name) && !name.StartsWith("Error_", StringComparison.Ordinal))
            .Select(name => name[..name.LastIndexOf('_')] + "_other")
            .Where(other => !strings.ContainsKey(other))
            .Distinct(StringComparer.OrdinalIgnoreCase)
            .ToList();

        Assert.Empty(missing);
    }

    // docs/wording.md holds both lists, so a form is refused, or a name let through, by writing it there.
    [Fact]
    public void NoStringUsesAFormTheWordListReplaces()
    {
        var forms = WordListRow().Matches(s_wordList.Value)
            .SelectMany(row => InBackticks().Matches(row.Groups["not"].Value))
            .Select(match => match.Groups["text"].Value)
            .ToList();
        var found = forms
            .Select(form => (Form: form, Pattern: WholeWords(form)))
            .SelectMany(banned => s_strings.Value
                .Where(entry => banned.Pattern.IsMatch(entry.Value))
                .Select(entry => $"{entry.Key} says \"{banned.Form}\": {entry.Value}"))
            .ToList();

        Assert.Contains("retry", forms);
        Assert.Empty(found);
    }

    // A label is a string of up to four words; a longer one can name a command or a setting in passing.
    [Fact]
    public void ALabelIsInSentenceCase()
    {
        var names = KeptName().Matches(s_wordList.Value).Select(match => match.Groups["text"].Value).ToList();
        var found = s_strings.Value
            // A key is named as it's printed, and a palette hint is a key and what it does.
            .Where(entry => !entry.Key.StartsWith("Key_", StringComparison.Ordinal)
                && !entry.Key.StartsWith("PaletteHint", StringComparison.Ordinal))
            .Where(entry =>
            {
                var label = names.Aggregate(
                    entry.Value,
                    (text, name) => text.Replace(name, "name", StringComparison.Ordinal));
                return label.Split(' ').Length <= 4 && CapitalInside().IsMatch(label);
            })
            .Select(entry => $"{entry.Key}: {entry.Value}")
            .ToList();

        Assert.Contains("Team Library", names);
        Assert.Empty(found);
    }

    [Fact]
    public void EveryLevelOfTheAssistantHasItsNameAndDescription()
    {
        var missing = Enum.GetNames<AssistantLevel>()
            .SelectMany(level => new[] { "AssistantPermission_" + level, "AssistantPermissionDescription_" + level })
            .Where(name => !s_strings.Value.ContainsKey(name))
            .ToList();

        Assert.Empty(missing);
    }

    [Fact]
    public void EveryShortcutTheUserCanChangeHasItsNameAndGroup()
    {
        var missing = Keymap.Rebindable
            .SelectMany(command => new[] { Keymap.NameKey(command.Action), Keymap.GroupKey(command.Scope) })
            .Where(name => !s_strings.Value.ContainsKey(name))
            .Distinct()
            .ToList();

        Assert.Empty(missing);
    }

    [Fact]
    public void APaneHasOneNameInTheMenuAndInTheShortcuts()
    {
        var strings = s_strings.Value;

        Assert.Equal(strings["MenuShowObjects.Text"], strings["ShortcutName_toggleTableBrowser"]);
        Assert.Equal(strings["MenuShowHistory.Text"], strings["ShortcutName_toggleHistory"]);
        Assert.Equal(strings["MenuCommandPalette.Text"], strings["ShortcutName_quickSwitcher"]);
        Assert.Equal(strings["HistoryHeader.Text"], strings["MenuShowHistory.Text"]);
        Assert.Equal(strings["SavedQueriesHeader.Text"], strings["MenuShowSavedQueries.Text"]);
        Assert.Equal(strings["AssistantHeader.Text"], strings["MenuShowAssistant.Text"]);
        Assert.Equal(strings["AssistantHeader.Text"], strings["AssistantPage.Content"]);
        Assert.Equal(strings["AssistantHeader.Text"], strings["AiPolicyCard.Header"]);
    }

    [Fact]
    public void ThePackageNamesItselfFromTheStrings()
    {
        var manifest = XDocument.Load(Path.Combine(Sources, "TablePro.App", "Package.appxmanifest"));
        var shown = new List<string>();
        foreach (var element in manifest.Descendants())
        {
            if (element.Name.LocalName is "DisplayName" or "PublisherDisplayName" or "Description")
            {
                shown.Add(element.Value);
            }
            else if (element.Name.LocalName == "VisualElements")
            {
                shown.AddRange(element.Attributes()
                    .Where(attribute => attribute.Name.LocalName is "DisplayName" or "Description")
                    .Select(attribute => attribute.Value));
            }
        }

        Assert.NotEmpty(shown);
        Assert.All(shown, value =>
        {
            Assert.StartsWith("ms-resource:", value, StringComparison.Ordinal);
            Assert.True(s_strings.Value.ContainsKey(value["ms-resource:".Length..]), value);
        });
    }

    private static IEnumerable<string> Files(string pattern) => UiProjects
        .SelectMany(project => Directory.EnumerateFiles(Path.Combine(Sources, project), pattern, SearchOption.AllDirectories))
        .Where(file => !file.Split(Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar)
            .Any(part => part is "bin" or "obj"));

    private static Dictionary<string, string> ReadStrings() => XDocument
        .Load(StringsFile)
        .Root!.Elements("data")
        .ToDictionary(
            data => data.Attribute("name")!.Value,
            data => data.Element("value")?.Value ?? string.Empty,
            StringComparer.OrdinalIgnoreCase);

    // As the list writes it or with a capital first letter. SQL keeps its own words, as in "is not NULL".
    private static Regex WholeWords(string form)
    {
        var words = $"(?:{Regex.Escape(form)}|{Regex.Escape(char.ToUpperInvariant(form[0]) + form[1..])})";
        return new Regex(char.IsLetter(form[0]) ? $@"\b{words}\b(?! NULL)" : words, RegexOptions.CultureInvariant);
    }

    private static bool HasWords(string text) => text.Any(char.IsLetter);

    // An interpolated string counts its own text, not its holes: a join of two worded values is still words to word.
    private static bool IsWorded(string literal) => literal.StartsWith('$')
        ? Hole().Replace(literal[1..].Trim('@', '"'), string.Empty).Any(character => !char.IsWhiteSpace(character))
        : HasWords(literal);

    private static bool Formats(string value)
    {
        try
        {
            _ = string.Format(CultureInfo.InvariantCulture, value, new object?[10]);
            return true;
        }
        catch (FormatException)
        {
            return false;
        }
    }

    private static string Relative(string file) => Path.GetRelativePath(Sources, file);

    private static int Line(string code, int index) => code.AsSpan(0, index).Count('\n') + 1;

    [GeneratedRegex(@"\b(?:Text|Content|Header|Title|Label|Description|PlaceholderText|Message|Subtitle|PaneTitle|PrimaryButtonText|SecondaryButtonText|CloseButtonText|KeyboardAcceleratorTextOverride|OnContent|OffContent)\s*=\s*(?<literal>\$?@?""(?:[^""\\]|\\.)*"")")]
    private static partial Regex ShownAssignment();

    [GeneratedRegex(@"\b(?:AutomationProperties\.Set(?:Name|HelpText|FullDescription|LocalizedControlType|ItemStatus)|ToolTipService\.SetToolTip)\s*\([^,;]+,\s*(?<literal>\$?@?""(?:[^""\\]|\\.)*"")")]
    private static partial Regex ShownSetter();

    [GeneratedRegex(@"[\w.\]\)]+\s*==\s*1\s*\?\s*\(?\s*(?:Strings\.|HostStrings\.|"")")]
    private static partial Regex EnglishPlural();

    [GeneratedRegex(@"\b(?:Strings|HostStrings)\.(?<method>Get|Format|Plural)\(\s*""(?<name>[^""]+)""\s*[,)]")]
    private static partial Regex StringsCall();

    // A refusal names no object and asks nothing.
    [GeneratedRegex(@"^(?:Drop|Truncate|Maintenance|ReplaceSavedQuery|RestoreConfirm)\w*(?<!Refused)Title$")]
    private static partial Regex ObjectQuestion();

    [GeneratedRegex(@"_(?:zero|one|two|few|many)$")]
    private static partial Regex PluralForm();

    [GeneratedRegex(@"\{[^{}]*\}")]
    private static partial Regex Hole();

    [GeneratedRegex(@"^\|[^|\n]*\|(?<not>[^|\n]*)\|\s*$", RegexOptions.Multiline)]
    private static partial Regex WordListRow();

    [GeneratedRegex("`(?<text>[^`]+)`")]
    private static partial Regex InBackticks();

    [GeneratedRegex("^- `(?<text>[^`]+)`", RegexOptions.Multiline)]
    private static partial Regex KeptName();

    // A capital after a full stop or a colon starts a sentence of its own.
    [GeneratedRegex(@"(?<=[^\s.?!:] )[A-Z][a-z]")]
    private static partial Regex CapitalInside();

    [GeneratedRegex(@"PrimaryButtonText = [^;]*""\w*WordsMatch""[^;]*;")]
    private static partial Regex MatchAsDefault();
}
