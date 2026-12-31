using SideDesk.Core.Linux;

namespace SideDesk.Core;

/// <summary>The programs that get an icon at the bottom of a Linux desktop: the first terminal, file manager, browser and text editor that is there.</summary>
public static class LinuxPins
{
    public enum Kind { Terminal, Files, Browser, Editor }

    static readonly (Kind Kind, string[] Programs)[] Known =
    [
        (Kind.Terminal, ["qterminal", "xfce4-terminal", "gnome-terminal", "konsole", "kitty", "alacritty", "xterm"]),
        (Kind.Files, ["thunar", "pcmanfm", "pcmanfm-qt", "nautilus", "dolphin", "nemo"]),
        (Kind.Browser, ["firefox-esr", "firefox", "chromium", "google-chrome-stable", "brave-browser", "vivaldi-stable"]),
        (Kind.Editor, ["mousepad", "gedit", "gnome-text-editor", "kate", "featherpad"]),
    ];

    public static IReadOnlyList<(Kind Kind, LinuxApp App)> Of(IReadOnlyList<LinuxApp> apps)
    {
        string Program(LinuxApp app) => Path.GetFileName(app.Command.Split(' ', 2)[0].Trim('"')).ToLowerInvariant();
        // The menu starts a program that needs a terminal inside one, so its command begins with that terminal.
        bool Inside(LinuxApp app) => LinuxPackages.Terminals.Any(t => app.Command.StartsWith($"{t.Key} {t.Value} ", StringComparison.Ordinal));
        return [.. Known.Select(k => (k.Kind, App: k.Programs.Select(p => apps.FirstOrDefault(a => Program(a) == p && !Inside(a))).FirstOrDefault(a => a is not null))).Where(k => k.App is not null).Select(k => (k.Kind, k.App!))];
    }
}
