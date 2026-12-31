using System.Text.RegularExpressions;

namespace SideDesk.Core.Linux;

/// <summary>Reads the menu entries that <see cref="LinuxCheck.MenuProbe"/> prints.</summary>
public static class LinuxMenu
{
    public static IReadOnlyList<LinuxApp> Read(string output)
    {
        string? terminal = null;
        var absent = new HashSet<string>();
        // By id, because an entry of the user replaces the system's, also to hide it.
        var entries = new Dictionary<string, (int Rank, Dictionary<string, string> Values)>();
        Dictionary<string, string>? values = null;
        var inEntry = false;
        foreach (var line in output.Split('\n').Select(l => l.TrimEnd('\r')))
        {
            if (Regex.Match(line, @"^==> (/.*?/applications)/(.+)\.desktop <==$") is { Success: true } file)
            {
                values = [];
                inEntry = false;
                var id = file.Groups[2].Value.Replace('/', '-');
                var rank = file.Groups[1].Value switch { "/usr/share/applications" => 0, "/usr/local/share/applications" => 1, _ => 2 };
                if (!entries.TryGetValue(id, out var other) || other.Rank <= rank) entries[id] = (rank, values);
            }
            else if (values is null)
            {
                if (line.StartsWith("terminal ", StringComparison.Ordinal)) terminal = line[9..];
                else if (line.StartsWith("absent ", StringComparison.Ordinal)) absent.Add(line[7..]);
            }
            else if (line.StartsWith('[')) inEntry = line.TrimEnd() == "[Desktop Entry]";
            else if (inEntry && line.IndexOf('=') is > 0 and var split) values.TryAdd(line[..split].TrimEnd(), line[(split + 1)..].Trim());
        }
        return entries.Values.Select(e => App(e.Values, terminal, absent)).OfType<LinuxApp>()
            .OrderBy(a => a.Name, StringComparer.CurrentCultureIgnoreCase).ThenBy(a => a.Command, StringComparer.Ordinal)
            .DistinctBy(a => a.Name, StringComparer.CurrentCultureIgnoreCase).ToList();
    }

    static LinuxApp? App(Dictionary<string, string> entry, string? terminal, HashSet<string> absent)
    {
        bool Is(string key) => entry.GetValueOrDefault(key) == "true";
        // An entry for one kind of desktop is a settings page that does nothing without it.
        if (entry.GetValueOrDefault("Type") != "Application" || Is("NoDisplay") || Is("Hidden") || entry.ContainsKey("OnlyShowIn")) return null;
        if (entry.GetValueOrDefault("TryExec") is { } needed && absent.Contains(needed)) return null;
        if (entry.GetValueOrDefault("Name") is not { Length: > 0 } name || entry.GetValueOrDefault("Exec") is not { Length: > 0 } exec) return null;
        var command = Command(Unescape(exec));
        if (!Is("Terminal")) return new(Unescape(name), command == "xterm" ? $"xterm {LinuxPackages.XtermFont}" : command);
        return terminal is null ? null : new(Unescape(name), $"{terminal} {LinuxPackages.Terminals[terminal]} {command}");
    }

    /// <summary>The arguments of an entry, whose rules for quotes are its own, written for sh and without the %-codes.</summary>
    static string Command(string exec)
    {
        var arguments = new List<string>();
        foreach (Match match in Regex.Matches(exec, """(?:"(?:\\.|[^"\\])*"|'[^']*'|\\.|[^\s"'\\])+"""))
        {
            var argument = Regex.Replace(match.Value, """"("(?:\\.|[^"\\])*")|'([^']*)'|\\(.)"""", m =>
                m.Groups[1].Success ? Regex.Replace(m.Value[1..^1], @"\\(.)", "$1") : m.Groups[2].Value + m.Groups[3].Value);
            var plain = Regex.Replace(argument, "%([a-zA-Z%])", m => m.Value == "%%" ? "%" : "");
            if (plain.Length == 0 && argument.Length > 0) continue;
            arguments.Add(Regex.IsMatch(plain, @"^[\w@%+=:,./-]+$") ? plain : $"'{plain.Replace("'", @"'\''")}'");
        }
        return string.Join(' ', arguments);
    }

    static string Unescape(string value) => Regex.Replace(value, @"\\([sntr\\])", m => m.Groups[1].Value switch { "s" => " ", "n" => "\n", "t" => "\t", "r" => "\r", _ => "\\" });
}
