namespace SideDesk.Core;

/// <summary>What stands between this PC and a Linux desktop, in the order in which it is solved.</summary>
public enum LinuxNeed
{
    Nothing,
    /// <summary>WSL isn't installed; adding it takes an administrator and usually a restart.</summary>
    Wsl,
    Restart,
    /// <summary>WSL can't run here, for example because virtualization is off.</summary>
    Blocked,
    /// <summary>WSL has no Linux in it that can show a desktop.</summary>
    Distro,
    Packages,
}

/// <param name="Missing">The packages that a desktop needs and this Linux doesn't have, as its own package names.</param>
/// <param name="CanInstall">False when its package manager isn't one SideDesk knows.</param>
/// <param name="MissingForFull">Those that a taskbar and menu need besides; null while unknown.</param>
public sealed record LinuxDistro(string Name, string Title, bool IsDefault, IReadOnlyList<string> Missing, bool CanInstall, IReadOnlyList<string>? MissingForFull = null);

public sealed record LinuxStatus(LinuxNeed Need, IReadOnlyList<LinuxDistro> Distros, string? Detail = null);

/// <summary>A program with a menu entry in Linux.</summary>
public sealed record LinuxApp(string Name, string Command);

/// <summary>Looks at WSL and adds what is missing. Must only be used from the user's own Windows session. Failures are InvalidOperationException with words for the user.</summary>
public interface ILinuxSetup
{
    /// <summary>Doesn't start a Linux that isn't running unless <paramref name="distro"/> names it; the others come back with nothing known to be missing.</summary>
    Task<LinuxStatus> LookAsync(string? distro = null, CancellationToken cancel = default);
    Task InstallWslAsync(CancellationToken cancel = default);
    /// <summary>Adds a Debian of SideDesk's own, called "SideDesk".</summary>
    Task InstallDistroAsync(IProgress<string>? progress = null, CancellationToken cancel = default);
    Task InstallPackagesAsync(LinuxDistro distro, IProgress<string>? progress = null, CancellationToken cancel = default);
    /// <summary>The exact command that <see cref="InstallPackagesAsync"/> runs, to show to the user.</summary>
    string InstallCommand(LinuxDistro distro);
    Task<IReadOnlyList<LinuxApp>> AppsAsync(string distro, CancellationToken cancel = default);
}

/// <summary>The desktops of every system as one. The members of <see cref="IEngine"/> that name no screen are about Windows.</summary>
public interface IDesktops : IEngine
{
    ILinuxSetup Setup { get; }

    /// <summary>Failure is reported through <see cref="DeskSystem.Error"/>; only cancelling throws.</summary>
    Task TurnOnAsync(string system, CancellationToken cancel = default);
    Task TurnOffAsync(string system);

    /// <summary>As <see cref="IEngine.NewOwnAsync"/>, on that system, which has to be on.</summary>
    Task<string> NewOwnAsync(string system, bool full = false);
    /// <summary>As <see cref="IEngine.OpenAppAsync"/> without a key, on that system.</summary>
    Task<string?> OpenAppOnAsync(string system, string name, AppStart app);

    /// <summary>Shows a Linux from now on, also after a restart of the app. Doesn't start it.</summary>
    void AddLinux(LinuxDistro distro);
    /// <summary>Turns it off and shows it no longer. Nothing in the Linux itself changes.</summary>
    Task RemoveLinuxAsync(string system);
}
