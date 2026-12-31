using System.Runtime.InteropServices;
using System.Runtime.Intrinsics.X86;
using Microsoft.Win32;

namespace SideDesk.Core.Linux;

/// <param name="Installed">False while WSL is still adding, converting or removing it.</param>
/// <param name="Shortcut">The Start menu entry that WSL made for it.</param>
public sealed record WslDistro(string Name, bool Wsl2, int DefaultUid, string Folder, string? Flavor, string? OsVersion, bool Installed = true, string? Shortcut = null);

/// <summary>What Windows knows about WSL, read without starting it.</summary>
/// <param name="Version">Null for the old WSL that is a part of Windows.</param>
/// <param name="Components">The parts of Windows that WSL 2 needs are there.</param>
/// <param name="RestartNoted">WSL has added parts of Windows since the last restart.</param>
/// <param name="ServicingRestart">Windows waits for a restart to finish some change, which can be an update.</param>
/// <param name="Firmware">Virtualization is on in the BIOS. Can be false while a hypervisor runs.</param>
/// <param name="Allowed">False when a policy turns WSL off.</param>
/// <param name="Default">The name of the default distro.</param>
public sealed record WslFacts(bool Installed, Version? Version, bool Components, bool RestartNoted, bool ServicingRestart, bool Hypervisor, bool Firmware, bool Allowed, string? Default, IReadOnlyList<WslDistro> Distros)
{
    const string Lxss = @"Software\Microsoft\Windows\CurrentVersion\Lxss";
    const int Wsl2Flag = 8;

    public static WslFacts Read()
    {
        using var machine = Registry.LocalMachine.OpenSubKey(Lxss + @"\MSI");
        using var user = Registry.CurrentUser.OpenSubKey(Lxss);
        using var noted = user?.OpenSubKey("InstallStatus");
        using var servicing = Registry.LocalMachine.OpenSubKey(@"SOFTWARE\Microsoft\Windows\CurrentVersion\Component Based Servicing\RebootPending");
        using var policy = Registry.LocalMachine.OpenSubKey(@"SOFTWARE\Policies\WSL");
        var version = System.Version.TryParse(machine?.GetValue("Version") as string, out var found) ? found : null;
        var (hypervisor, firmware) = Virtualization();
        return new(version is not null || Service("WSLService") || Service("LxssManager"), version,
            // Windows 11 22H2 and later need vfpext too (IsVirtualMachinePlatformInstalled in WSL's source).
            Service("HNS") && Service("vmcompute") && (Environment.OSVersion.Version.Build < 22621 || Service("vfpext")),
            noted is not null, servicing is not null, hypervisor, firmware, policy?.GetValue("AllowWSL") is not 0,
            user?.GetValue("DefaultDistribution") is string id ? Text(user, id, "DistributionName") : null, Read(user));
    }

    static List<WslDistro> Read(RegistryKey? user)
    {
        var distros = new List<WslDistro>();
        foreach (var id in user?.GetSubKeyNames() ?? [])
        {
            using var key = user!.OpenSubKey(id);
            if (key?.GetValue("DistributionName") is not string name) continue;
            var folder = key.GetValue("BasePath") as string ?? "";
            distros.Add(new(name, ((key.GetValue("Flags") as int? ?? 0) & Wsl2Flag) != 0, key.GetValue("DefaultUid") as int? ?? 0,
                folder.StartsWith(@"\\?\", StringComparison.Ordinal) ? folder[4..] : folder,
                key.GetValue("Flavor") as string, key.GetValue("OsVersion") as string, key.GetValue("State") is 1, key.GetValue("ShortcutPath") as string));
        }
        return distros;
    }

    static string? Text(RegistryKey parent, string name, string value)
    {
        using var key = parent.OpenSubKey(name);
        return key?.GetValue(value) as string;
    }

    static bool Service(string name)
    {
        using var key = Registry.LocalMachine.OpenSubKey(@"SYSTEM\CurrentControlSet\Services\" + name);
        return key is not null;
    }

    static (bool Hypervisor, bool Firmware) Virtualization()
    {
        // Windows on Arm has no such question to ask the processor.
        if (RuntimeInformation.OSArchitecture != Architecture.X64 || !X86Base.IsSupported) return (true, true);
        return (X86Base.CpuId(1, 0).Ecx < 0, IsProcessorFeaturePresent(21));   // PF_VIRT_FIRMWARE_ENABLED
    }

    [DllImport("kernel32.dll")] static extern bool IsProcessorFeaturePresent(int feature);
}
