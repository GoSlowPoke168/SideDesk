using Microsoft.UI.Dispatching;
using Microsoft.UI.Input;
using Microsoft.UI.System;
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using SideDesk.Core.Engine;
using SideDesk.Core;
using SideDesk.Engine;
using SideDesk.Home;
using SideDesk.Input;
using SideDesk.Live;
using SideDesk.Manage;
using Windows.Graphics;

namespace SideDesk;

public sealed partial class MainWindow : Window, IHome
{
    const double NarrowBelow = 900;

    readonly Workspace _work;
    readonly nint _handle;
    readonly PictureInput _input;
    readonly HistoryPane _history = new();
    readonly OverlappedPresenter _presenter;

    string? _held;
    bool _heldSeen, _dialogOpen, _busyControl, _syncingTabs, _viewing, _narrow, _active, _opened, _ownFailed;
    readonly DispatcherQueueTimer _windowsTimer;
    readonly PinnedApps _pins;
    readonly string _data;
    readonly Dictionary<string, Task<IReadOnlyList<LinuxApp>>> _linuxApps = [];
    /// <summary>Systems whose change is under way, by the user's own click.</summary>
    readonly HashSet<string> _turningOn = [], _turningOff = [];
    readonly HomePage _home;
    readonly IRecents _recents;
    readonly FullScreenBar _fullBar;
    string? _startedNote, _historyOf, _handingBack;
    HashSet<string> _known = [];
    readonly ThemeSettings _theme;
    RectInt32[] _passthrough = [];

    /// <param name="pins">The icons that the user keeps at the bottom.</param>
    /// <param name="data">The folder for what the user chose.</param>
    public MainWindow(Workspace work, PinnedApps pins, IRecents recents, string data)
    {
        InitializeComponent();
        (_work, _pins, _recents, _data) = (work, pins, recents, data);
        Quality.SelectedIndex = Sharpness.IsSharp(data) ? 0 : 1;
        SignInWith.SelectedIndex = SignIn.UsesHello(data) ? 1 : 0;
        Closing.SelectedIndex = WhenClosed.Stops(data) ? 1 : 0;
        _handle = WinRT.Interop.WindowNative.GetWindowHandle(this);
        _presenter = (OverlappedPresenter)AppWindow.Presenter;
        ExtendsContentIntoTitleBar = true;
        SetTitleBar(TitleRow);
        AppWindow.TitleBar.PreferredHeightOption = TitleBarHeightOption.Tall;
        AppWindow.SetIcon(Path.Combine(AppContext.BaseDirectory, "Assets", "SideDesk.ico"));

        _home = new(this, _handle);
        _home.Notice.CloseButtonClick += OnCloseNotice;
        HomeArea.Children.Add(_home);
        _fullBar = new(Root, () => ShowFull(false), key => Go(key));
        HistoryArea.Child = _history;
        HistoryArea.AddHandler(UIElement.PointerReleasedEvent, new PointerEventHandler((_, _) => _input!.Focus()), handledEventsToo: true);
        Live.Attach(_handle);
        _input = new(Live, TypingBox, input => { if (_held is { } key) _work.Engine.Send(key, input); }, LeavePicture, () => _active);

        Windows.Picked += id => { if (_held is { } key) _work.Engine.Send(key, new UserInput.Front(id)); _input.Focus(); };
        Windows.Start = StartPinAsync;
        Windows.AddWanted += AddIcon;
        _windowsTimer = DispatcherQueue.CreateTimer();
        _windowsTimer.Interval = TimeSpan.FromMilliseconds(700);
        _windowsTimer.Tick += (_, _) => _ = ShowWindowsAsync();
        Root.KeyDown += (_, e) => { if (e.Key == global::Windows.System.VirtualKey.Escape && _full && _held is null) { e.Handled = true; ShowFull(false); } };
        Root.SizeChanged += (_, _) => FitWidth();
        Tabs.SizeChanged += (_, _) => FitTabs();
        TitleRow.LayoutUpdated += MarkTitleBarControls;
        Root.Loaded += (_, _) => { FitScale(); Root.XamlRoot.Changed += (_, _) => FitScale(); };
        Activated += (_, e) =>
        {
            _active = e.WindowActivationState != WindowActivationState.Deactivated;
            if (_active) _input.Focus(); else _input.Release();
            if (_active && !_opened) { _opened = true; DispatcherQueue.TryEnqueue(DispatcherQueuePriority.Low, HideFirstFocus); }
        };
        AppWindow.Changed += (_, e) =>
        {
            if (e.DidPositionChange) Live.PlacePointer();
            if (e.DidVisibilityChange || e.DidPresenterChange || e.DidSizeChange) Watch();
        };
        _theme = ThemeSettings.CreateForWindowId(AppWindow.Id);
        _theme.Changed += (_, _) => ColorCaptionButtons();
        Root.ActualThemeChanged += (_, _) => ColorCaptionButtons();
        ColorCaptionButtons();
        _ = ShowConnectedAsync();
        _work.Changed += Render;
        _work.Engine.PointerChanged += OnPointerShape;
        Render();
    }

    /// <summary>Windows focuses the first button of a new window as if by keyboard, with a ring around it. Tab still starts there.</summary>
    void HideFirstFocus()
    {
        if (Root.XamlRoot is { } root && FocusManager.GetFocusedElement(root) is Control first) first.Focus(FocusState.Pointer);
    }

    public event Action<string>? PopOutWanted;

    public bool Minimized => AppWindow.Presenter is OverlappedPresenter { State: OverlappedPresenterState.Minimized };

    public void Minimize() { ShowFull(false); _presenter.Minimize(); }

    public void ToggleHistory(bool open)
    {
        HistoryButton.IsChecked = open;
        Live.SmoothNext();
        ShowHistoryArea();
        if (open) Motion.Enter(HistoryArea, fromX: 24);
        RenderHistory();
    }

    /// <summary>The user's own screen has no history worth reading.</summary>
    void ShowHistoryArea() => HistoryArea.Visibility = HistoryButton.IsChecked == true && _work.Selected is not { Own: true } ? Visibility.Visible : Visibility.Collapsed;

    /// <summary>Hands back control and stops drawing; agents keep working.</summary>
    public async Task LeaveAsync()
    {
        if (_held is { } key) { Release(); await Task.WhenAny(Quietly(_work.Engine.HandBackAsync(key)), Task.Delay(1000)); }
        Live.Hidden = true;
        _home.Drawn = false;
        if (_viewing) _work.Engine.SetViewing(_handle, _viewing = false);
    }

    public void Retire()
    {
        _work.Changed -= Render;
        _work.Engine.PointerChanged -= OnPointerShape;
        TitleRow.LayoutUpdated -= MarkTitleBarControls;
        Live.Detach();
    }

    // ---- what is shown ----

    void Render()
    {
        CheckControl();
        CheckStarted();
        RenderTabs();
        var open = _work.Selected is { } agent && !_turningOff.Contains(agent.System) ? _work.Selected : null;
        if (open is null) ShowFull(false);
        Work.Visibility = open is null ? Visibility.Collapsed : Visibility.Visible;
        HomeArea.Visibility = open is null ? Visibility.Visible : Visibility.Collapsed;
        if (open is not null) RenderWork(open);
        else Live.Clear();
        _home.Show(_work.Snapshot, _turningOff, _turningOn);
        RenderHistory();
        Watch();
    }

    /// <summary>A task that was announced as starting is here now.</summary>
    void CheckStarted()
    {
        var keys = _work.Agents.Where(a => !a.Own).Select(a => a.Key).ToHashSet();
        if (_startedNote is not null && !keys.IsSubsetOf(_known))
        {
            foreach (var bar in new[] { NoticeBar, _home.Notice }) if (bar.IsOpen && bar.Message == _startedNote) Open(bar, false);
            _startedNote = null;
        }
        _known = keys;
    }

    void RenderTabs()
    {
        _syncingTabs = true;
        List<AgentView> agents = [.. _work.Agents.Where(a => !_turningOff.Contains(a.System))];
        for (var i = 0; i < agents.Count; i++)
        {
            if (Tabs.TabItems.Count > i + 1 && AgentTab.Of(Tabs.TabItems[i + 1]).Key == agents[i].Key) continue;
            var moved = AgentTabs.FirstOrDefault(t => t.Key == agents[i].Key);
            if (moved is not null) Tabs.TabItems.Remove(moved.Item);
            Tabs.TabItems.Insert(i + 1, (moved ?? NewTab(agents[i].Key)).Item);
        }
        while (Tabs.TabItems.Count > agents.Count + 1) Tabs.TabItems.RemoveAt(Tabs.TabItems.Count - 1);

        foreach (var (tab, agent) in AgentTabs.Zip(agents)) tab.Show(agent, agent.Key == _held);
        FitTabs();
        Tabs.SelectedItem = AgentTabs.FirstOrDefault(t => t.Key == _work.Selected?.Key)?.Item ?? HomeTab;
        _fullBar.Show(agents, _work.Selected?.Key);
        _syncingTabs = false;
    }

    /// <summary>Home comes first and is no agent's.</summary>
    IEnumerable<AgentTab> AgentTabs => Tabs.TabItems.Skip(1).Select(AgentTab.Of);

    AgentTab NewTab(string key)
    {
        var tab = new AgentTab(key);
        tab.Resized += FitTabs;
        return tab;
    }

    /// <summary>When the tabs don't all fit, only the selected one keeps its state in words; the dots stay.</summary>
    void FitTabs()
    {
        var tabs = AgentTabs.ToList();
        var room = tabs.Sum(t => t.FullWidth) + HomeTab.ActualWidth + NewButton.ActualWidth + 24 <= Tabs.ActualWidth;
        foreach (var tab in tabs) tab.ShowWord(room || tab.Key == _work.Selected?.Key);
    }

    void RenderWork(AgentView agent)
    {
        var mine = _held == agent.Key;
        // Until the engine has done it, the snapshot still says that the user is in control.
        var leaving = !mine && _handingBack == agent.Key && agent.State == AgentState.You;
        var detail = agent.Own ? agent.Detail : mine ? $"{agent.Name}'s clicks and typing wait. Press Ctrl+Alt+Home to hand back." : leaving ? $"{agent.Name} can go on in a moment." : agent.Detail;
        SetText(Headline, agent.Own ? agent.Headline : mine ? "You're in control" : leaving ? "Handing back" : agent.Headline);
        Detail.Visibility = detail.Length > 0 ? Visibility.Visible : Visibility.Collapsed;
        SetText(Detail, detail);
        Primary.Content = mine ? "Hand back" : "Take over";
        Primary.IsEnabled = !_busyControl && _handingBack != agent.Key;

        HistoryButton.Visibility = Primary.Visibility = agent.Own ? Visibility.Collapsed : Visibility.Visible;
        ShowHistoryArea();

        // Which program an agent is can't always be told, as with ChatGPT's app.
        (StopIcon.Glyph, StopWord.Text) = agent.Own || agent.Agent is null ? ("\uE711", "Close desktop") : ("\uEE95", "Stop " + agent.Name);
        AutomationProperties.SetName(StopButton, StopWord.Text);
        ToolTipService.SetToolTip(StopArea, _narrow ? StopWord.Text : null);

        var help = !mine && agent.State == AgentState.NeedsYou ? agent.Help ?? "" : null;
        if (help is not null)
        {
            HelpBar.Title = agent.Name + " needs you";
            HelpBar.Message = help.Length > 300 ? help[..299] + "\u2026" : help;
        }
        Open(HelpBar, help is not null);

        Live.InControl = mine;
        _input.Desk = agent.Key;
        _input.On = mine && !_dialogOpen;
        _input.Copies(agent.Copies);
        Live.Show(_work.Snapshot.SourceOf(agent), agent.Tile, agent.Pointer);
    }

    // ---- Home ----

    Words IHome.WordsFor(DeskSystem system) => system.State switch
    {
        DesktopState.SettingDisabled => new("Windows needs one change first, and an administrator has to allow it, once.", "Turn on"),
        DesktopState.WaitingForPassword => new((SignIn.Ready(_data) ? "Windows is asking for your PIN, fingerprint or face in its own window. To type your password instead, choose Cancel there." : "Windows is asking for your password in its own window.") + " If you don't see it, look behind this one."),
        DesktopState.Starting => new(system.Id == DeskSystem.Windows ? "Signing in to a second desktop. You can keep working." : $"Starting {system.Title}.", Waiting: true),
        DesktopState.Failed => new(system.Error ?? $"{system.Title} didn't start, and didn't say why.", "Try again", Second: system.Id == DeskSystem.Windows ? null : "Check setup"),
        _ => new(((IHome)this).SignInNote(system), "Turn on"),
    };

    string IHome.SignInNote(DeskSystem system) => system.Id != DeskSystem.Windows ? "No sign-in needed"
        : SignIn.Ready(_data) ? "Asks for your PIN, fingerprint or face"
        : SignIn.UsesHello(_data) ? "Asks for your password once more, then for your PIN, fingerprint or face"
        : "Asks for your Windows password, which SideDesk never saves";

    void IHome.Pick(DeskTile tile)
    {
        Live.GrowFrom(tile.At);
        Go(tile.Key);
    }

    async void IHome.Close(string key) => await CloseAsync(key);

    async void IHome.Switch(string system, bool on)
    {
        if (on) await TurnOnAsync(system);
        else await TurnOffAsync(system);
    }

    async void IHome.Remove(string system)
    {
        if (await ConfirmCloseAsync(system, $"Remove {_work.System(system)!.Title} from Home?", "Its files and programs stay, and Add Linux brings it back.", "Remove")) await Quietly(_work.Engine.RemoveLinuxAsync(system));
    }

    async void IHome.CheckSetup(string system) => await AddLinuxAsync(system);
    async void IHome.AddLinux() => await AddLinuxAsync();

    IEnumerable<MenuFlyoutItemBase> IHome.Choices(DeskSystem system) => new NewMenu(system, _recents, OpenAppOn, NewDesktop, () => _ = NewTaskAsync(system.Id), recent => _ = ReopenAsync(recent)).Items;

    /// <summary>Opens a desktop, or Home without a key.</summary>
    void Go(string? key)
    {
        if (_held is not null && _held != key) HandBack();
        foreach (var bar in new[] { NoticeBar, _home.Notice }) Open(bar, false);
        _ownFailed = false;
        _work.Select(key);
    }

    void RenderHistory()
    {
        var agent = HistoryArea.Visibility == Visibility.Visible && Work.Visibility == Visibility.Visible ? _work.Selected : null;
        if (agent?.Key == _historyOf) return;
        _historyOf = agent?.Key;
        if (agent is null) _history.Clear();
        else _history.Show(_work.Engine, agent.Key, agent.Name);
    }

    /// <summary>The desktop only draws while someone watches it.</summary>
    void Watch()
    {
        var shown = AppWindow.IsVisible && !Minimized;
        Live.Hidden = !shown;
        var open = Work.Visibility == Visibility.Visible;
        _home.Drawn = shown && !open;
        var viewing = shown && (open || _home.Tiles.Any());
        if (viewing != _viewing) _work.Engine.SetViewing(_handle, _viewing = viewing);
        HoldOwn(shown && open);
    }

    /// <summary>No agent works on the user's own screen, so showing it is enough to use it.</summary>
    void HoldOwn(bool shown)
    {
        if (_work.Selected is not { Own: true } own || !shown) _ownFailed = false;
        else if (_held is null && !_busyControl && _handingBack is null && !_ownFailed) _ = TakeOverAsync(own.Key);
    }

    void Open(InfoBar bar, bool open)
    {
        if (bar.IsOpen == open && bar.Visibility == (open ? Visibility.Visible : Visibility.Collapsed)) return;
        if (bar != _home.Notice) Live.SmoothNext();
        bar.IsOpen = open;
        bar.Visibility = open ? Visibility.Visible : Visibility.Collapsed;
        if (open) Motion.Enter(bar, fromY: -8);
    }

    /// <summary>Messages show on the page that is open.</summary>
    InfoBar Notice => _work.Selected is null ? _home.Notice : NoticeBar;

    void Tell(InfoBarSeverity severity, string text)
    {
        Notice.Severity = severity;
        Notice.Message = text;
        Open(Notice, true);
    }

    static void SetText(TextBlock block, string text)
    {
        if (block.Text != text) block.Text = text;
        if (block.TextTrimming != TextTrimming.None) ToolTipService.SetToolTip(block, block.IsTextTrimmed ? text : null);
    }

    // ---- control ----

    void CheckControl()
    {
        if (_held is null) return;
        if (_work.Selected?.Key != _held && _work.Agents.Any(a => a.Key == _held))
        {
            var left = _held;
            Release();
            _ = Quietly(_work.Engine.HandBackAsync(left));
            return;
        }
        var agent = _work.Agents.FirstOrDefault(a => a.Key == _held);
        if (agent?.State == AgentState.You) _heldSeen = true;
        else if (agent is null || _heldSeen)
        {
            Release();
            if (agent is { Own: false }) Tell(InfoBarSeverity.Informational, $"{agent.Name} has control again, because nothing was clicked or typed for a while.");
        }
    }

    async Task ShowWindowsAsync()
    {
        if (_held is not { } key || await _work.Engine.WindowsAsync(key) is not { } windows || _held != key) return;
        if (Windows.Visibility == Visibility.Collapsed) await ShowIconsAsync(key);
        if (_held != key) return;
        Windows.Show(windows);
        ShowWindowBar(true);
    }

    async Task ShowIconsAsync(string key)
    {
        if (_work.Agents.FirstOrDefault(a => a.Key == key) is not { Linux: true } screen) { Windows.ShowPins(_pins); return; }
        IReadOnlyList<LinuxApp> apps = [];
        try { apps = await LinuxAppsAsync(screen.System); } catch (Exception x) when (x is InvalidOperationException or IOException) { }
        if (_held == key) Windows.ShowPrograms(LinuxPins.Of(apps));
    }

    Task<IReadOnlyList<LinuxApp>> LinuxAppsAsync(string system, bool again = false)
    {
        if (again || !_linuxApps.TryGetValue(system, out var known) || known.IsFaulted) _linuxApps[system] = known = _work.Engine.Setup.AppsAsync(system);
        return known;
    }

    void ShowWindowBar(bool show)
    {
        if (show == (Windows.Visibility == Visibility.Visible)) return;
        Live.SmoothNext();
        Windows.Visibility = show ? Visibility.Visible : Visibility.Collapsed;
        _fullBar.HasWindows = show;
        if (show && !_full) Motion.Enter(Windows, fromY: 12);
    }

    void Release()
    {
        _windowsTimer.Stop();
        ShowWindowBar(false);
        Windows.Show([]);
        _input.On = false;
        Live.InControl = false;
        _held = null;
        _heldSeen = false;
    }

    async void OnPrimary(object sender, RoutedEventArgs e)
    {
        if (_held is not null) HandBack();
        else if (_work.Selected is { } agent) await TakeOverAsync(agent.Key);
    }

    public async Task TakeOverAsync(string key)
    {
        _work.Select(key);
        CheckControl();
        if (_work.Selected is not { } agent || agent.Key != key || _held == key || _busyControl || _handingBack == key) return;
        _busyControl = true;
        Primary.IsEnabled = false;
        try
        {
            if (await _work.Engine.TakeOverAsync(key))
            {
                if (_work.Selected?.Key == key) { _held = key; _windowsTimer.Start(); _ = ShowWindowsAsync(); }
                else await _work.Engine.HandBackAsync(key);
            }
            else { _ownFailed = agent.Own; Tell(InfoBarSeverity.Informational, agent.Own ? "Your screen didn't answer. Select its tab to try again." : $"Couldn't take over {agent.Name}. Another window may have control."); }
        }
        catch (Exception x) { _ownFailed = agent.Own; Tell(InfoBarSeverity.Error, $"Couldn't take over {agent.Name}. {x.Message}"); }
        _busyControl = false;
        Render();
    }

    void OnPointerShape(string key, PointerShape shape) => DispatcherQueue.TryEnqueue(() => { if (_held == key) Live.Shape = shape; });

    async void HandBack()
    {
        if (_held is not { } key) return;
        Release();
        _handingBack = key;
        Render();
        await Quietly(_work.Engine.HandBackAsync(key));
        // Taking over again before this shows would look like the engine had ended it.
        for (var i = 0; i < 20 && _work.Agents.Any(a => a.Key == key && a.State == AgentState.You); i++) await Task.Delay(100);
        _handingBack = null;
        Render();
    }

    void OnHandBackKeys(KeyboardAccelerator sender, KeyboardAcceleratorInvokedEventArgs args)
    {
        args.Handled = _held is not null || _full;
        if (_full) ShowFull(false); else LeavePicture();
    }

    /// <summary>There is nobody to hand the user's own screen to, so only the keyboard leaves it.</summary>
    void LeavePicture()
    {
        if (_full) ShowFull(false);
        else if (_held is not null && _work.Selected is { Own: true }) NewButton.Focus(FocusState.Keyboard);
        else HandBack();
    }

    async void OnDismissHelp(InfoBar sender, object args)
    {
        Live.SmoothNext();
        if (_work.Selected is { } agent) await Quietly(_work.Engine.DismissHelpAsync(agent.Key));
    }

    void OnCloseNotice(InfoBar sender, object args)
    {
        Open(sender, false);
        _input.Focus();
    }

    // ---- buttons ----

    void OnTabSelected(object sender, SelectionChangedEventArgs e)
    {
        if (!_syncingTabs && Tabs.SelectedItem is { } item) Go(ReferenceEquals(item, HomeTab) ? null : AgentTab.Of(item).Key);
    }

    async void OnTabClose(TabView sender, TabViewTabCloseRequestedEventArgs e) => await CloseAsync(AgentTab.Of(e.Tab).Key);

    void OnHistory(object sender, RoutedEventArgs e)
    {
        ToggleHistory(HistoryButton.IsChecked == true);
        _input.Focus();
    }

    void OnPopOut(object sender, RoutedEventArgs e) { if (_work.Selected is { } agent) PopOutWanted?.Invoke(agent.Key); }

    void OnNewMenu(object? sender, object e)
    {
        var menu = (MenuFlyout)sender!;
        menu.Items.Clear();
        foreach (var item in new NewMenu(_work.Snapshot.Systems, _recents, OpenAppOn, NewDesktop, () => _ = NewTaskAsync(), () => _ = AddLinuxAsync(), recent => _ = ReopenAsync(recent)).Items) menu.Items.Add(item);
    }

    void OnFull(object sender, RoutedEventArgs e) { ShowFull(true); _input.Focus(); }

    /// <param name="system">The one that is chosen at first, or null for the last used one.</param>
    public Task NewTaskAsync(string? system = null) => OverPictureAsync(async () =>
    {
        // A tool that isn't connected couldn't use the agent desktop. Tools the user added can't be checked.
        var links = await _work.Connections.ListAsync();
        AgentTool[] tools = [.. _work.Runner.Tools.Where(t => t.Connection is null || links.Any(l => l.Connected && l.Tool.Id == t.Id))];
        if (await new NewTaskDialog(_work.Runner, tools, _work.Snapshot.Systems, system, TurnOnAsync, _handle).AskAsync(Root.XamlRoot) is not { } task) return;
        _startedNote = $"{AgentTools.ById(task.Tool)?.Name ?? task.Tool} is starting in its own terminal. It shows up here when it first uses the desktop.";
        Tell(InfoBarSeverity.Informational, _startedNote);
    });

    async void OpenAppOn(string system) { if (await TurnOnAsync(system)) await OpenAppAsync(system); }

    /// <summary>Opens on the desktop that is shown, or on Home on the user's first own one of that system, made if there is none.</summary>
    public async Task OpenAppAsync(string system)
    {
        Task<string?>? opening = null;
        var agent = _work.Selected is { } shown && shown.System == system ? shown : null;
        var title = _work.System(system)!.Title;
        var dialog = system == DeskSystem.Windows ? new OpenAppDialog(_work.Engine, _handle, agent) : new OpenAppDialog(_work.Engine, _handle, system, title, agent, () => LinuxAppsAsync(system, again: true));
        await OverPictureAsync(async () => opening = await dialog.AskAsync(Root.XamlRoot));
        if (opening is not null) await ShowOpenedAsync(opening, agent?.Key, dialog.Chosen, system);
    }

    async void NewDesktop(string system, NewKind kind)
    {
        if (kind == NewKind.Full && _work.System(system) is { CanBeFull: false })
        {
            string? ready = null;
            await OverPictureAsync(async () => ready = await new LinuxDialog(_work.Engine, system, full: true).AskAsync(Root.XamlRoot));
            if (ready is null) return;
        }
        if (!await TurnOnAsync(system)) return;
        try
        {
            var key = await _work.Engine.NewOwnAsync(system, kind == NewKind.Full);
            var start = Task.FromResult<string?>(null);
            if (kind == NewKind.Terminal)
            {
                var terminal = LinuxPins.Of(await LinuxAppsAsync(system)).FirstOrDefault(p => p.Kind == LinuxPins.Kind.Terminal).App ?? new("Terminal", "x-terminal-emulator");
                start = _work.Engine.OpenAppAsync(terminal.Name, new(terminal.Command, "", null), key);
            }
            await ShowOpenedAsync(start, key, null, system);
        }
        catch (Exception x) { Tell(InfoBarSeverity.Warning, x.Message); }
    }

    /// <summary>A closed chat continues in its own terminal; a desktop of the user's own opens its apps again.</summary>
    async Task ReopenAsync(RecentDesk recent)
    {
        try
        {
            if (recent.Session is { } session && AgentTools.ById(recent.Tool) is { } tool)
            {
                // Its apps can only come back to a desktop that is on.
                var on = _work.System(recent.System) is not null && await TurnOnAsync(recent.System);
                _work.Runner.Resume(tool, session);
                _startedNote = $"{tool.Name} is opening in its own terminal{(session.Id is null ? ". Pick the chat there" : "")}. "
                    + (!on ? "Its apps open again once their desktop is on." : tool.ChatKey is null ? "Its apps open again on its desktop." : "Its apps open again when it next uses its desktop.");
                Tell(InfoBarSeverity.Informational, _startedNote);
                return;
            }
            if (!await TurnOnAsync(recent.System)) return;
            var key = await _work.Engine.NewOwnAsync(recent.System, recent.Full);
            _recents.Remove(recent.Id);
            await ShowOpenedAsync(OpenAllAsync(), key, null, recent.System);

            async Task<string?> OpenAllAsync()
            {
                List<string> problems = [];
                foreach (var app in recent.Apps)
                    try { if (await _work.Engine.OpenAppAsync(app.Name, app.Start, key) is { } problem) problems.Add(problem); }
                    catch (Exception x) { problems.Add(x.Message); }
                return problems.Count > 0 ? string.Join(" ", problems) : null;
            }
        }
        catch (Exception x) { Tell(InfoBarSeverity.Warning, x.Message); }
    }

    async Task StartPinAsync(AppChoice app)
    {
        _input.Focus();
        if (_work.Selected is not { } agent) return;
        var opening = _work.Engine.OpenAppAsync(app.Name, app.Start, agent.Key);
        // Only a slow one is worth a message, which moves the picture.
        await Task.WhenAny(opening, Task.Delay(2500));
        if (_held == agent.Key) { await ShowOpenedAsync(opening, agent.Key, app.Name, agent.System); return; }
        // The user has gone elsewhere, so only a problem is told.
        try { if (await opening is { } problem) Tell(InfoBarSeverity.Warning, problem); }
        catch (Exception x) { Tell(InfoBarSeverity.Warning, x.Message); }
    }

    async void AddIcon()
    {
        var dialog = new OpenAppDialog(_handle, AppsFolder.Browser().Name);
        await OverPictureAsync(async () => await dialog.AskAsync(Root.XamlRoot));
        if (dialog.Icon is not { } app) return;
        try { _pins.Add(app.Start == PinnedApps.Browser.Start ? PinnedApps.Browser : app); }
        catch (Exception x) { Tell(InfoBarSeverity.Error, "Couldn't save the icon. " + x.Message); }
        Windows.ShowPins(_pins);
    }

    /// <summary>Goes to the screen where something opens, takes control there, and tells what went wrong.</summary>
    /// <param name="key">Null for the user's first own one, which may still have to come.</param>
    async Task ShowOpenedAsync(Task<string?> opening, string? key, string? app, string system)
    {
        AgentView? Screen() => _work.Agents.FirstOrDefault(a => key is null ? a.Own && a.System == system : a.Key == key);
        for (var i = 0; i < 30 && !opening.IsFaulted && Screen() is null; i++) await Task.Delay(100);
        if (Screen() is { } screen && !opening.IsFaulted)
        {
            _work.Select(screen.Key);
            await TakeOverAsync(screen.Key);
            // Selecting the user's own screen has already started this.
            while (_busyControl) await Task.Delay(50);
        }
        var wait = $"{app} is opening.";
        if (app is not null && !opening.IsCompleted) Tell(InfoBarSeverity.Informational, wait);
        string? problem;
        try { problem = await opening; } catch (Exception x) { problem = x.Message; }
        if (Notice.IsOpen && Notice.Message == wait) Open(Notice, false);
        if (problem is not null) Tell(InfoBarSeverity.Warning, problem);
    }

    /// <param name="only">Look at this one, which is on Home already.</param>
    public async Task AddLinuxAsync(string? only = null)
    {
        string? added = null;
        await OverPictureAsync(async () => added = await new LinuxDialog(_work.Engine, only).AskAsync(Root.XamlRoot));
        if (added is null) return;
        _home.Reveal(added);
        var on = await TurnOnAsync(added);
        _home.Reveal(added);
        if (on && _work.Selected is null) Tell(InfoBarSeverity.Success, $"{_work.System(added)?.Title} is on. Open a desktop there with New desktop, or let an agent open its own.");
    }

    async void OnConnect(object sender, RoutedEventArgs e) => await ConnectAsync();

    public async Task ConnectAsync(string? now = null, bool other = false)
    {
        var dialog = new ConnectDialog(_work.Connections);
        await OverPictureAsync(() => dialog.ShowAsync(Root.XamlRoot, now, other));
        await ShowConnectedAsync();
        // It can be closed while a tool is still being connected.
        if (dialog.Unfinished is not { Count: > 0 } late) return;
        foreach (var problem in await Task.WhenAll(late)) if (problem is not null) Tell(InfoBarSeverity.Error, problem);
        await ShowConnectedAsync();
    }

    /// <summary>The logos of the connected tools beside the plug.</summary>
    async Task ShowConnectedAsync()
    {
        const int room = 4;
        List<AgentTool> tools;
        try { tools = [.. (await _work.Connections.ListAsync()).Where(l => l.Connected).Select(l => l.Tool)]; }
        catch (Exception x) when (x is IOException or UnauthorizedAccessException or InvalidOperationException) { return; }
        Connected.Children.Clear();
        foreach (var tool in tools.Take(room)) Connected.Children.Add(new ToolLogo(tool, 18, standIn: true));
        if (tools.Count > room) Connected.Children.Add(new TextBlock { Text = $"+{tools.Count - room}", Style = (Style)Application.Current.Resources["SecondaryCaption"], TextLineBounds = TextLineBounds.Tight, VerticalAlignment = VerticalAlignment.Center });
        ConnectWord.Visibility = tools.Count == 0 ? Visibility.Visible : Visibility.Collapsed;
        Connected.Visibility = tools.Count == 0 ? Visibility.Collapsed : Visibility.Visible;
        var words = tools.Count == 0 ? "Connect your AI tools" : "Connected: " + string.Join(", ", tools.Select(t => t.ConnectsAs));
        AutomationProperties.SetName(ConnectButton, words);
        ToolTipService.SetToolTip(ConnectButton, tools.Count == 0 ? null : words);
    }

    async void OnStop(object sender, RoutedEventArgs e) => await StopAsync();

    /// <summary>Asks first when apps are open there.</summary>
    async Task CloseAsync(string key)
    {
        if (_work.Agents.FirstOrDefault(a => a.Key == key) is not { } desk) return;
        if (await _work.Engine.WindowsAsync(key) is not { Count: 0 })
        {
            // The name of an agent on Linux ends with where it is.
            var place = " on " + AgentWords.Short(_work.System(desk.System)!.Title);
            var (name, where) = desk.Name.EndsWith(place) ? (desk.Name[..^place.Length], place) : (desk.Name, "");
            var (title, rest) = desk.Own ? ($"Close {desk.Name}?", "Agents keep working.") : ($"Close {name}'s desktop{where}?", $"{name} itself keeps running, and gets the desktop back if it needs it, with the apps it had started.");
            var sure = false;
            await OverPictureAsync(async () => sure = await StopConfirm.AskAsync(Root.XamlRoot, title, $"Every app on it closes, and work that isn't saved is lost. {rest}", "Close desktop", "Cancel"));
            if (!sure) return;
        }
        try { await _work.Engine.CloseAsync(key); }
        catch (Exception x) { Tell(InfoBarSeverity.Error, "Couldn't close the desktop. " + x.Message); }
    }

    public Task StopAsync() => _work.Selected switch
    {
        null => Task.CompletedTask,
        { Own: false, Agent: { } process } agent => StopAsync(agent, process),
        var desk => CloseAsync(desk.Key),
    };

    Task StopAsync(AgentView agent, ProcessRef process) => OverPictureAsync(async () =>
    {
        if (!await StopConfirm.AskAsync(Root.XamlRoot, agent.Name, _work.Runner.Owning(process) is not null)) return;
        try { await _work.Runner.StopAsync(process); }
        catch (Exception x) { Tell(InfoBarSeverity.Error, $"Couldn't stop {agent.Name}. {x.Message}"); }
    });

    /// <summary>A PC without a PIN has nothing to choose, unless Hello was chosen before.</summary>
    public async Task OfferHelloAsync(Func<Task<bool>> supported)
    {
        try { if (SignIn.UsesHello(_data) || await supported()) SignInArea.Visibility = Visibility.Visible; }
        catch (System.Runtime.InteropServices.COMException) { }
    }

    void OnSignIn(object sender, SelectionChangedEventArgs e)
    {
        var hello = SignInWith.SelectedIndex == 1;
        SignInNote.Text = hello ? "Your password stays on this PC, encrypted. Only your PIN, fingerprint or face can unlock it." : "You type it each time you turn the Windows desktops on.";
        if (hello == SignIn.UsesHello(_data)) return;
        try { SignIn.Choose(_data, hello); }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException) { SignInNote.Text = "The choice couldn't be saved: " + ex.Message; }
        Render();
    }

    void OnQuality(object sender, SelectionChangedEventArgs e)
    {
        var sharp = Quality.SelectedIndex == 0;
        QualityNote.Text = sharp ? "Text is as clear as on your own screen." : "Text is softer. Takes less memory, most of all with many desktops open.";
        if (sharp == Sharpness.IsSharp(_data)) return;
        try { Sharpness.Choose(_data, sharp); }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException) { QualityNote.Text = "The choice couldn't be saved: " + ex.Message; }
    }

    void OnClosing(object sender, SelectionChangedEventArgs e)
    {
        var stop = Closing.SelectedIndex == 1;
        ClosingNote.Text = stop ? "Its desktops turn off, and the apps open there close." : "Agents keep working. The icon next to the clock opens it again.";
        if (stop == WhenClosed.Stops(_data)) return;
        try { WhenClosed.Choose(_data, stop); }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException) { ClosingNote.Text = "The choice couldn't be saved: " + ex.Message; }
    }

    /// <summary>Whether that system is on in the end. A sign-in that was cancelled is no error.</summary>
    async Task<bool> TurnOnAsync(string system)
    {
        if (_work.StateOf(system) == DesktopState.On) return true;
        // Somebody else may be turning it on already; then this only waits.
        var mine = _work.StateOf(system) is not (DesktopState.WaitingForPassword or DesktopState.Starting) && _turningOn.Add(system);
        Render();
        if (mine && (_work.StateOf(system) != DesktopState.SettingDisabled || await _work.AllowDesktopAsync())) await Quietly(_work.Engine.TurnOnAsync(system));
        // Signing in goes on after that call; a second without progress means that it was cancelled or failed.
        for (var still = 0; still < 10 && _work.StateOf(system) != DesktopState.On; still++)
        {
            await Task.Delay(100);
            if (_work.StateOf(system) is DesktopState.WaitingForPassword or DesktopState.Starting || !mine && _turningOn.Contains(system)) still = 0;
        }
        if (mine) _turningOn.Remove(system);
        Render();
        return _work.StateOf(system) == DesktopState.On;
    }

    async Task TurnOffAsync(string system)
    {
        if (!await ConfirmCloseAsync(system, $"Turn off {_work.System(system)!.Title}?", "The windows and terminals on your own desktop stay open.", "Turn off")) { Render(); return; }
        await TurnOffNowAsync(system);
    }

    async Task TurnOffNowAsync(string system)
    {
        if (_held is not null && _work.Selected?.System == system) Release();
        if (_work.Selected?.System == system) _work.Select(null);
        _turningOff.Add(system);
        Render();
        await Quietly(_work.Engine.TurnOffAsync(system));
        _turningOff.Remove(system);
        Render();
    }

    /// <summary>False when the user keeps them on, or when one stays on.</summary>
    public async Task<bool> TurnAllOffAsync()
    {
        List<DeskSystem> Running() => [.. _work.Snapshot.Systems.Where(s => s.State is DesktopState.WaitingForPassword or DesktopState.Starting or DesktopState.On)];
        // One that is open already would keep the question from being asked.
        foreach (var popup in VisualTreeHelper.GetOpenPopupsForXamlRoot(Root.XamlRoot)) (popup.Child as ContentDialog)?.Hide();
        for (var tries = 0; _dialogOpen && tries < 20; tries++) await Task.Delay(50);
        if (_dialogOpen) return false;
        var on = Running();
        if (_work.Agents.Count > 0)
        {
            var sure = false;
            await OverPictureAsync(async () => sure = await StopConfirm.AskAsync(Root.XamlRoot, "Quit SideDesk?",
                $"{string.Join(" and ", on.Select(s => s.Title))} {(on.Count == 1 ? "turns" : "turn")} off. Every app open there closes, and work that isn't saved is lost.", "Quit", "Keep it running"));
            if (!sure) return false;
        }
        await Task.WhenAll(on.Select(s => TurnOffNowAsync(s.Id)));
        for (var tries = 0; Running().Count > 0 && tries < 30; tries++) await Task.Delay(100);
        if (Running().Count == 0) return true;
        Tell(InfoBarSeverity.Error, $"{string.Join(" and ", Running().Select(s => s.Title))} didn't turn off, so SideDesk is still open. Try again.");
        return false;
    }

    async Task<bool> ConfirmCloseAsync(string system, string title, string stays, string yes)
    {
        if (_work.Agents.All(a => a.System != system)) return true;
        var off = false;
        await OverPictureAsync(async () => off = await StopConfirm.AskAsync(Root.XamlRoot, title,
            "Every app open on its desktops closes, and work that isn't saved is lost. " + stays, yes, "Keep it"));
        return off;
    }

    // ---- full screen ----

    bool _full;

    public void ShowFull(bool full)
    {
        if (full == _full) return;
        _full = full;
        Live.SmoothNext();
        TitleHeight.Height = new(full ? 0 : 48);
        HeadHeight.Height = new(full ? 0 : 56);
        TitleRow.Visibility = Head.Visibility = full ? Visibility.Collapsed : Visibility.Visible;
        PictureArea.Margin = full ? new(0) : new(12, 0, 12, 12);
FullBack.Visibility = full ? Visibility.Visible : Visibility.Collapsed;
        Windows.Margin = full ? new(0) : new(12, 0, 12, 12);
        // The bar for full screen carries the windows too, or the picture would have to make room for them.
        if (full) { WindowsArea.Child = null; _fullBar.Take(Windows); RenderTabs(); } else { _fullBar.Release(); WindowsArea.Child = Windows; }
        if (full) AppWindow.SetPresenter(AppWindowPresenterKind.FullScreen); else AppWindow.SetPresenter(_presenter);
    }

    /// <summary>The live picture covers dialogs, so a still one takes its place while one is open.</summary>
    async Task OverPictureAsync(Func<Task> dialog)
    {
        if (_dialogOpen) return;
        _dialogOpen = true;
        _input.On = false;
        try
        {
            // The one that isn't shown pauses too: the page can change behind the dialog.
            if (_work.Selected is not { } agent)
            {
                await _home.SuspendAsync(key => _work.Engine.StillJpegAsync(key, 720));
                await Live.SuspendAsync(null);
            }
            else
            {
                var still = _work.Engine.StillJpegAsync(agent.Key);
                await Task.WhenAny(Quietly(still), Task.Delay(600));
                await Live.SuspendAsync(still.IsCompletedSuccessfully ? still.Result : null);
                await _home.SuspendAsync(_ => Task.FromResult<byte[]?>(null));
            }
            await dialog();
        }
        finally
        {
            _home.Resume();
            await Live.ResumeAsync();
            _dialogOpen = false;
            Render();
        }
    }

    static async Task Quietly(Task task)
    {
        try { await task; } catch { }
    }

    // ---- the window itself ----

    void FitScale()
    {
        var scale = Root.XamlRoot.RasterizationScale;
        _presenter.PreferredMinimumWidth = (int)Math.Ceiling(720 * scale);
        _presenter.PreferredMinimumHeight = (int)Math.Ceiling(520 * scale);
        CaptionColumn.Width = new(AppWindow.TitleBar.RightInset / scale);
        Watch();
    }

    /// <summary>Without this they take the accent colour when Windows is set to show it on title bars.</summary>
    void ColorCaptionButtons()
    {
        var bar = AppWindow.TitleBar;
        if (_theme.HighContrast)
        {
            bar.ButtonForegroundColor = bar.ButtonHoverForegroundColor = bar.ButtonPressedForegroundColor = bar.ButtonInactiveForegroundColor = null;
            bar.ButtonBackgroundColor = bar.ButtonInactiveBackgroundColor = bar.ButtonHoverBackgroundColor = bar.ButtonPressedBackgroundColor = null;
            return;
        }
        var ink = Root.ActualTheme == ElementTheme.Light ? (byte)0 : (byte)255;
        Windows.UI.Color Ink(byte alpha) => new() { A = alpha, R = ink, G = ink, B = ink };
        bar.ButtonForegroundColor = bar.ButtonHoverForegroundColor = Ink(ink == 0 ? (byte)0xE4 : (byte)0xFF);
        bar.ButtonPressedForegroundColor = Ink(0x9E);
        bar.ButtonInactiveForegroundColor = Ink(0x5D);
        bar.ButtonBackgroundColor = bar.ButtonInactiveBackgroundColor = Ink(0);
        bar.ButtonHoverBackgroundColor = Ink(0x0F);
        bar.ButtonPressedBackgroundColor = Ink(0x0A);
    }

    void FitWidth()
    {
        _narrow = Root.ActualWidth < NarrowBelow;
        StopWord.Visibility = _narrow ? Visibility.Collapsed : Visibility.Visible;
        Render();
    }

    void MarkTitleBarControls(object? sender, object e)
    {
        if (Root.XamlRoot is null || !AppWindow.IsVisible) return;
        var scale = Root.XamlRoot.RasterizationScale;
        List<RectInt32> rects = TitleRow.Visibility == Visibility.Visible ? [Around(ToolArea, ToolArea), Around(Tabs, NewButton)] : [];
        if (rects.SequenceEqual(_passthrough)) return;
        _passthrough = [.. rects];
        InputNonClientPointerSource.GetForWindowId(AppWindow.Id).SetRegionRects(NonClientRegionKind.Passthrough, _passthrough);

        RectInt32 Around(FrameworkElement first, FrameworkElement last)
        {
            var from = first.TransformToVisual(null).TransformPoint(default);
            var to = last.TransformToVisual(null).TransformPoint(new(last.ActualWidth, 0));
            return new((int)(from.X * scale), (int)(from.Y * scale), (int)((to.X - from.X) * scale), (int)(first.ActualHeight * scale));
        }
    }
}
