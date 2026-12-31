using Microsoft.UI;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.Windows.Storage.Pickers;
using SideDesk.Core;
using Windows.System;

namespace SideDesk.Manage;

public sealed partial class OpenAppDialog : ContentDialog
{
    // An app that can't start says so at once; one that is slow to show itself can be watched on its screen.
    const int WaitMs = 2500;

    static Task<IReadOnlyList<InstalledApp>>? _list;

    readonly IEngine? _engine;
    readonly nint _owner;
    readonly string? _key, _linux;
    readonly AppChoice[] _extra = [];
    readonly Func<Task<IReadOnlyList<LinuxApp>>>? _programs;
    IReadOnlyList<AppChoice> _all = [];
    AppChoice? _typed;
    int _typing;
    Task<string?>? _opening;

    /// <param name="agent">Whose screen it opens on; null for the user's own.</param>
    public OpenAppDialog(IEngine engine, nint ownerWindow, AgentView? agent)
    {
        (_engine, _owner, _key) = (engine, ownerWindow, agent?.Key);
        InitializeComponent();
        if (agent is not null) Where.Text = Place(agent);
        this.MatchApp();
        _ = FillAsync();
    }

    static string Place(AgentView screen) => screen.Own ? $"It opens on {screen.Name}." : $"It opens on {screen.Name}'s desktop. You're in control there until you hand back.";

    /// <summary>For a program on a Linux desktop.</summary>
    public OpenAppDialog(IDesktops engine, nint ownerWindow, string system, string title, AgentView? screen, Func<Task<IReadOnlyList<LinuxApp>>> programs)
    {
        (_engine, _owner, _key, _programs, _linux) = (engine, ownerWindow, screen?.Key, programs, system);
        InitializeComponent();
        this.MatchApp();
        Where.Text = screen is null ? $"It opens on your own {title} desktop." : Place(screen);
        Search.PlaceholderText = "Program, command or website";
        AutomationProperties.SetName(Search, Search.PlaceholderText);
        Browse.Visibility = Visibility.Collapsed;
        Note.Text = "Your Windows files are in /mnt/c.";
        _ = FillAsync();
    }

    /// <summary>For choosing an app whose icon stays at the bottom.</summary>
    public OpenAppDialog(nint ownerWindow, string browser)
    {
        _owner = ownerWindow;
        InitializeComponent();
        this.MatchApp();
        (Title, PrimaryButtonText, Where.Text) = ("Add an icon", "Add", "It appears at the bottom of every desktop that you control.");
        Note.Text = "Right-click an icon there to move or remove it.";
        _extra = [PinnedApps.Browser with { Detail = browser }];
        _ = FillAsync();
    }

    /// <summary>What was chosen for an icon.</summary>
    public AppChoice? Icon { get; private set; }

    /// <summary>The name of the app that was opened.</summary>
    public string? Chosen { get; private set; }

    /// <summary>The start under way, or null when the user cancelled.</summary>
    public async Task<Task<string?>?> AskAsync(XamlRoot root)
    {
        XamlRoot = root;
        RequestedTheme = ((FrameworkElement)root.Content).ActualTheme;
        FitList();
        await ShowAsync();
        return _opening;
    }

    /// <summary>In a small window the list gives up the room, so that it ends inside the dialog.</summary>
    void FitList() => List.Height = Math.Clamp(XamlRoot.Size.Height - (Problem.Visibility == Visibility.Visible ? 384 : 304), 120, 288);

    async Task FillAsync()
    {
        try
        {
            if (_programs is not null) { Take([.. (await _programs()).Select(p => new AppChoice(p.Name, "", new(p.Command, "", null)))]); return; }
            // Shown at once from the last time, then brought up to date.
            if (_list is { IsCompletedSuccessfully: true } last) Take([.. last.Result.Select(a => a.Choice)]);
            Take([.. (await (_list = AppsFolder.ListAsync())).Select(a => a.Choice)]);
        }
        catch (Exception x)
        {
            Finding.IsActive = false;
            Show((_programs is null ? "Windows' list of apps couldn't be read. " : "The list of programs couldn't be read. ") + x.Message);
        }
    }

    void Take(IReadOnlyList<AppChoice> apps)
    {
        Finding.IsActive = false;
        List<AppChoice> choices = [.. _extra, .. apps];
        if (_all.SequenceEqual(choices)) return;
        _all = choices;
        Filter();
    }

    void Filter()
    {
        var words = Search.Text.Trim();
        // Names that start with what was typed come first.
        var found = _all.Where(a => a.Name.Contains(words, StringComparison.CurrentCultureIgnoreCase))
            .OrderBy(a => words.Length > 0 && !a.Name.StartsWith(words, StringComparison.CurrentCultureIgnoreCase)).ToList();
        // A command such as "chrome" can also be the name of an app in the list.
        if (_typed is { } typed && found.All(a => !a.Start.Command.Equals(typed.Start.Command, StringComparison.OrdinalIgnoreCase))) found.Add(typed);
        var chosen = Apps.SelectedItem;
        Apps.ItemsSource = found;
        Apps.SelectedItem = words.Length > 0 ? found.FirstOrDefault() : found.FirstOrDefault(a => a.Equals(chosen));
        Nothing.Text = $"No app, file or command is called \u201C{words}\u201D.";
        Nothing.Visibility = found.Count == 0 && _all.Count > 0 ? Visibility.Visible : Visibility.Collapsed;
        ShowReady();
    }

    void ShowReady() => IsPrimaryButtonEnabled = _opening is null && Apps.SelectedItem is not null;

    async void OnSearchText(object sender, TextChangedEventArgs e)
    {
        var typing = ++_typing;
        _typed = null;
        Filter();
        var text = Search.Text;
        if (_programs is not null) { if (text.Trim() is { Length: > 0 } command) { _typed = new(command, "", new(command, "", null), "Command"); Filter(); } return; }
        // Looking for a file on the network can take seconds.
        var typed = await Task.Run(() => { try { return AppChoice.Typed(text, AppsFolder.Shortcut); } catch (Exception) { return null; } });
        if (typed is null || typing != _typing) return;
        _typed = typed;
        Filter();
    }

    async void OnBrowse(object sender, RoutedEventArgs e)
    {
        try
        {
            var picker = new FileOpenPicker(Win32Interop.GetWindowIdFromWindow(_owner)) { FileTypeFilter = { "*" } };
            if (await picker.PickSingleFileAsync() is not { } picked) return;
            Search.Text = $"\"{picked.Path}\"";
            Search.Focus(FocusState.Programmatic);
        }
        catch (Exception x) { Show(x.Message); }
    }

    public static double RowHeight(string detail) => detail.Length > 0 ? 52 : 36;
    public static Visibility HasDetail(string detail) => detail.Length > 0 ? Visibility.Visible : Visibility.Collapsed;
    public static string? Tip(string detail) => detail.Length > 0 ? detail : null;

    void OnSelected(object sender, SelectionChangedEventArgs e) => ShowReady();

    void OnSearchKey(object sender, KeyRoutedEventArgs e)
    {
        var step = e.Key switch { VirtualKey.Down => 1, VirtualKey.Up => -1, _ => 0 };
        if (step == 0 || Apps.Items.Count == 0) return;
        e.Handled = true;
        Apps.SelectedIndex = Math.Clamp(Apps.SelectedIndex + step, 0, Apps.Items.Count - 1);
        Apps.ScrollIntoView(Apps.SelectedItem);
    }

    async void OnDoubleTapped(object sender, DoubleTappedRoutedEventArgs e)
    {
        if (IsPrimaryButtonEnabled && (e.OriginalSource as FrameworkElement)?.DataContext is AppChoice && await OpenAsync()) Hide();
    }

    async void OnOpen(ContentDialog sender, ContentDialogButtonClickEventArgs args)
    {
        var deferral = args.GetDeferral();
        args.Cancel = !await OpenAsync();
        deferral.Complete();
    }

    async Task<bool> OpenAsync()
    {
        var app = (AppChoice)Apps.SelectedItem;
        if (_engine is null) { Icon = app; return true; }
        Chosen = app.Name;
        var opening = _opening = _key is null && _linux is not null ? ((IDesktops)_engine).OpenAppOnAsync(_linux, app.Name, app.Start) : _engine.OpenAppAsync(app.Name, app.Start, _key);
        Problem.Visibility = Visibility.Collapsed;
        FitList();
        Finding.IsActive = true;
        ShowReady();
        await Task.WhenAny(opening, Task.Delay(WaitMs));
        Finding.IsActive = false;
        if (!opening.IsFaulted) return true;
        _opening = null;
        Show(opening.Exception!.InnerException!.Message);
        ShowReady();
        return false;
    }

    void Show(string problem)
    {
        Problem.Message = problem;
        Problem.Visibility = Visibility.Visible;
        if (XamlRoot is not null) FitList();
    }
}
