using SideDesk.Engine;

namespace SideDesk.Core.Engine;

/// <summary>The engine of one Linux as <see cref="EngineClient"/> sees it.</summary>
sealed class LinuxHost(string engineDir, string distro) : IEngineHost
{
    static readonly EngineLink Link = new();
    readonly EngineSwitch _switch = new(engineDir);

    public bool SettingEnabled => true;
    public HostReport Read() => HostReport.Of(Link.Linux(distro));
    public Task TurnOnAsync() => _switch.TurnOnLinux(distro);
    public Task TurnOffAsync() => _switch.TurnOffLinux(distro);
}
