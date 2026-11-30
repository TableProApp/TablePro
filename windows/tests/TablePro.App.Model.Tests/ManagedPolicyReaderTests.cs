using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class ManagedPolicyReaderTests
{
    private readonly List<(string Key, string Why)> _reported = [];

    private ManagedPolicy Read(params IPolicyHive[] hives) =>
        ManagedPolicyReader.Read(hives, (key, why) => _reported.Add((key, why)));

    [Fact]
    public void NoKeyLeavesEveryValueAbsent()
    {
        var policy = Read(new Hive(), new Hive());

        Assert.Equal(ManagedPolicy.None, policy);
        Assert.False(policy.IsRefused);
        Assert.Empty(_reported);
    }

    [Fact]
    public void EachKeyIsReadFromTheMachineFirstAndFromTheUserWhereTheMachineHasNone()
    {
        var machine = new Hive
        {
            Values =
            {
                [ManagedPolicyReader.AccountServerUrl] = new(PolicyValueKind.Text, "https://tablepro.example.com"),
                [ManagedPolicyReader.AllowOtherAccountServers] = new(PolicyValueKind.DWord, Number: 0),
            },
        };
        var user = new Hive
        {
            Values =
            {
                [ManagedPolicyReader.AccountServerUrl] = new(PolicyValueKind.Text, "https://other.example.com"),
                [ManagedPolicyReader.UpdateChecksAllowed] = new(PolicyValueKind.DWord, Number: 0),
                [ManagedPolicyReader.UsageDataAllowed] = new(PolicyValueKind.DWord, Number: 1),
            },
        };

        var policy = Read(machine, user);

        Assert.Equal("https://tablepro.example.com", policy.AccountServerUrl);
        Assert.False(policy.AllowOtherAccountServers);
        Assert.False(policy.UpdateChecksAllowed);
        Assert.False(policy.AllowsUpdateChecks);
        Assert.True(policy.UsageDataAllowed);
    }

    [Fact]
    public void AValueOfAnotherTypeCountsAsAbsentEvenWhereTheUserHasOneAndIsReported()
    {
        var machine = new Hive
        {
            Values =
            {
                [ManagedPolicyReader.UpdateChecksAllowed] = new(PolicyValueKind.Text, "0"),
                [ManagedPolicyReader.AllowOtherAccountServers] = new(PolicyValueKind.DWord, Number: 2),
                [ManagedPolicyReader.AccountServerUrl] = new(PolicyValueKind.DWord, Number: 1),
            },
        };
        var user = new Hive
        {
            Values = { [ManagedPolicyReader.UpdateChecksAllowed] = new(PolicyValueKind.DWord, Number: 0) },
        };

        var policy = Read(machine, user);

        Assert.Equal(ManagedPolicy.None, policy);
        Assert.Contains((ManagedPolicyReader.UpdateChecksAllowed, "not_a_boolean"), _reported);
        Assert.Contains((ManagedPolicyReader.AllowOtherAccountServers, "not_a_boolean"), _reported);
        Assert.Contains((ManagedPolicyReader.AccountServerUrl, "not_a_string"), _reported);
    }

    [Fact]
    public void AListComesWholeFromOneHiveSkipsWhatIsNoStringAndAnEmptySubkeyIsNoList()
    {
        var machine = new Hive { Lists = { [ManagedPolicyReader.PersonalSyncProvider] = [] } };
        var user = new Hive
        {
            Lists =
            {
                [ManagedPolicyReader.PersonalSyncProvider] =
                [
                    new(PolicyValueKind.Text, "tablepro-sync"),
                    new(PolicyValueKind.DWord, Number: 1),
                    new(PolicyValueKind.Text, "off"),
                ],
            },
        };

        var policy = Read(machine, user);
        var emptied = Read(machine, new Hive());

        Assert.Equal(["tablepro-sync", "off"], policy.PersonalSyncProvider);
        Assert.Null(emptied.PersonalSyncProvider);
        Assert.Contains((ManagedPolicyReader.PersonalSyncProvider, "entries_not_strings:1"), _reported);
    }

    [Fact]
    public void AKeyThisAppMayNotReadRefusesTheWholePolicy()
    {
        var policy = Read(new Hive { Unreadable = true }, new Hive
        {
            Values = { [ManagedPolicyReader.UpdateChecksAllowed] = new(PolicyValueKind.DWord, Number: 1) },
        });

        Assert.True(policy.IsRefused);
        Assert.False(policy.AllowsUpdateChecks);
        Assert.False(policy.AllowsUsageData);
        Assert.Equal(ManagedPolicy.Refused, policy);
    }

    private sealed class Hive : IPolicyHive
    {
        public bool Unreadable { get; init; }

        public Dictionary<string, PolicyValue> Values { get; } = [];

        public Dictionary<string, IReadOnlyList<PolicyValue>> Lists { get; } = [];

        public PolicyValue? Value(string name) => Values.GetValueOrDefault(name);

        public IReadOnlyList<PolicyValue>? List(string name) => Lists.GetValueOrDefault(name);
    }
}
