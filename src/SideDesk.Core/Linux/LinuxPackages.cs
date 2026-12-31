using System.Text.RegularExpressions;

namespace SideDesk.Core.Linux;

/// <summary>The programs a desktop needs, and what apt says about adding them.</summary>
public static class LinuxPackages
{
    /// <summary>Its own font is a tiny bitmap.</summary>
    public const string XtermFont = "-fa Monospace -fs 11";

    /// <summary>Terminals that take a program and its arguments, and the words that go before those.</summary>
    public static readonly IReadOnlyDictionary<string, string> Terminals = new Dictionary<string, string>
    {
        ["xterm"] = XtermFont + " -e",
        ["qterminal"] = "-e",
        ["konsole"] = "-e",
        ["xfce4-terminal"] = "-x",
        ["mate-terminal"] = "-x",
        ["gnome-terminal"] = "--",
    };

    static readonly string[] Managers = ["apt-get", "dnf", "zypper", "pacman"];

    /// <summary>The programs of which one is enough, then its package for each of <see cref="Managers"/>, then its name.</summary>
    static readonly (string[] Any, string[] Packages, string Name)[] Needs =
    [
        (["Xvnc"], ["tigervnc-standalone-server", "tigervnc-server-minimal", "xorg-x11-Xvnc", "tigervnc"], "Xvnc"),
        (["socat"], ["socat", "socat", "socat", "socat"], "socat"),
        (["xdotool"], ["xdotool", "xdotool", "xdotool", "xdotool"], "xdotool"),
        (["xfwm4", "openbox"], ["openbox", "openbox", "openbox", "openbox"], "openbox"),
        ([.. Terminals.Keys], ["xterm", "xterm", "xterm", "xterm"], "xterm"),
    ];

    /// <summary>What a taskbar and menu need besides, as in <see cref="Needs"/>.</summary>
    static readonly (string[] Any, string[] Packages, string Name)[] FullNeeds =
    [
        (["xfwm4"], ["xfwm4", "xfwm4", "xfwm4", "xfwm4"], "xfwm4"),
        (["xfce4-panel"], ["xfce4-panel", "xfce4-panel", "xfce4-panel", "xfce4-panel"], "xfce4-panel"),
        (["xfsettingsd"], ["xfce4-settings", "xfce4-settings", "xfce4-settings", "xfce4-settings"], "xfce4-settings"),
        (["xfconf-query"], ["xfconf", "xfconf", "xfconf", "xfconf"], "xfconf"),
        (["thunar"], ["thunar", "Thunar", "thunar", "thunar"], "thunar"),
        (["dbus-daemon"], ["dbus", "dbus-daemon", "dbus-1-daemon", "dbus"], "dbus"),
        (["xprop"], ["x11-utils", "xprop", "xprop", "xorg-xprop"], "xprop"),
    ];

    public static IEnumerable<string> Programs => Managers.Concat(Needs.Concat(FullNeeds).SelectMany(n => n.Any)).Distinct();

    /// <param name="full">What a full desktop needs besides.</param>
    public static (IReadOnlyList<string> Packages, string? Manager) Missing(ISet<string> programs, bool full = false)
    {
        var manager = Array.FindIndex(Managers, programs.Contains);
        return ((full ? FullNeeds : Needs).Where(n => !n.Any.Any(programs.Contains)).Select(n => manager < 0 ? n.Name : n.Packages[manager]).ToList(), manager < 0 ? null : Managers[manager]);
    }

    public static string? ManualCommand(string? manager, IReadOnlyList<string> packages) =>
        manager is null ? null : $"{manager} {(manager == "pacman" ? "-S" : "install")} {string.Join(' ', packages)}";

    /// <summary>Why the plan that "apt-get -s" printed must not be carried out; null when it only adds packages.</summary>
    public static string? Objection(LinuxDistro distro, string plan)
    {
        var removed = Names(plan, @"^Remv (\S+)");
        if (removed.Count > 0) return $"Nothing was changed. Adding this would remove {List(removed)} from {distro.Title}.";
        var updated = Names(plan, @"^Inst (\S+) \[");
        return updated.Count == 0 ? null
            : $"Nothing was changed. Adding this would also update {List(updated)} in {distro.Title}. Update it yourself first: open a terminal, run wsl -d {distro.Name} -u root, then apt update and apt full-upgrade. Then try again.";
    }

    static List<string> Names(string plan, string line) => Regex.Matches(plan, line, RegexOptions.Multiline).Select(m => m.Groups[1].Value).ToList();
    static string List(List<string> names) => names.Count <= 3 ? string.Join(", ", names) : $"{string.Join(", ", names.Take(3))} and {names.Count - 3} more";

    /// <summary>The package lists are older than what the servers have now.</summary>
    public static bool IsStale(string output) => Regex.IsMatch(output, @"Unable to locate package|has no installation candidate|\b404 +Not Found");

    /// <summary>A line of apt in plain words; null for one that says nothing new.</summary>
    public static string? Step(string line)
    {
        var match = Regex.Match(line, @"^(?:(Get):\d+ \S+ \S+ \S+ ([^\s:]+)\S* \S+ \S+ \[|(Unpacking|Setting up) ([^\s:]+))");
        return !match.Success ? null : match.Groups[1].Success ? "Downloading " + match.Groups[2].Value : $"{match.Groups[3].Value} {match.Groups[4].Value}";
    }

    public static string Failure(LinuxDistro distro, string output)
    {
        bool Says(string words) => Regex.IsMatch(output, words, RegexOptions.IgnoreCase);
        var root = $"wsl -d {distro.Name} -u root ";
        if (Says("Could not get lock|Unable to acquire the dpkg|Unable to lock")) return $"{distro.Title} is already adding or updating programs. Wait until that is done, then try again.";
        if (Says("No space left on device|enough free space")) return "The disk is full. Free some space, then try again.";
        if (Says("dpkg was interrupted")) return $"An earlier install in {distro.Title} was cut off. Run this in a terminal, then try again: {root}dpkg --configure -a";
        if (Says("--fix-broken")) return $"Some programs in {distro.Title} are broken. Run this in a terminal, then try again: {root}apt --fix-broken install";
        if (Says("held broken packages")) return $"The programs don't fit together with what is in {distro.Title}. Update it first, then try again.";
        if (Says("remove is disabled")) return $"Nothing was changed. Adding this would remove other programs from {distro.Title}.";
        if (Says("Temporary failure resolving|Could not resolve|Could not connect|Connection timed out|Connection failed|Network is unreachable")) return $"{distro.Title} can't reach the internet. Check the connection, then try again.";
        return $"The programs could not be added to {distro.Title}: {Said(output)}";
    }

    /// <summary>The most telling line of a failed command.</summary>
    public static string Said(string output)
    {
        var lines = output.Split('\n', StringSplitOptions.TrimEntries | StringSplitOptions.RemoveEmptyEntries);
        return lines.LastOrDefault(l => l.StartsWith("E: ", StringComparison.Ordinal))?[3..] ?? LinuxCheck.WslCode(output) ?? lines.LastOrDefault() ?? "no reason was given.";
    }
}
