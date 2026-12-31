using SideDesk.Core;
using SideDesk.Core.Linux;

namespace SideDesk.Tests.Linux;

public sealed class LinuxInstallTests
{
    static readonly LinuxDistro Ubuntu = new("Ubuntu", "Ubuntu 24.04", true, ["socat", "openbox"], true);
    const string Install = "-d Ubuntu -u root --exec env LC_ALL=C DEBIAN_FRONTEND=noninteractive apt-get -o DPkg::Lock::Timeout=60 install -y --no-install-recommends --no-remove socat openbox";
    const string Plan = """
        Reading package lists...
        0 upgraded, 2 newly installed, 0 to remove and 0 not upgraded.
        Inst socat (1.8.0.0-4ubuntu0.1 Ubuntu:24.04/noble-updates, Ubuntu:24.04/noble-security [amd64])
        Inst openbox (3.6.1-12build5 Ubuntu:24.04/noble [amd64])
        Conf socat (1.8.0.0-4ubuntu0.1 Ubuntu:24.04/noble-updates, Ubuntu:24.04/noble-security [amd64])
        """;

    sealed class Lines : List<string>, IProgress<string> { void IProgress<string>.Report(string value) => Add(value); }

    static async Task<string> Refused(FakeWsl pc) =>
        (await Assert.ThrowsAsync<InvalidOperationException>(() => pc.Setup.InstallPackagesAsync(Ubuntu))).Message;

    [Fact]
    public async Task Looks_first_then_downloads_then_installs()
    {
        var pc = new FakeWsl().On(" -s ", Plan).On("--download-only", "Get:1 http://archive.ubuntu.com/ubuntu noble/main amd64 openbox amd64 3.6.1-12build5 [304 kB]")
            .On("install", "Unpacking openbox (3.6.1-12build5) ...\nSetting up openbox (3.6.1-12build5) ...\nProcessing triggers for libc-bin (2.39) ...");
        var lines = new Lines();
        await pc.Setup.InstallPackagesAsync(Ubuntu, lines);
        Assert.Equal(3, pc.Ran.Count);
        Assert.Equal("-d Ubuntu --exec env LC_ALL=C apt-get install -s --no-install-recommends socat openbox", pc.Ran[0]);
        Assert.Equal(Install, pc.Ran[2]);
        Assert.Equal("wsl.exe " + Install, pc.Setup.InstallCommand(Ubuntu));
        Assert.Equal(["Checking what Ubuntu 24.04 needs", "Downloading openbox", "Unpacking openbox", "Setting up openbox"], lines);
    }

    [Fact]
    public async Task Refuses_a_plan_that_removes_something()
    {
        var pc = new FakeWsl().On(" -s ", Plan + "\nRemv tightvncserver [1:1.3.10-8]\n");
        var words = await Refused(pc);
        Assert.Contains("remove tightvncserver", words);
        Assert.Single(pc.Ran);
    }

    [Fact]
    public async Task Refuses_a_plan_that_updates_something()
    {
        var pc = new FakeWsl().On(" -s ", "Inst xdotool [1:3.20160805.1-5.1+b1] (1:3.20160805.1-5.1+b2 kali-rolling [amd64])\n");
        Assert.Contains("update xdotool", await Refused(pc));
        Assert.Single(pc.Ran);
    }

    [Fact]
    public async Task Gets_new_package_lists_only_when_a_package_is_unknown()
    {
        var updated = false;
        var pc = new FakeWsl().On(" -s ", _ => updated ? new(0, Plan) : new(100, "E: Unable to locate package openbox"))
            .On("apt-get update", _ => { updated = true; return new(0, "Reading package lists..."); }).On("install");
        await pc.Setup.InstallPackagesAsync(Ubuntu);
        Assert.Equal(5, pc.Ran.Count);
        Assert.Contains("-u root", pc.Ran[1]);
        Assert.Contains(" -s ", pc.Ran[2]);
    }

    [Fact]
    public async Task Gets_new_package_lists_when_a_file_is_gone_and_looks_again()
    {
        var updated = false;
        var pc = new FakeWsl().On(" -s ", _ => new(0, updated ? Plan + "\nRemv mc [4.8]" : Plan))
            .On("--download-only", "E: Failed to fetch http://archive.ubuntu.com/x.deb  404  Not Found [IP: 1.2.3.4 80]", 100)
            .On("apt-get update", _ => { updated = true; return new(0, ""); });
        Assert.Contains("remove mc", await Refused(pc));
        Assert.Equal(4, pc.Ran.Count);
    }

    [Fact]
    public async Task A_broken_extra_source_does_not_stop_it()
    {
        var updated = false;
        var pc = new FakeWsl().On(" -s ", _ => updated ? new(0, Plan) : new(100, "E: Unable to locate package openbox"))
            .On("apt-get update", _ => { updated = true; return new(100, "E: The repository 'http://ppa.example noble Release' does not have a Release file."); }).On("install");
        await pc.Setup.InstallPackagesAsync(Ubuntu);
        Assert.Equal(5, pc.Ran.Count);
    }

    [Fact]
    public async Task Gives_up_when_new_lists_do_not_help()
    {
        var pc = new FakeWsl().On(" -s ", "E: Unable to locate package openbox", 100).On("apt-get update", "W: Failed to fetch http://x  Temporary failure resolving 'archive.ubuntu.com'");
        Assert.Contains("internet", await Refused(pc));
        Assert.Equal(3, pc.Ran.Count);
    }

    [Theory]
    [InlineData("E: Could not get lock /var/lib/dpkg/lock-frontend. It is held by process 812 (apt-get)", "already adding or updating")]
    [InlineData("E: Unable to acquire the dpkg frontend lock (/var/lib/dpkg/lock-frontend), is another process using it?", "already adding or updating")]
    [InlineData("E: Unable to lock directory /var/cache/apt/archives/", "already adding or updating")]
    [InlineData("Err:1 http://x noble InRelease\n  Temporary failure resolving 'archive.ubuntu.com'", "internet")]
    [InlineData("E: Failed to fetch http://x/a.deb  Could not connect to x:80 (1.2.3.4), connection timed out", "internet")]
    [InlineData("E: You don't have enough free space in /var/cache/apt/archives/.", "disk is full")]
    [InlineData("dpkg: error processing archive: failed to write (No space left on device)", "disk is full")]
    [InlineData("E: dpkg was interrupted, you must manually run 'dpkg --configure -a' to correct the problem.", "wsl -d Ubuntu -u root dpkg --configure -a")]
    [InlineData("E: Unmet dependencies. Try 'apt --fix-broken install' with no packages (or specify a solution).", "wsl -d Ubuntu -u root apt --fix-broken install")]
    [InlineData("E: Unable to correct problems, you have held broken packages.", "don't fit together")]
    [InlineData("E: Packages need to be removed but remove is disabled.", "remove")]
    [InlineData("noise\nE: Something new went wrong", "Something new went wrong")]
    [InlineData("Fehlercode: Wsl/Service/0x80070422", "0x80070422")]
    public async Task Explains_what_went_wrong(string output, string words) =>
        Assert.Contains(words, await Refused(new FakeWsl().On(" -s ", Plan).On("install", output, 100)));

    [Fact]
    public async Task Refuses_without_running_anything()
    {
        var pc = new FakeWsl { Free = 200L << 20 };
        Assert.Contains("free space", await Refused(pc));
        var error = await Assert.ThrowsAsync<InvalidOperationException>(() => new FakeWsl().Setup.InstallPackagesAsync(Ubuntu with { CanInstall = false }));
        Assert.Contains("itself", error.Message);
        await pc.Setup.InstallPackagesAsync(Ubuntu with { Missing = [] });
        Assert.Empty(pc.Ran);
    }

    [Fact]
    public async Task Cancelling_stops_the_download()
    {
        using var stop = new CancellationTokenSource();
        var pc = new FakeWsl().On(" -s ", _ => { stop.Cancel(); return new(0, Plan); });
        await Assert.ThrowsAnyAsync<OperationCanceledException>(() => pc.Setup.InstallPackagesAsync(Ubuntu, null, stop.Token));
        Assert.Single(pc.Ran);
    }

    [Fact]
    public async Task Cancelling_lets_the_last_step_finish()
    {
        using var stop = new CancellationTokenSource();
        var finished = false;
        var pc = new FakeWsl().On(" -s ", Plan).On("--download-only").On("install", _ => { stop.Cancel(); finished = true; return new(0, ""); });
        await Assert.ThrowsAnyAsync<OperationCanceledException>(() => pc.Setup.InstallPackagesAsync(Ubuntu, null, stop.Token));
        Assert.True(finished);
    }

    static readonly WslDistro Own = new("SideDesk", true, 0, LinuxCheck.OwnFolder, "debian", "13");

    static FakeWsl NewPc()
    {
        var pc = new FakeWsl { Facts = FakeWsl.Ready with { Distros = [], Default = null } };
        return pc.On("--install Debian", _ => { pc.Facts = pc.Facts with { Distros = [Own] }; return new(0, ""); })
            .On("useradd")
            .On("--manage", _ => { pc.Facts = pc.Facts with { Distros = [Own with { DefaultUid = 1000 }] }; return new(0, ""); })
            .On("--exec sh", FakeWsl.Has("apt-get"))
            .On(" -s ", Plan).On("install");
    }

    [Fact]
    public async Task Adds_a_debian_with_a_normal_user_and_the_packages()
    {
        var pc = NewPc();
        await pc.Setup.InstallDistroAsync();
        Assert.Equal($"--install Debian --name SideDesk --location {LinuxCheck.OwnFolder} --no-launch", pc.Ran[0]);
        Assert.StartsWith("-d SideDesk -u root --exec useradd --create-home --uid 1000 ", pc.Ran[1]);
        Assert.Equal("--manage SideDesk --set-default-user sidedesk", pc.Ran[2]);
        Assert.EndsWith("tigervnc-standalone-server socat xdotool openbox xterm", pc.Ran[^1]);
    }

    [Fact]
    public async Task Leaves_one_sidedesk_in_the_start_menu()
    {
        var shortcut = Path.GetTempFileName();
        var pc = new FakeWsl { Facts = FakeWsl.Ready with { Distros = [] } };
        pc.On("--install Debian", _ => { pc.Facts = pc.Facts with { Distros = [Own with { DefaultUid = 1000, Shortcut = shortcut }] }; return new(0, ""); })
            .On("--exec sh", FakeWsl.Has("apt-get", "Xvnc", "socat", "xdotool", "openbox", "xterm"));
        await pc.Setup.InstallDistroAsync();
        Assert.False(File.Exists(shortcut));
    }

    [Fact]
    public async Task Finishes_its_own_distro_that_was_left_half_done()
    {
        var pc = NewPc();
        pc.Facts = pc.Facts with { Distros = [Own] };
        await pc.Setup.InstallDistroAsync();
        Assert.DoesNotContain(pc.Ran, r => r.Contains("--install Debian"));
        Assert.Contains("useradd", pc.Ran[0]);
    }

    [Fact]
    public async Task A_user_that_is_already_there_is_kept()
    {
        var pc = new FakeWsl { Facts = FakeWsl.Ready with { Distros = [Own] } };
        pc.On("useradd", "useradd: user 'sidedesk' already exists", 9)
            .On("--manage", _ => { pc.Facts = pc.Facts with { Distros = [Own with { DefaultUid = 1000 }] }; return new(0, ""); })
            .On("--exec sh", FakeWsl.Has("apt-get", "Xvnc", "socat", "xdotool", "openbox", "xterm"));
        await pc.Setup.InstallDistroAsync();
        Assert.Equal(3, pc.Ran.Count);
    }

    [Fact]
    public async Task Says_what_to_do_when_the_new_distro_cannot_be_used_or_is_still_being_made()
    {
        var pc = new FakeWsl { Facts = FakeWsl.Ready with { Distros = [Own with { Wsl2 = false, DefaultUid = 1000 }] } };
        Assert.Contains("wsl --set-version SideDesk 2", (await Assert.ThrowsAsync<InvalidOperationException>(() => pc.Setup.InstallDistroAsync())).Message);
        pc.Facts = pc.Facts with { Distros = [Own with { Installed = false }] };
        Assert.Contains("a minute", (await Assert.ThrowsAsync<InvalidOperationException>(() => pc.Setup.InstallDistroAsync())).Message);
        Assert.Empty(pc.Ran);
    }

    [Theory]
    [InlineData("SideDesk", true)]
    [InlineData("sidedesk", true)]
    [InlineData("SIDEDESK", false)]
    public async Task Never_touches_a_sidedesk_of_the_user(string name, bool installed)
    {
        var pc = new FakeWsl { Facts = FakeWsl.Ready with { Distros = [new(name, true, 0, @"D:\mine", "debian", "13", installed)] } };
        var error = await Assert.ThrowsAsync<InvalidOperationException>(() => pc.Setup.InstallDistroAsync());
        Assert.Contains("already", error.Message);
        Assert.Empty(pc.Ran);
    }

    [Fact]
    public async Task Does_not_add_a_distro_when_wsl_is_not_ready_or_too_old_or_the_disk_is_full()
    {
        foreach (var facts in new[] { FakeWsl.Fresh, FakeWsl.Ready with { Hypervisor = false }, FakeWsl.Ready with { Version = new(2, 3, 26, 0) } })
        {
            var pc = new FakeWsl { Facts = facts };
            await Assert.ThrowsAsync<InvalidOperationException>(() => pc.Setup.InstallDistroAsync());
            Assert.Empty(pc.Ran);
        }
        var full = new FakeWsl { Free = 1L << 30 };
        Assert.Contains("free space", (await Assert.ThrowsAsync<InvalidOperationException>(() => full.Setup.InstallDistroAsync())).Message);
        Assert.Empty(full.Ran);
    }

    [Theory]
    [InlineData("Wsl/InstallDistro/WININET_E_NAME_NOT_RESOLVED", "internet")]
    [InlineData("Wsl/InstallDistro/WSL_E_GITHUB_RATE_LIMITED", "later")]
    [InlineData("Wsl/InstallDistro/Service/RegisterDistro/ERROR_DISK_FULL", "disk is full")]
    [InlineData("Wsl/InstallDistro/VerifyChecksum/TRUST_E_BAD_DIGEST", "TRUST_E_BAD_DIGEST")]
    public async Task Explains_why_a_distro_could_not_be_added(string code, string words)
    {
        var pc = new FakeWsl { Facts = FakeWsl.Ready with { Distros = [] } }.On("--install", "Fehler\nFehlercode: " + code, -1);
        Assert.Contains(words, (await Assert.ThrowsAsync<InvalidOperationException>(() => pc.Setup.InstallDistroAsync())).Message);
    }

    [Fact]
    public async Task Adds_wsl_and_then_waits_for_the_restart()
    {
        var pc = new FakeWsl { Facts = FakeWsl.Fresh };
        pc.OnElevated = () => pc.Facts = pc.Facts with { Installed = true, Version = new(3, 0, 5, 0), RestartNoted = true };
        await pc.Setup.InstallWslAsync();
        Assert.Equal(["--install --no-distribution"], pc.Elevated);
        Assert.Equal(LinuxNeed.Restart, (await pc.Setup.LookAsync()).Need);

        pc.Facts = pc.Facts with { RestartNoted = false, Components = true, Hypervisor = true };
        Assert.Equal(LinuxNeed.Distro, (await pc.Setup.LookAsync()).Need);
    }

    [Fact]
    public async Task Says_when_wsl_was_not_added()
    {
        var pc = new FakeWsl { Facts = FakeWsl.Fresh };
        Assert.Contains("wsl --install --no-distribution", (await Assert.ThrowsAsync<InvalidOperationException>(() => pc.Setup.InstallWslAsync())).Message);
    }

    [Fact]
    public async Task Updates_an_old_wsl_only_while_no_linux_is_running()
    {
        var pc = new FakeWsl { Facts = FakeWsl.Ready with { Version = null, Distros = [new("docker-desktop", true, 0, @"C:\d", null, null)] } };
        var running = "docker-desktop\n";
        pc.On("--list --running --quiet", _ => new(0, running));
        pc.OnElevated = () => pc.Facts = pc.Facts with { Version = new(3, 0, 5, 0) };
        Assert.Contains("docker-desktop", (await Assert.ThrowsAsync<InvalidOperationException>(() => pc.Setup.InstallWslAsync())).Message);
        Assert.Empty(pc.Elevated);

        running = "Es werden keine Distributionen ausgeführt.\n";
        await pc.Setup.InstallWslAsync();
        Assert.Equal(["--update"], pc.Elevated);
    }
}
