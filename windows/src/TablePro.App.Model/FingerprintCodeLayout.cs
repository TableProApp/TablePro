using TablePro.Interop;

namespace TablePro.App.Model;

public readonly record struct ModuleRun(int Row, int Column, int Length);

// Four effective pixels a module, as every fingerprint gets, land on whole pixels at each 25% scale step (ADR 0045).
public sealed record FingerprintCodeLayout(int ModuleSide, int Side, IReadOnlyList<ModuleRun> Runs)
{
    public const int QuietModules = 4;
    public const int MaxSide = 168;

    public int Margin => QuietModules * ModuleSide;

    public static FingerprintCodeLayout For(QrModules modules)
    {
        ArgumentNullException.ThrowIfNull(modules);
        if (modules.Size <= 0 || modules.Dark.Count != modules.Size * modules.Size)
        {
            throw new ArgumentException("the modules are not a square", nameof(modules));
        }

        var across = modules.Size + (2 * QuietModules);
        var moduleSide = Math.Max(1, MaxSide / across);
        return new FingerprintCodeLayout(moduleSide, moduleSide * across, DarkRuns(modules));
    }

    private static List<ModuleRun> DarkRuns(QrModules modules)
    {
        var runs = new List<ModuleRun>();
        for (var row = 0; row < modules.Size; row++)
        {
            var start = -1;
            for (var column = 0; column <= modules.Size; column++)
            {
                var dark = column < modules.Size && modules.Dark[(row * modules.Size) + column];
                if (dark && start < 0)
                {
                    start = column;
                }
                else if (!dark && start >= 0)
                {
                    runs.Add(new ModuleRun(row, start, column - start));
                    start = -1;
                }
            }
        }

        return runs;
    }
}
