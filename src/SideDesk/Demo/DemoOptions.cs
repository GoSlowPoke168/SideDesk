using Microsoft.UI.Xaml;

namespace SideDesk.Demo;

/// <summary>SideDesk.exe --demo [scene] [--size 1200x844] [--theme light] [--open codex,history,mini,you,task,stop,connect,connecting,other,app,settings,news,update,offer] [--behind] [--log file]</summary>
sealed class DemoOptions
{
    public string Scene { get; private init; } = "auto";
    public (int Width, int Height)? Size { get; private init; }
    public ApplicationTheme? Theme { get; private init; }
    public string[] Open { get; private init; } = [];
    /// <summary>Under every other window and never active, so that a check does not disturb the user.</summary>
    public bool Behind { get; private init; }
    public string? Log { get; private init; }

    public static DemoOptions? Parse(string[] args)
    {
        var at = Array.IndexOf(args, "--demo");
        if (at < 0) return null;
        string? After(string name) => Array.IndexOf(args, name) is >= 0 and var i && i + 1 < args.Length && !args[i + 1].StartsWith("--") ? args[i + 1] : null;
        var size = After("--size")?.Split('x').Select(int.Parse).ToArray();
        return new()
        {
            Scene = After("--demo") ?? "auto",
            Size = size is [var w, var h] ? (w, h) : null,
            Theme = After("--theme") switch { "light" => ApplicationTheme.Light, "dark" => ApplicationTheme.Dark, _ => null },
            Open = After("--open")?.Split(',') ?? [],
            Behind = args.Contains("--behind"),
            Log = After("--log"),
        };
    }
}
