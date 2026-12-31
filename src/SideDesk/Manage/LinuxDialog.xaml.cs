using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using SideDesk.Core;
using SideDesk.Core.Linux;

namespace SideDesk.Manage;

/// <summary>Puts a Linux on Home, after adding whatever this PC still needs for it, one button at a time.</summary>
public sealed partial class LinuxDialog : ContentDialog
{
    /// <summary>The Linux that SideDesk adds itself.</summary>
    const string OwnLinux = "SideDesk";

    readonly IDesktops _desktops;
    readonly string? _only;
    readonly bool _full;
    readonly CancellationTokenSource _closing = new();
    LinuxStatus? _status;
    string? _added;
    bool _busy, _filling;

    /// <param name="only">One that is on Home already, whose setup is to be checked.</param>
    /// <param name="full">For a desktop with a taskbar and menu.</param>
    public LinuxDialog(IDesktops desktops, string? only, bool full = false)
    {
        (_desktops, _only, _full) = (desktops, only, full);
        InitializeComponent();
        this.MatchApp();
        if (only is not null) (Title, Intro.Visibility, Card.Margin) = (full ? "Full desktop" : "Check setup", Visibility.Collapsed, new());
    }

    LinuxDistro? Picked => Choice.SelectedItem as LinuxDistro;

    /// <summary>The one that can be turned on now, or null when the user cancelled.</summary>
    public async Task<string?> AskAsync(XamlRoot root)
    {
        XamlRoot = root;
        RequestedTheme = ((FrameworkElement)root.Content).ActualTheme;
        _ = StartAsync();
        await ShowAsync();
        return _added;
    }

    async Task StartAsync()
    {
        // With nothing missing, a full desktop opens without another click.
        if (await WorkAsync("Looking for Linux on this PC", _ => LookAsync(_only)) && _full && _status?.Need == LinuxNeed.Nothing) Add();
    }

    /// <summary>With what a full desktop needs counted as missing too.</summary>
    static LinuxStatus ForFull(LinuxStatus status)
    {
        List<LinuxDistro> all = [.. status.Distros.Select(d => d with { Missing = [.. d.Missing, .. d.MissingForFull ?? []] })];
        return status.Need != LinuxNeed.Nothing || all.All(d => d.Missing.Count == 0) ? status with { Distros = all } : status with { Need = LinuxNeed.Packages, Distros = all };
    }

    /// <summary>Those that aren't on Home yet.</summary>
    LinuxStatus Offered(LinuxStatus status)
    {
        List<LinuxDistro> left = [.. status.Distros.Where(d => _only is null ? _desktops.Current.Systems.All(s => s.Id != d.Name) : d.Name == _only)];
        return left.Count > 0 || status.Distros.Count == 0 ? status with { Distros = left }
            : new(status.Distros.Any(d => d.Name == OwnLinux) ? LinuxNeed.Blocked : LinuxNeed.Distro, [], AllAdded);
    }

    const string AllAdded = "Every Linux on this PC is on Home already.";

    async Task LookAsync(string? distro)
    {
        var status = Offered(await _desktops.Setup.LookAsync(null, _closing.Token));
        var pick = status.Distros.FirstOrDefault(d => d.Name == distro) ?? status.Distros.FirstOrDefault(d => d.IsDefault) ?? status.Distros.FirstOrDefault();
        // Whether anything is missing in it can only be seen by starting it.
        if (pick is not null && status.Need == LinuxNeed.Nothing) status = Offered(await _desktops.Setup.LookAsync(pick.Name, _closing.Token));
        if (_full) status = ForFull(status);
        _status = status;
        _filling = true;
        Choice.ItemsSource = status.Distros;
        Choice.SelectedItem = status.Distros.FirstOrDefault(d => d.Name == pick?.Name);
        _filling = false;
    }

    /// <summary>Runs one step while the dialog says what is going on, then shows what comes next.</summary>
    async Task<bool> WorkAsync(string words, Func<IProgress<string>, Task> step)
    {
        if (_busy) return false;
        _busy = true;
        (Heading.Text, Words.Text) = (words, "");
        Problem.Visibility = CommandArea.Visibility = Choice.Visibility = Visibility.Collapsed;
        Ring.Visibility = Visibility.Visible;
        IsPrimaryButtonEnabled = false;
        string? problem = null;
        try { await step(new Progress<string>(line => { if (_busy) Words.Text = line; })); }
        catch (OperationCanceledException) { return false; }
        catch (Exception x) { problem = x.Message; }
        finally { _busy = false; }
        if (_closing.IsCancellationRequested) return false;
        Render();
        if (problem is null) return true;
        Problem.Message = problem;
        Problem.Visibility = Visibility.Visible;
        return false;
    }

    void Render()
    {
        Ring.Visibility = CommandArea.Visibility = Visibility.Collapsed;
        var (need, detail) = (_status?.Need, _status?.Detail);
        var ready = need is LinuxNeed.Nothing or LinuxNeed.Packages;
        Choice.Visibility = ready && _status!.Distros.Count > 1 ? Visibility.Visible : Visibility.Collapsed;
        var title = Choice.Visibility == Visibility.Visible ? "Which Linux" : Picked?.Title ?? "Linux";
        (Heading.Text, Words.Text, PrimaryButtonText) = need switch
        {
            LinuxNeed.Wsl when detail == LinuxCheck.TooOld => ("WSL needs an update", "It's the part of Windows that runs Linux. An administrator has to allow the update.", "Update WSL"),
            LinuxNeed.Wsl => ("Windows needs one part added first", Before(detail) + "It's called WSL and comes from Microsoft. An administrator has to allow it, and Windows may want a restart.", "Add WSL"),
            LinuxNeed.Restart => ("Restart Windows to finish", "Choose Restart, not Shut down. Then come back here to go on.", ""),
            LinuxNeed.Blocked when detail == AllAdded => ("Nothing left to add", AllAdded, ""),
            LinuxNeed.Distro when detail == AllAdded => ("Add another one?", AllAdded + " SideDesk can add a separate one for your agents, Debian. It's free, downloads about 200 MB and needs 3 GB of space.", "Add Debian"),
            LinuxNeed.Blocked => ("Linux can't run on this PC yet", detail ?? "Windows didn't say why.", "Check again"),
            LinuxNeed.Distro => ("No Linux on this PC yet", Before(detail) + "SideDesk can add a free one, Debian. It downloads about 200 MB and needs 3 GB of space.", "Add Linux"),
            LinuxNeed.Packages => (title, Picked!.CanInstall ? _full ? $"A desktop with a taskbar and menu needs {Count(Picked.Missing.Count)} more." : $"It needs {Count(Picked.Missing.Count)} before it can show a desktop." : detail ?? $"It needs these first: {string.Join(", ", Picked.Missing)}.", Picked.CanInstall ? _only is null ? "Install and add" : "Install" : "Check again"),
            LinuxNeed.Nothing => (title, _only is null ? "It's ready." : "Nothing is missing.", _only is null ? "Add" : "Turn on"),
            _ => ("Linux couldn't be checked", "", "Check again"),
        };
        if (need == LinuxNeed.Packages && Picked!.CanInstall)
        {
            Command.Text = _desktops.Setup.InstallCommand(Picked);
            CommandArea.Visibility = Visibility.Visible;
        }
        IsPrimaryButtonEnabled = true;
        // Cancel has had the focus since the main button was missing, and a dialog highlights only the one in focus.
        DispatcherQueue.TryEnqueue(() => (GetTemplateChild("PrimaryButton") as Button)?.Focus(FocusState.Programmatic));

        static string Before(string? detail) => detail is null ? "" : detail + " ";
        static string Count(int n) => n == 1 ? "one small package" : $"{n} small packages";
    }

    async void OnChoice(object sender, SelectionChangedEventArgs e)
    {
        if (!_filling && Picked is { } pick) await WorkAsync($"Checking {pick.Title}", _ => LookAsync(pick.Name));
    }

    async void OnPrimary(ContentDialog sender, ContentDialogButtonClickEventArgs args)
    {
        args.Cancel = true;
        var (setup, cancel) = (_desktops.Setup, _closing.Token);
        switch (_status?.Need)
        {
            case LinuxNeed.Wsl:
                await WorkAsync("Adding WSL", async _ => { await setup.InstallWslAsync(cancel); await LookAsync(null); });
                break;
            case LinuxNeed.Distro:
                if (await WorkAsync("Adding Debian", async progress => { await setup.InstallDistroAsync(progress, cancel); await LookAsync(OwnLinux); }) && _status?.Need == LinuxNeed.Nothing) Add();
                break;
            case LinuxNeed.Packages when Picked is { CanInstall: true } pick:
                if (await WorkAsync($"Installing in {pick.Title}", async progress => { await setup.InstallPackagesAsync(pick, progress, cancel); await LookAsync(pick.Name); }) && _status?.Need == LinuxNeed.Nothing) Add();
                break;
            case LinuxNeed.Nothing when Picked is not null:
                Add();
                break;
            default:
                var name = Picked?.Name;
                await WorkAsync("Looking for Linux on this PC", _ => LookAsync(name ?? _only));
                break;
        }
    }

    void Add()
    {
        try { _desktops.AddLinux(Picked!); }
        catch (IOException x)
        {
            Problem.Message = "It couldn't be saved. " + x.Message;
            Problem.Visibility = Visibility.Visible;
            return;
        }
        _added = Picked!.Name;
        Hide();
    }

    void OnClosing(ContentDialog sender, ContentDialogClosingEventArgs args)
    {
        if (!args.Cancel && _added is null) _closing.Cancel();
    }
}
