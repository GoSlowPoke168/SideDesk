namespace SideDesk.Core.Linux;

/// <param name="read">Reads what Windows knows about WSL.</param>
/// <param name="run">Runs wsl.exe.</param>
/// <param name="elevate">Runs wsl.exe as administrator.</param>
/// <param name="free">The free bytes on the drive of a folder.</param>
public sealed class LinuxSetup(Func<WslFacts> read, WslRun run, Func<IReadOnlyList<string>, CancellationToken, Task<int>> elevate, Func<string, long> free) : ILinuxSetup
{
    const long PackagesSpace = 1L << 30, DistroSpace = 3L << 30;
    static readonly TimeSpan Patience = TimeSpan.FromSeconds(90);

    public LinuxSetup() : this(WslFacts.Read, WslProcess.RunAsync, WslProcess.ElevateAsync, folder => new DriveInfo(Path.GetPathRoot(folder)!).AvailableFreeSpace) { }

    public async Task<LinuxStatus> LookAsync(string? distro = null, CancellationToken cancel = default)
    {
        var status = await Task.Run(() => LinuxCheck.Look(read(), distro), cancel);
        if (distro is null || status.Need != LinuxNeed.Nothing) return status;
        var named = status.Distros.First(d => LinuxCheck.Same(d.Name, distro));
        var result = await AskAsync(named.Name, LinuxCheck.Probe, cancel);
        if (Finished(result)) return LinuxCheck.Read(status, named, result.Output);
        return LinuxCheck.Blocked(result.Output) is { } blocked ? new(LinuxNeed.Blocked, status.Distros, blocked) : throw NotStarted(named.Title, result);
    }

    public async Task InstallWslAsync(CancellationToken cancel = default)
    {
        var facts = await Task.Run(read, cancel);
        var update = facts.Installed && facts.Components;
        if (update)
        {
            // An update ends every Linux that is running.
            var running = await run(["--list", "--running", "--quiet"], null, null, cancel);
            var names = facts.Distros.Select(d => d.Name).Intersect(running.Output.Split('\n', StringSplitOptions.TrimEntries), StringComparer.OrdinalIgnoreCase).ToList();
            if (names.Count > 0) throw new InvalidOperationException($"Updating WSL would end the Linux that is running now: {string.Join(", ", names)}. Close it first, then try again.");
        }
        string[] arguments = update ? ["--update"] : ["--install", "--no-distribution"];
        await elevate(arguments, cancel);
        if ((await LookAsync(null, cancel)).Need == LinuxNeed.Wsl)
            throw new InvalidOperationException($"WSL could not be {(update ? "updated" : "added")}. To see why, run this in a terminal opened as administrator: wsl {string.Join(' ', arguments)}");
    }

    public async Task InstallDistroAsync(IProgress<string>? progress = null, CancellationToken cancel = default)
    {
        var facts = await Task.Run(read, cancel);
        var own = facts.Distros.FirstOrDefault(d => LinuxCheck.Same(d.Name, LinuxCheck.OwnName));
        if (own is not null && !LinuxCheck.IsOwn(own)) throw new InvalidOperationException("There is already a Linux called SideDesk on this PC, so SideDesk can't add its own. Choose that one instead.");
        if (own is { Installed: false }) throw new InvalidOperationException("Windows is still working on SideDesk's Linux. Try again in a minute.");
        var status = LinuxCheck.Look(facts, null);
        if (status.Need is LinuxNeed.Wsl or LinuxNeed.Restart or LinuxNeed.Blocked)
            throw new InvalidOperationException(status.Detail ?? (status.Need == LinuxNeed.Restart ? "Restart Windows first." : "WSL has to be added first."));

        if (own is null)
        {
            if (LinuxCheck.IsOld(facts)) throw new InvalidOperationException("The WSL on this PC is too old. Close every Linux window, then run this in a terminal and try again: wsl --update");
            RequireSpace(LinuxCheck.OwnFolder, DistroSpace);
            progress?.Report("Downloading Debian");
            var added = await run(["--install", "Debian", "--name", LinuxCheck.OwnName, "--location", LinuxCheck.OwnFolder, "--no-launch"], null, null, cancel);
            own = (await Task.Run(read, cancel)).Distros.FirstOrDefault(d => LinuxCheck.IsOwn(d) && d.Installed);
            if (added.Code != 0 || own is null) throw new InvalidOperationException(NotAdded(added.Output));
            // Two SideDesks in the Start menu would be hard to tell apart.
            try { if (own.Shortcut is { Length: > 0 } shortcut) File.Delete(shortcut); }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException) { }
        }
        if (own.DefaultUid == 0)
        {
            progress?.Report("Setting up Debian");
            // Debian's own first start asks for a user, unless there is one with this number.
            var user = await run(["-d", own.Name, "-u", "root", "--exec", "useradd", "--create-home", "--uid", "1000", "--shell", "/bin/bash", "--groups", "adm,cdrom,sudo,dip,plugdev", LinuxCheck.OwnUser], null, null, cancel);
            const int alreadyThere = 9;
            if (user.Code is not (0 or alreadyThere)) throw NotStarted("Debian", user);
            var chosen = await run(["--manage", own.Name, "--set-default-user", LinuxCheck.OwnUser], null, null, cancel);
            if (chosen.Code != 0) throw NotStarted("Debian", chosen);
        }
        var look = await LookAsync(own.Name, cancel);
        if (look.Need is not (LinuxNeed.Nothing or LinuxNeed.Packages)) throw new InvalidOperationException(look.Detail ?? "Debian was added but can't be used yet.");
        await InstallPackagesAsync(look.Distros.First(d => LinuxCheck.Same(d.Name, own.Name)), progress, cancel);
    }

    public async Task InstallPackagesAsync(LinuxDistro distro, IProgress<string>? progress = null, CancellationToken cancel = default)
    {
        if (distro.Missing.Count == 0) return;
        if (!distro.CanInstall) throw new InvalidOperationException($"SideDesk can't add programs to {distro.Title} itself.");
        RequireSpace((await Task.Run(read, cancel)).Distros.FirstOrDefault(d => LinuxCheck.Same(d.Name, distro.Name))?.Folder ?? LinuxCheck.OwnFolder, PackagesSpace);

        void Line(string line) { if (LinuxPackages.Step(line) is { } step) progress?.Report(step); }
        InvalidOperationException Failed(string output) => new(LinuxPackages.Failure(distro, output));

        progress?.Report($"Checking what {distro.Title} needs");
        string? updated = null;
        while (true)
        {
            var plan = await run(["-d", distro.Name, "--exec", "env", "LC_ALL=C", "apt-get", "install", "-s", "--no-install-recommends", .. distro.Missing], null, null, cancel);
            if (plan.Code == 0 && LinuxPackages.Objection(distro, plan.Output) is { } objection) throw new InvalidOperationException(objection);
            var ready = plan.Code == 0 ? await run([.. Apt(distro), "--download-only", .. distro.Missing], null, Line, cancel) : plan;
            if (ready.Code == 0) break;
            if (updated is not null || !LinuxPackages.IsStale(ready.Output)) throw Failed(updated + ready.Output);
            progress?.Report("Getting the list of programs");
            var update = await run([.. Root(distro), "apt-get", "update"], null, null, cancel);
            // Fails when any source is broken, also one that isn't needed here, so the next look decides.
            updated = update.Output;
        }
        cancel.ThrowIfCancellationRequested();
        // Not cancelled halfway, which would leave the packages of this Linux broken. Everything is downloaded, so it is short.
        var done = await run([.. Apt(distro), .. distro.Missing], null, Line, CancellationToken.None);
        cancel.ThrowIfCancellationRequested();
        if (done.Code != 0) throw Failed(done.Output);
    }

    public string InstallCommand(LinuxDistro distro) => "wsl.exe " + string.Join(' ', Apt(distro).Concat(distro.Missing));

    public async Task<IReadOnlyList<LinuxApp>> AppsAsync(string distro, CancellationToken cancel = default)
    {
        var result = await AskAsync(distro, LinuxCheck.MenuProbe, cancel);
        return Finished(result) ? await Task.Run(() => LinuxMenu.Read(result.Output), cancel) : throw NotStarted(distro, result);
    }

    static string[] Root(LinuxDistro distro) => ["-d", distro.Name, "-u", "root", "--exec", "env", "LC_ALL=C", "DEBIAN_FRONTEND=noninteractive"];
    // A Linux that has just started may be looking for updates.
    static string[] Apt(LinuxDistro distro) => [.. Root(distro), "apt-get", "-o", "DPkg::Lock::Timeout=60", "install", "-y", "--no-install-recommends", "--no-remove"];

    async Task<WslResult> AskAsync(string distro, string script, CancellationToken cancel)
    {
        using var limit = CancellationTokenSource.CreateLinkedTokenSource(cancel);
        limit.CancelAfter(Patience);
        try { return await run(["-d", distro, "--exec", "sh"], script, null, limit.Token); }
        catch (OperationCanceledException) when (!cancel.IsCancellationRequested) { throw new InvalidOperationException($"{distro} doesn't answer. Restarting Windows can help."); }
    }

    static bool Finished(WslResult result) => result.Code == 0 && result.Output.Split('\n').Any(l => l.TrimEnd() == "end");
    static InvalidOperationException NotStarted(string distro, WslResult result) => new(LinuxCheck.WslCode(result.Output) == "WSL_E_DISTRO_NOT_FOUND" ? $"{distro} is no longer on this PC."
        : $"{distro} could not start: {LinuxCheck.Blocked(result.Output) ?? LinuxPackages.Said(result.Output)}");

    static string NotAdded(string output) => LinuxCheck.WslCode(output) switch
    {
        "WININET_E_NAME_NOT_RESOLVED" or "WININET_E_CANNOT_CONNECT" or "WININET_E_TIMEOUT" or "WININET_E_CONNECTION_ABORTED" or "WININET_E_CONNECTION_RESET" => "Debian could not be downloaded. Check the internet connection, then try again.",
        "WSL_E_GITHUB_RATE_LIMITED" => "Debian can't be downloaded right now. Try again later.",
        "ERROR_DISK_FULL" or "ERROR_HANDLE_DISK_FULL" => "The disk is full. Free some space, then try again.",
        _ => "Debian could not be added: " + (LinuxCheck.Blocked(output) ?? LinuxPackages.Said(output)),
    };

    void RequireSpace(string folder, long needed)
    {
        if (free(folder) < needed) throw new InvalidOperationException($"This needs {needed >> 30} GB of free space on drive {Path.GetPathRoot(folder)?.TrimEnd('\\')}. Free some space, then try again.");
    }
}
