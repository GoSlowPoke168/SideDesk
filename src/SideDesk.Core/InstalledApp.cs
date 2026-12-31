namespace SideDesk.Core;

/// <summary>How the engine starts an app. A null folder is the engine's own.</summary>
public sealed record AppStart(string Command, string Args, string? Folder);

/// <summary>An entry of Windows' own list of apps.</summary>
/// <param name="Target">The file its shortcut points to; null for a Store app.</param>
public sealed record InstalledApp(string Id, string Name, string? Target, string? Args)
{
    static readonly string Home = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), Windows = Environment.GetFolderPath(Environment.SpecialFolder.Windows);
    static readonly string[] Startable = [".exe", ".msc", ".bat", ".cmd"];

    bool IsExplorer => Id == "Microsoft.Windows.Explorer";

    /// <summary>A program is started directly, because only then does a browser get a profile of its own.</summary>
    public AppStart Start =>
        IsExplorer ? new(Home, "", null)
        : Target?.EndsWith(".exe", StringComparison.OrdinalIgnoreCase) == true
            ? new(Target, Args ?? "", Target.StartsWith(Windows, StringComparison.OrdinalIgnoreCase) ? Home : Path.GetDirectoryName(Target))
            : new(@"shell:AppsFolder\" + Id, "", null);

    public AppChoice Choice => new(Name, @"shell:AppsFolder\" + Id, Start);

    /// <summary>The ones worth choosing, by name: no uninstallers, web links or help files.</summary>
    public static IReadOnlyList<InstalledApp> Offer(IEnumerable<InstalledApp> all) =>
        [.. all.Where(a => a.IsExplorer || (a.Target is null ? a.Id.Contains('!') : a.IsProgram)).OrderBy(a => a.Name, StringComparer.CurrentCultureIgnoreCase)];

    bool IsProgram
    {
        get
        {
            var file = Path.GetFileName(Target!);
            return Startable.Contains(Path.GetExtension(file).ToLowerInvariant()) && !Name.Contains("uninstall", StringComparison.OrdinalIgnoreCase)
                && !file.StartsWith("unins", StringComparison.OrdinalIgnoreCase) && !file.Equals("msiexec.exe", StringComparison.OrdinalIgnoreCase) && !file.Equals("SideDesk.exe", StringComparison.OrdinalIgnoreCase);
        }
    }
}
