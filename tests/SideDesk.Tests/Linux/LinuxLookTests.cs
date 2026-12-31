using SideDesk.Core;
using SideDesk.Core.Linux;

namespace SideDesk.Tests.Linux;

public sealed class LinuxLookTests
{
    static readonly WslFacts Ready = FakeWsl.Ready;

    static LinuxStatus Look(WslFacts facts, string? distro = null) => LinuxCheck.Look(facts, distro);

    [Fact]
    public void Lists_the_distros_without_starting_one()
    {
        var status = Look(Ready);
        Assert.Equal(LinuxNeed.Nothing, status.Need);
        Assert.Equal(["Kali Linux", "Ubuntu 24.04"], status.Distros.Select(d => d.Title));
        Assert.Equal([false, true], status.Distros.Select(d => d.IsDefault));
        Assert.All(status.Distros, d => Assert.Empty(d.Missing));
    }

    [Fact]
    public void Needs_wsl_when_it_or_a_windows_part_of_it_is_absent()
    {
        Assert.Equal(LinuxNeed.Wsl, Look(FakeWsl.Fresh).Need);
        Assert.Equal(LinuxNeed.Wsl, Look(Ready with { Components = false }).Need);
    }

    [Fact]
    public void Warns_before_wsl_is_added_that_it_will_not_run()
    {
        Assert.Null(Look(FakeWsl.Fresh).Detail);
        Assert.Contains("BIOS", Look(FakeWsl.Fresh with { Firmware = false }).Detail);
        Assert.Contains("administrator", Look(FakeWsl.Fresh with { Allowed = false }).Detail);
    }

    [Theory]
    [InlineData(true, false, false, true, false)]    // WSL noted that Windows must restart.
    [InlineData(true, false, false, false, true)]    // Another administrator added WSL, so only Windows' own note is here.
    [InlineData(true, true, false, true, false)]     // Its services are there, but Windows hasn't started virtualization yet.
    [InlineData(false, false, false, true, false)]
    public void Waits_for_a_restart(bool installed, bool components, bool hypervisor, bool noted, bool servicing) =>
        Assert.Equal(LinuxNeed.Restart, Look(Ready with { Installed = installed, Components = components, Hypervisor = hypervisor, RestartNoted = noted, ServicingRestart = servicing }).Need);

    [Fact]
    public void An_update_of_windows_that_waits_for_a_restart_is_not_ours()
    {
        Assert.Equal(LinuxNeed.Wsl, Look(FakeWsl.Fresh with { ServicingRestart = true }).Need);
        Assert.Equal(LinuxNeed.Nothing, Look(Ready with { ServicingRestart = true }).Need);
    }

    [Fact]
    public void Says_what_blocks_wsl()
    {
        var off = Look(Ready with { Hypervisor = false, Firmware = false });
        Assert.Equal(LinuxNeed.Blocked, off.Need);
        Assert.Contains("BIOS", off.Detail);

        var switched = Look(Ready with { Hypervisor = false });
        Assert.Equal(LinuxNeed.Blocked, switched.Need);
        Assert.Contains("hypervisorlaunchtype", switched.Detail);

        var policy = Look(Ready with { Allowed = false });
        Assert.Equal(LinuxNeed.Blocked, policy.Need);
        Assert.Contains("administrator", policy.Detail);
    }

    [Fact]
    public void A_running_hypervisor_can_hide_the_firmware_setting() =>
        Assert.Equal(LinuxNeed.Nothing, Look(Ready with { Firmware = false }).Need);

    [Fact]
    public void Helper_distros_do_not_count()
    {
        var status = Look(Ready with { Distros = [new("docker-desktop", true, 0, @"C:\d", null, null), new("podman-machine-default", true, 0, @"C:\p", "fedora", "41"), new("rancher-desktop-data", true, 0, @"C:\r", null, null)] });
        Assert.Equal(LinuxNeed.Distro, status.Need);
        Assert.Empty(status.Distros);
        Assert.Null(status.Detail);
    }

    [Fact]
    public void Wsl_1_is_said_in_words()
    {
        var old = FakeWsl.Ubuntu with { Wsl2 = false };
        var alone = Look(Ready with { Distros = [old] });
        Assert.Equal(LinuxNeed.Distro, alone.Need);
        Assert.Empty(alone.Distros);
        Assert.Contains("wsl --set-version Ubuntu 2", alone.Detail);

        var named = Look(Ready with { Distros = [old, FakeWsl.Kali] }, "Ubuntu");
        Assert.Equal(LinuxNeed.Distro, named.Need);
        Assert.Equal("kali-linux", Assert.Single(named.Distros).Name);
        Assert.Contains("WSL 1", named.Detail);
        Assert.Equal(LinuxNeed.Nothing, Look(Ready with { Distros = [old, FakeWsl.Kali] }).Need);
    }

    [Fact]
    public void An_old_wsl_is_updated_only_when_there_is_no_linux_to_use()
    {
        var old = Ready with { Version = new(2, 3, 26, 0) };
        Assert.Equal(LinuxNeed.Nothing, Look(old).Need);
        Assert.Equal(LinuxNeed.Wsl, Look(old with { Distros = [] }).Need);
        Assert.Contains("too old", Look(old with { Version = null, Distros = [] }).Detail);
    }

    [Fact]
    public void A_distro_that_is_gone_or_only_half_there_cannot_be_used()
    {
        Assert.Contains("Debian", Look(Ready, "Debian").Detail);
        Assert.Equal(LinuxNeed.Distro, Look(Ready, "Debian").Need);
        Assert.Empty(Look(Ready with { Distros = [FakeWsl.Ubuntu with { Installed = false }] }).Distros);
        Assert.Empty(Look(Ready with { Distros = [new("SideDesk", true, 0, LinuxCheck.OwnFolder, "debian", "13")] }).Distros);
        Assert.Single(Look(Ready with { Distros = [new("work", true, 0, @"D:\work", "debian", "13")] }).Distros);
    }

    [Theory]
    [InlineData("SideDesk", "debian", "13", "Debian 13 (SideDesk)")]
    [InlineData("Debian", "debian", "13", "Debian 13")]
    [InlineData("Ubuntu-24.04", "ubuntu", "24.04", "Ubuntu 24.04")]
    [InlineData("archlinux", "arch", null, "Arch Linux")]
    [InlineData("FedoraLinux-45", "fedora", "45", "Fedora 45")]
    [InlineData("openSUSE-Tumbleweed", "opensuse-tumbleweed", "20261220", "openSUSE Tumbleweed")]
    [InlineData("my-linux", null, null, "my-linux")]
    [InlineData("nix", "nixos", "26.05", "nix")]
    public void Gives_a_friendly_name(string name, string? flavor, string? version, string title) =>
        Assert.Equal(title, Assert.Single(Look(Ready with { Distros = [new(name, true, 1000, @"C:\x", flavor, version)] }).Distros).Title);

    [Fact]
    public void Two_of_the_same_kind_can_be_told_apart() =>
        Assert.Equal(["Ubuntu 24.04 (Ubuntu)", "Ubuntu 24.04 (Ubuntu-24.04)"],
            Look(Ready with { Distros = [FakeWsl.Ubuntu, FakeWsl.Ubuntu with { Name = "Ubuntu-24.04" }] }).Distros.Select(d => d.Title));

    [Fact]
    public async Task Starts_only_the_distro_that_is_named()
    {
        var pc = new FakeWsl().On("-d kali-linux --exec sh", FakeWsl.Has("apt-get", "Xvnc", "socat", "xdotool", "xfwm4", "xterm", "qterminal"));
        Assert.Equal(LinuxNeed.Nothing, (await pc.Setup.LookAsync()).Need);
        Assert.Empty(pc.Ran);

        var status = await pc.Setup.LookAsync("KALI-linux");
        Assert.Equal(LinuxNeed.Nothing, status.Need);
        Assert.Single(pc.Ran);
    }

    [Fact]
    public async Task A_warning_after_the_answer_does_not_matter()
    {
        var status = await new FakeWsl().On("-d Ubuntu", FakeWsl.Has("apt-get") + "wsl: Localhost-Proxy erkannt\n").Setup.LookAsync("Ubuntu");
        Assert.Equal(LinuxNeed.Packages, status.Need);
    }

    [Fact]
    public async Task Names_the_packages_that_are_missing()
    {
        var status = await new FakeWsl().On("-d Ubuntu", FakeWsl.Has("apt-get")).Setup.LookAsync("Ubuntu");
        Assert.Equal(LinuxNeed.Packages, status.Need);
        var ubuntu = status.Distros.Single(d => d.Name == "Ubuntu");
        Assert.True(ubuntu.CanInstall);
        Assert.Equal(["tigervnc-standalone-server", "socat", "xdotool", "openbox", "xterm"], ubuntu.Missing);
        Assert.Empty(status.Distros.Single(d => d.Name == "kali-linux").Missing);
    }

    [Fact]
    public async Task Says_apart_what_a_taskbar_and_menu_need()
    {
        string[] small = ["apt-get", "Xvnc", "socat", "xdotool", "openbox", "xterm", "dbus-daemon"], full = ["xfwm4", "xfce4-panel", "xfsettingsd", "xfconf-query", "thunar", "xprop"];
        var ubuntu = (await Look(small)).Distros.Single(d => d.Name == "Ubuntu");
        Assert.Empty(ubuntu.Missing);
        Assert.Equal(["xfwm4", "xfce4-panel", "xfce4-settings", "xfconf", "thunar", "x11-utils"], ubuntu.MissingForFull);
        Assert.Empty((await Look([.. small, .. full])).Distros.Single(d => d.Name == "Ubuntu").MissingForFull!);

        static Task<LinuxStatus> Look(string[] programs) => new FakeWsl().On("-d Ubuntu", FakeWsl.Has(programs)).Setup.LookAsync("Ubuntu");
    }

    [Fact]
    public async Task Any_known_window_manager_and_terminal_will_do()
    {
        var status = await new FakeWsl().On("-d Ubuntu", FakeWsl.Has("apt-get", "Xvnc", "socat", "xdotool", "openbox", "konsole")).Setup.LookAsync("Ubuntu");
        Assert.Equal(LinuxNeed.Nothing, status.Need);
    }

    [Theory]
    [InlineData("dnf", "dnf install tigervnc-server-minimal socat xdotool openbox xterm")]
    [InlineData("zypper", "zypper install xorg-x11-Xvnc socat xdotool openbox xterm")]
    [InlineData("pacman", "pacman -S tigervnc socat xdotool openbox xterm")]
    public async Task Gives_the_command_for_other_package_managers(string manager, string command)
    {
        var status = await new FakeWsl().On("-d Ubuntu", FakeWsl.Has(manager)).Setup.LookAsync("Ubuntu");
        Assert.Equal(LinuxNeed.Packages, status.Need);
        Assert.False(status.Distros.Single(d => d.Name == "Ubuntu").CanInstall);
        Assert.Contains("wsl -d Ubuntu -u root " + command, status.Detail);
    }

    [Fact]
    public async Task An_unknown_package_manager_gets_the_names_of_the_programs()
    {
        var status = await new FakeWsl().On("-d Ubuntu", FakeWsl.Has("socat")).Setup.LookAsync("Ubuntu");
        Assert.Equal(["Xvnc", "xdotool", "openbox", "xterm"], status.Distros.Single(d => d.Name == "Ubuntu").Missing);
        Assert.Contains("Xvnc, xdotool, openbox, xterm", status.Detail);
    }

    [Theory]
    [InlineData("HCS_E_HYPERV_NOT_INSTALLED", "BIOS")]
    [InlineData("ERROR_ACCESS_DISABLED_BY_POLICY", "administrator")]
    public async Task Starting_can_show_that_wsl_is_blocked(string code, string word)
    {
        var status = await new FakeWsl().On("-d Ubuntu", $"Etwas ging schief.\nFehlercode: Wsl/Service/CreateInstance/CreateVm/{code}\n", -1).Setup.LookAsync("Ubuntu");
        Assert.Equal(LinuxNeed.Blocked, status.Need);
        Assert.Contains(word, status.Detail);
    }

    [Fact]
    public async Task Says_when_a_distro_does_not_start()
    {
        var pc = new FakeWsl().On("-d Ubuntu", "Datei nicht gefunden\nFehlercode: Wsl/Service/CreateInstance/MountDisk/HCS/ERROR_FILE_NOT_FOUND", -1);
        var error = await Assert.ThrowsAsync<InvalidOperationException>(() => pc.Setup.LookAsync("Ubuntu"));
        Assert.Contains("Ubuntu 24.04 could not start", error.Message);
        Assert.Contains("ERROR_FILE_NOT_FOUND", error.Message);
    }
}
