using SideDesk.Core;

namespace SideDesk.Demo;

/// <summary>Changes nothing. The scenes "wsl", "restart", "blocked", "distro" and "packages" start with that need.</summary>
sealed class DemoLinux(string scene) : ILinuxSetup
{
    public static readonly LinuxDistro Kali = new("kali-linux", "Kali Linux", true, [], true), Ubuntu = new("Ubuntu", "Ubuntu 24.04", false, [], true);
    static readonly string[] ForFull = ["xfwm4", "xfce4-panel", "xfce4-settings", "xfconf", "thunar", "x11-utils"];
    LinuxNeed _need = scene switch { "wsl" => LinuxNeed.Wsl, "restart" => LinuxNeed.Restart, "blocked" => LinuxNeed.Blocked, "distro" => LinuxNeed.Distro, "packages" => LinuxNeed.Packages, _ => LinuxNeed.Nothing };

    bool _installed;

    public async Task<LinuxStatus> LookAsync(string? distro = null, CancellationToken cancel = default)
    {
        await Task.Delay(500, cancel);
        LinuxDistro[] distros = _need < LinuxNeed.Wsl || _need == LinuxNeed.Packages ? [Kali, Ubuntu] : [];
        if (_need == LinuxNeed.Packages) return new(LinuxNeed.Packages, [.. distros.Select(d => d with { Missing = ["tigervnc-standalone-server", "socat", "xdotool", "openbox"] })]);
        if (distro is not null && !_installed) distros = [.. distros.Select(d => d with { MissingForFull = ForFull })];
        return new(_need, distros, _need == LinuxNeed.Blocked ? "Virtualization is turned off in this PC's firmware settings (BIOS). Turn it on there, then check again." : null);
    }

    public async Task InstallWslAsync(CancellationToken cancel = default) { await Task.Delay(1500, cancel); _need = LinuxNeed.Restart; }
    public async Task InstallDistroAsync(IProgress<string>? progress = null, CancellationToken cancel = default) { progress?.Report("Downloading Debian"); await Task.Delay(2500, cancel); _need = LinuxNeed.Nothing; }

    public async Task InstallPackagesAsync(LinuxDistro distro, IProgress<string>? progress = null, CancellationToken cancel = default)
    {
        progress?.Report("Unpacking tigervnc-standalone-server");
        await Task.Delay(2500, cancel);
        if (scene == "packages") throw new InvalidOperationException("Another program is installing something in this Linux. Wait for it to finish, then try again.");
        (_need, _installed) = (LinuxNeed.Nothing, true);
    }

    public string InstallCommand(LinuxDistro distro) => "sudo apt-get install --no-install-recommends " + string.Join(' ', distro.Missing);

    public Task<IReadOnlyList<LinuxApp>> AppsAsync(string distro, CancellationToken cancel = default) =>
        Task.FromResult<IReadOnlyList<LinuxApp>>([new("Files", "thunar"), new("Firefox ESR", "firefox-esr"), new("Mousepad", "mousepad"), new("QTerminal", "qterminal"), new("Wireshark", "wireshark")]);
}
