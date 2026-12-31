using System.Text.Json;

namespace SideDesk.Core;

/// <summary>The icons that the user keeps at the bottom of a desktop. Until they change something, these are the usual ones.</summary>
public sealed class PinnedApps(string folder)
{
    const string Apps = @"shell:AppsFolder\";

    /// <summary>Stands for the default browser, whichever that is when the icons are shown.</summary>
    public static readonly AppChoice Browser = new("Default browser", "", new("default-browser", "", null));

    readonly string _file = Path.Combine(folder, "icons.json");
    List<AppChoice>? _all;

    public IReadOnlyList<AppChoice> All => _all ??= Read() ?? Usual();

    public void Add(AppChoice app)
    {
        if (All.All(a => a.Start != app.Start)) Save([.. All, app]);
    }

    public void Remove(AppChoice app) => Save([.. All.Where(a => a.Start != app.Start)]);

    /// <param name="by">1 to the right, -1 to the left.</param>
    public void Move(AppChoice app, int by)
    {
        List<AppChoice> all = [.. All];
        var at = all.FindIndex(a => a.Start == app.Start);
        if (at < 0 || at + by < 0 || at + by >= all.Count) return;
        (all[at], all[at + by]) = (all[at + by], all[at]);
        Save(all);
    }

    void Save(List<AppChoice> all)
    {
        _all = all;
        Directory.CreateDirectory(folder);
        File.WriteAllText(_file, JsonSerializer.Serialize(all));
    }

    List<AppChoice>? Read()
    {
        try { return JsonSerializer.Deserialize<List<AppChoice?>>(File.ReadAllText(_file))?.OfType<AppChoice>().Where(a => a is { Name: not null, Place: not null, Start.Command: not null }).ToList(); }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or JsonException) { return null; }
    }

    static List<AppChoice> Usual()
    {
        var (home, system) = (Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), Environment.GetFolderPath(Environment.SpecialFolder.System));
        AppChoice Program(string name, string file) => new(name, Path.Combine(system, file), new(Path.Combine(system, file), "", home));
        return
        [
            new("File Explorer", Apps + "Microsoft.Windows.Explorer", new(home, "", null)),
            Browser,
            Program("PowerShell", @"WindowsPowerShell\v1.0\powershell.exe"),
            Program("Command Prompt", "cmd.exe"),
            new("Settings", Apps + "windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel", new("ms-settings:", "", null)),
        ];
    }
}
