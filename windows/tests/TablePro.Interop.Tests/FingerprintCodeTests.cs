namespace TablePro.Interop.Tests;

public sealed class FingerprintCodeTests
{
    // The code macOS's CIQRCodeGenerator draws for this text at level M, its one-module margin cut off.
    private static readonly string[] CoreImageCode =
    [
        "#######..#..#..#.#..#.#######",
        "#.....#.#.#.#..#.####.#.....#",
        "#.###.#...#..####.##..#.###.#",
        "#.###.#..#..####.###..#.###.#",
        "#.###.#.##.#.##.#..##.#.###.#",
        "#.....#..#..#.#.###...#.....#",
        "#######.#.#.#.#.#.#.#.#######",
        "..........#.#.#...###........",
        "#.#.#.#..#..#..#.###....#..#.",
        "###.##..##.#..######.....#..#",
        "#....###..#...##.##.#.#.#.##.",
        "#...#..###.###.#.###...##.#..",
        "...##.###.....#...##...###...",
        ".###.#..#.#.##.##.##.#####.#.",
        "....####..##..##...#...##..##",
        ".###...#.###.#.#.##.#.#..#...",
        "#.#.####.##.#.#...##.###..###",
        "..##.#.##.##...#####.###.####",
        "#.#######.#.##..###.....#.#.#",
        ".####....#.##...#.##.##..##.#",
        "#..#..#.#......##..########.#",
        "........#.####.###..#...#.#..",
        "#######.......##...##.#.####.",
        "#.....#..#.######..##...##.#.",
        "#.###.#.#.....#..#..#####.##.",
        "#.###.#..####.######..####...",
        "#.###.#.####..........#..#..#",
        "#.....#....##....#.######.###",
        "#######.#######..#..#####...#",
    ];

    [Fact]
    public void AFingerprintGivesTheCodeTheMacDraws()
    {
        var modules = TableProCore.FingerprintQrModules("TPF1:7ZQ3M0V9K2H8T4XWB6N1C5RYD7JA3G9PFE2S8KMV0QHT4WXA9BC0");

        var rows = modules.Dark
            .Chunk(modules.Size)
            .Select(row => string.Concat(row.Select(dark => dark ? '#' : '.')));
        Assert.Equal(CoreImageCode, rows);
    }

    [Fact]
    public void TextThatIsNotAFingerprintThrowsWithItsCode()
    {
        var error = Assert.Throws<TableProException>(() => TableProCore.FingerprintQrModules("https://tablepro.app"));

        Assert.Equal("keys.encoding", error.Code);
    }
}
