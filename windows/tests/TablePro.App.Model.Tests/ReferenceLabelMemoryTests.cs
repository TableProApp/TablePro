using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class ReferenceLabelMemoryTests : IDisposable
{
    private static readonly TableName Users = new("public", "users");

    private readonly string _directory = Directory.CreateTempSubdirectory("tablepro-labels-").FullName;

    private string File => Path.Combine(_directory, "reference-labels.json");

    public void Dispose() => Directory.Delete(_directory, recursive: true);

    [Fact]
    public void KeysAloneIsAChoiceAndNotTheSameAsNone()
    {
        var memory = new ReferenceLabelMemory(File);
        Assert.Null(memory.Recall("id:a", "shop", Users));

        memory.Remember("id:a", "shop", Users, []);
        Assert.Equal([], new ReferenceLabelMemory(File).Recall("id:a", "shop", Users)!);

        memory.Remember("id:a", "shop", Users, ["name", "email"]);
        Assert.Equal(["name", "email"], new ReferenceLabelMemory(File).Recall("id:a", "shop", Users)!);
        Assert.Null(memory.Recall("id:a", "crm", Users));
        Assert.Null(memory.Recall("id:b", "shop", Users));
    }

    [Fact]
    public void ADroppedTableSchemaDatabaseOrConnectionTakesItsChoicesWithIt()
    {
        var memory = new ReferenceLabelMemory(File);
        var orders = new TableName("sales", "orders");
        memory.Remember("id:a", "shop", Users, ["name"]);
        memory.Remember("id:a", "shop", orders, ["number"]);
        memory.Remember("id:a", "crm", Users, ["name"]);
        memory.Remember("id:b", "shop", Users, ["name"]);
        Assert.Equal(["public", "sales"], memory.SchemasWithLabels("id:a", "shop"));

        memory.ForgetTable("id:a", "shop", Users);
        memory.ForgetSchema("id:a", "shop", "sales");
        memory.ForgetDatabase("id:a", "crm");
        memory.ForgetConnections(["id:b"]);

        Assert.Empty(new ReferenceLabelMemory(File).Connections());
    }
}
