using System.Reflection;
using System.Text.RegularExpressions;
using System.Xml.Linq;

namespace TablePro.App.Model.Tests;

// windows/policy is what an administrator loads into Group Policy or an MDM, so it writes exactly what the reader reads.
public sealed partial class PolicyTemplateTests
{
    private static readonly XNamespace Policy = "http://schemas.microsoft.com/GroupPolicy/2006/07/PolicyDefinitions";

    private static readonly string Folder = Path.Combine(
        typeof(PolicyTemplateTests).Assembly.GetCustomAttributes<AssemblyMetadataAttribute>()
            .Single(attribute => attribute.Key == "Sources").Value!,
        "..",
        "policy");

    private static readonly XDocument Admx = XDocument.Load(Path.Combine(Folder, "TablePro.admx"));

    private static readonly XDocument Adml = XDocument.Load(Path.Combine(Folder, "en-US", "TablePro.adml"));

    [Fact]
    public void EveryKeyTheReaderReadsHasOnePolicyUnderItsKey()
    {
        var policies = Admx.Descendants(Policy + "policy").ToList();

        Assert.Equal(
            [
                ManagedPolicyReader.AccountServerUrl,
                ManagedPolicyReader.AllowOtherAccountServers,
                ManagedPolicyReader.PersonalSyncProvider,
                ManagedPolicyReader.UsageDataAllowed,
                ManagedPolicyReader.UpdateChecksAllowed,
            ],
            policies.Select(policy => (string)policy.Attribute("name")!));
        Assert.All(policies, policy =>
        {
            Assert.Equal(ManagedPolicyReader.KeyPath, (string?)policy.Attribute("key"));
            Assert.Equal("Both", (string?)policy.Attribute("class"));
        });
    }

    [Fact]
    public void EachValueIsWrittenAsTheReaderTakesIt()
    {
        var byName = Admx.Descendants(Policy + "policy").ToDictionary(policy => (string)policy.Attribute("name")!);

        var server = byName[ManagedPolicyReader.AccountServerUrl].Descendants(Policy + "text").Single();
        Assert.Equal(ManagedPolicyReader.AccountServerUrl, (string?)server.Attribute("valueName"));
        var list = byName[ManagedPolicyReader.PersonalSyncProvider].Descendants(Policy + "list").Single();
        Assert.Equal(ManagedPolicyReader.KeyPath + @"\" + ManagedPolicyReader.PersonalSyncProvider, (string?)list.Attribute("key"));
        Assert.Equal(string.Empty, (string?)list.Attribute("valuePrefix"));
        foreach (var name in new[]
        {
            ManagedPolicyReader.AllowOtherAccountServers,
            ManagedPolicyReader.UsageDataAllowed,
            ManagedPolicyReader.UpdateChecksAllowed,
        })
        {
            var flag = byName[name];
            Assert.Equal(name, (string?)flag.Attribute("valueName"));
            Assert.Equal("1", (string?)flag.Element(Policy + "enabledValue")!.Element(Policy + "decimal")!.Attribute("value"));
            Assert.Equal("0", (string?)flag.Element(Policy + "disabledValue")!.Element(Policy + "decimal")!.Attribute("value"));
        }
    }

    [Fact]
    public void EveryStringAndPresentationTheTemplateNamesIsInItsLanguageFile()
    {
        var strings = Adml.Descendants(Policy + "string").Select(item => (string)item.Attribute("id")!).ToHashSet();
        var presentations = Adml.Descendants(Policy + "presentation").Select(item => (string)item.Attribute("id")!).ToHashSet();
        var references = Admx.Descendants().Attributes().Select(attribute => Reference().Match(attribute.Value))
            .Where(match => match.Success)
            .ToList();

        Assert.NotEmpty(references);
        Assert.All(references, match => Assert.Contains(
            match.Groups["id"].Value,
            match.Groups["table"].Value == "string" ? strings : presentations));
        var elements = Admx.Descendants(Policy + "elements").Elements().Select(item => (string)item.Attribute("id")!);
        var bound = Adml.Descendants(Policy + "presentation").Elements().Select(item => (string)item.Attribute("refId")!);
        Assert.Equal(elements.Order(StringComparer.Ordinal), bound.Order(StringComparer.Ordinal));
    }

    [GeneratedRegex(@"^\$\((?<table>string|presentation)\.(?<id>[A-Za-z0-9_]+)\)$")]
    private static partial Regex Reference();
}
