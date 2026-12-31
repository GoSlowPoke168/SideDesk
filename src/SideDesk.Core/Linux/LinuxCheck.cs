using System.Text.RegularExpressions;

namespace SideDesk.Core.Linux;

/// <summary>Decides what stands between this PC and a Linux desktop.</summary>
public static class LinuxCheck
{
    public const string OwnName = "SideDesk";
    public const string OwnUser = "sidedesk";
    /// <summary>The first release that isn't a test version and can add a distro under another name.</summary>
    public static readonly Version Oldest = new(2, 4, 10);
    /// <summary>Tells SideDesk's own distro from one of the user's with the same name. Not in SideDesk's data folder, which uninstalling deletes.</summary>
    public static readonly string OwnFolder = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "wsl", OwnName);

    public const string TooOld = "The WSL on this PC is too old.";
    const string FirmwareOff = "Virtualization is turned off on this PC, and Linux needs it. Turn it on in the PC's BIOS settings, where it may be called Intel VT-x, AMD-V or SVM.";
    const string HypervisorOff = "Windows isn't using this PC's virtualization, and Linux needs it. Restart the PC. If that doesn't help, run this in a terminal opened as administrator, then restart again: bcdedit /set hypervisorlaunchtype auto";
    const string PolicyOff = "This PC's administrator has turned WSL off. Ask them to allow it.";

    // Windows' folders are left out of PATH: they are slow to search from Linux.
    const string SearchPath = "PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin:/usr/local/games:/usr/games\n";

    public static readonly string Probe = $"{SearchPath}for p in {string.Join(' ', LinuxPackages.Programs)}; do command -v $p >/dev/null 2>&1 && echo \"has $p\"; done\necho end\n";

    public static readonly string MenuProbe = $$"""
        {{SearchPath}}for t in {{string.Join(' ', LinuxPackages.Terminals.Keys)}}; do command -v $t >/dev/null 2>&1 && echo "terminal $t" && break; done
        set -- /usr/share/applications /usr/local/share/applications "$HOME/.local/share/applications"
        find -L "$@" -name '*.desktop' -exec sed -n 's/^TryExec *= *//p' {} + 2>/dev/null | sort -u | while IFS= read -r p; do command -v "$p" >/dev/null 2>&1 || echo "absent $p"; done
        find -L "$@" -name '*.desktop' -exec tail -v -n +1 {} + 2>/dev/null
        echo
        echo end

        """.ReplaceLineEndings("\n");

    public static LinuxStatus Look(WslFacts facts, string? distro)
    {
        var blocked = !facts.Allowed ? PolicyOff : facts.Hypervisor ? null : facts.Firmware ? HypervisorOff : FirmwareOff;
        if (!facts.Components || !facts.Installed)
            return facts.RestartNoted || (facts.Installed && facts.ServicingRestart) ? new(LinuxNeed.Restart, [])
                : new(LinuxNeed.Wsl, [], blocked == HypervisorOff ? null : blocked);
        if (!facts.Hypervisor && (facts.RestartNoted || facts.ServicingRestart)) return new(LinuxNeed.Restart, []);
        if (blocked is not null) return new(LinuxNeed.Blocked, [], blocked);

        var known = facts.Distros.Where(d => d.Installed && !IsHelper(d.Name) && !IsUnfinished(d)).ToList();
        var usable = known.Where(d => d.Wsl2).ToList();
        var titles = usable.Select(Title).ToList();
        var distros = usable.Zip(titles, (d, title) =>
            new LinuxDistro(d.Name, Regex.IsMatch(d.Name, "^" + Regex.Escape(title.Split(' ')[0]), RegexOptions.IgnoreCase) && titles.Count(t => t == title) == 1 ? title : $"{title} ({d.Name})",
                Same(d.Name, facts.Default), [], false)).ToList();

        if (distro is not null && !usable.Any(d => Same(d.Name, distro)))
            return new(LinuxNeed.Distro, distros, known.Find(d => Same(d.Name, distro)) is { } old ? Wsl1(old.Name) : $"{distro} can't be used. It was removed, or isn't finished.");
        if (distros.Count > 0) return new(LinuxNeed.Nothing, distros);
        return IsOld(facts) ? new(LinuxNeed.Wsl, [], TooOld)
            : new(LinuxNeed.Distro, [], known.Count > 0 ? Wsl1(known[0].Name) : null);
    }

    /// <summary>Adds to <paramref name="status"/> what <see cref="Probe"/> found in <paramref name="distro"/>.</summary>
    public static LinuxStatus Read(LinuxStatus status, LinuxDistro distro, string output)
    {
        var has = output.Split('\n').Select(l => l.Trim()).Where(l => l.StartsWith("has ", StringComparison.Ordinal)).Select(l => l[4..]).ToHashSet();
        var (missing, manager) = LinuxPackages.Missing(has);
        var looked = distro with { Missing = missing, CanInstall = manager == "apt-get", MissingForFull = LinuxPackages.Missing(has, full: true).Packages };
        return new(missing.Count > 0 ? LinuxNeed.Packages : LinuxNeed.Nothing, status.Distros.Select(d => d == distro ? looked : d).ToList(),
            missing.Count == 0 || looked.CanInstall ? null
            : LinuxPackages.ManualCommand(manager, missing) is { } command ? $"SideDesk can't add programs to {distro.Title} itself. Run this in a terminal: wsl -d {distro.Name} -u root {command}"
            : $"SideDesk can't add programs to {distro.Title} itself. Add these yourself: {string.Join(", ", missing)}");
    }

    /// <summary>Why WSL can't run here, when that is what <paramref name="output"/> of wsl.exe says.</summary>
    public static string? Blocked(string output) => WslCode(output) switch
    {
        "HCS_E_HYPERV_NOT_INSTALLED" or "HCS_E_SERVICE_NOT_AVAILABLE" or "WSL_E_VIRTUAL_MACHINE_PLATFORM_REQUIRED" or "WSL_E_VM_MODE_NOT_SUPPORTED" or "0x80370102" => FirmwareOff,
        "ERROR_ACCESS_DISABLED_BY_POLICY" => PolicyOff,
        _ => null,
    };

    /// <summary>The last part of WSL's own error code, the only words in its messages that aren't translated.</summary>
    public static string? WslCode(string output) => Regex.Match(output, @"\bWsl(?:/\w+)*/(\w+)") is { Success: true } code ? code.Groups[1].Value : null;

    public static bool Same(string? a, string? b) => string.Equals(a, b, StringComparison.OrdinalIgnoreCase);
    public static bool IsOld(WslFacts facts) => facts.Version is null || facts.Version < Oldest;
    public static bool IsOwn(WslDistro distro) => Same(distro.Name, OwnName) && Same(distro.Folder.TrimEnd('\\'), OwnFolder);
    static bool IsUnfinished(WslDistro distro) => IsOwn(distro) && distro.DefaultUid == 0;
    static bool IsHelper(string name) => Regex.IsMatch(name, "^(docker-desktop|rancher-desktop|podman-)", RegexOptions.IgnoreCase);
    static string Wsl1(string name) => $"{name} runs on WSL 1, and SideDesk needs WSL 2. To change it, run this in a terminal: wsl --set-version {name} 2";

    static string Title(WslDistro distro) => distro.Flavor?.ToLowerInvariant() switch
    {
        "ubuntu" => $"Ubuntu {distro.OsVersion}".Trim(),
        "debian" => $"Debian {distro.OsVersion}".Trim(),
        "fedora" => $"Fedora {distro.OsVersion}".Trim(),
        "kali" => "Kali Linux",
        "arch" => "Arch Linux",
        "opensuse-leap" => $"openSUSE Leap {distro.OsVersion}".Trim(),
        "opensuse-tumbleweed" => "openSUSE Tumbleweed",
        _ => distro.Name,
    };
}
