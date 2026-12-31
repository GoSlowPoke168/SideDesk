using Microsoft.UI;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.Windows.Storage.Pickers;
using SideDesk.Core;
using Windows.System;

namespace SideDesk.Manage;

public sealed partial class NewTaskDialog : ContentDialog
{
    readonly ITaskRunner _runner;
    readonly nint _owner;
    readonly List<string> _recent;
    readonly IReadOnlyList<DeskSystem> _systems;
    readonly Func<string, Task<bool>> _turnOn;
    static string? _last, _lastSystem;
    AgentTool? _tool;
    DeskSystem? _system;
    string? _folder;
    int _folderCheck;
    bool _folderMissing, _typingFolder, _starting, _closed;
    AgentTask? _started;

    /// <param name="tools">The ones that can use the agent desktop.</param>
    /// <param name="system">The one that is chosen at first, or null for the last used one.</param>
    /// <param name="turnOn">Turns a system on, and says whether it is on in the end.</param>
    public NewTaskDialog(ITaskRunner runner, IReadOnlyList<AgentTool> tools, IReadOnlyList<DeskSystem> systems, string? system, Func<string, Task<bool>> turnOn, nint ownerWindow)
    {
        (_runner, _systems, _turnOn, _owner) = (runner, systems, turnOn, ownerWindow);
        _recent = [.. runner.RecentFolders.Select(ProjectFolder.Shorten)];
        InitializeComponent();
        this.MatchApp();
        Closed += (_, _) => _closed = true;

        OfferTools(tools);
        OfferSystems(system ?? _lastSystem);
        if (_recent.Count > 0) Folder.Text = _recent[0];
        if (_recent.Count > 0) GotFocus += OnFirstFocus;
    }

    /// <summary>The started task, or null when the user cancelled.</summary>
    public async Task<AgentTask?> AskAsync(XamlRoot root)
    {
        XamlRoot = root;
        RequestedTheme = ((FrameworkElement)root.Content).ActualTheme;
        await ShowAsync();
        return _started;
    }

    // The dialog always focuses its first control as it opens. With the folder filled in, the task comes next.
    void OnFirstFocus(object sender, RoutedEventArgs e)
    {
        GotFocus -= OnFirstFocus;
        What.Focus(FocusState.Programmatic);
    }

    void OfferTools(IReadOnlyList<AgentTool> tools)
    {
        if (tools.Count == 0)
        {
            (NoTools.Visibility, Body.Visibility) = (Visibility.Visible, Visibility.Collapsed);
            CloseButtonText = "Close";
            return;
        }
        var last = _last ?? _runner.Running.LastOrDefault()?.Tool;
        Offer(Choices, tools, tool => tool.Name, Face, tools.FirstOrDefault(t => t.Id == last) ?? tools[0], tool =>
        {
            _tool = tool;
            PrimaryButtonText = $"Start {tool.Name}";
            ShowReady();
        });
    }

    void OfferSystems(string? wanted)
    {
        if (_systems.Count < 2) { _system = _systems.FirstOrDefault(); return; }
        Where.Visibility = Visibility.Visible;
        var chosen = _systems.FirstOrDefault(s => s.Id == wanted) ?? _systems.FirstOrDefault(s => s.State == DesktopState.On) ?? _systems[0];
        Offer(Desktops, _systems, system => system.Title, system => Label(system.Title), chosen, system =>
        {
            _system = system;
            WhereNote.Text = system.State == DesktopState.On ? "" : $"{system.Title} is off and turns on first.";
        });
    }

    void Offer<T>(Grid grid, IReadOnlyList<T> all, Func<T, string> name, Func<T, FrameworkElement> face, T chosen, Action<T> choose)
    {
        var columns = all.Count switch { 1 => 1, 2 or 4 => 2, _ => 3 };
        for (var i = 0; i < columns; i++) grid.ColumnDefinitions.Add(new());
        for (var i = 0; i < all.Count; i++)
        {
            if (i % columns == 0) grid.RowDefinitions.Add(new());
            var one = all[i];
            var choice = new RadioButton { Style = (Style)Resources["Choice"], Content = face(one), IsTabStop = false };
            AutomationProperties.SetName(choice, name(one));
            ToolTipService.SetToolTip(choice, name(one));
            Grid.SetRow(choice, i / columns);
            Grid.SetColumn(choice, i % columns);
            choice.Checked += (_, _) =>
            {
                // Tab stops once at the chosen one; the arrow keys do the rest.
                foreach (var other in grid.Children.OfType<RadioButton>()) (other.IsTabStop, other.IsChecked) = (other == choice, other == choice);
                choose(one);
            };
            grid.Children.Add(choice);
            if (Equals(one, chosen)) choice.IsChecked = true;
        }
    }

    void OnChoiceKey(object sender, KeyRoutedEventArgs e)
    {
        var grid = (Grid)sender;
        var columns = grid.ColumnDefinitions.Count;
        var step = e.Key switch { VirtualKey.Left => -1, VirtualKey.Right => 1, VirtualKey.Up => -columns, VirtualKey.Down => columns, _ => 0 };
        if (step == 0) return;
        e.Handled = true;
        var choices = grid.Children.OfType<RadioButton>().ToList();
        var next = choices.FindIndex(c => c.IsChecked == true) + step;
        if (next < 0 || next >= choices.Count) return;
        choices[next].IsChecked = true;
        choices[next].Focus(FocusState.Keyboard);
    }

    static Grid Face(AgentTool tool)
    {
        var name = Label(tool.Name);
        name.Margin = new();
        Grid.SetColumn(name, 1);
        return new Grid
        {
            Margin = new(8, 0, 8, 0), ColumnSpacing = 8,
            ColumnDefinitions = { new() { Width = GridLength.Auto }, new() },
            Children = { new ToolLogo(tool, 20, standIn: true), name },
        };
    }

    static TextBlock Label(string text) => new() { Text = text, Margin = new(8, 0, 8, 0), TextLineBounds = TextLineBounds.Tight, TextTrimming = TextTrimming.CharacterEllipsis, VerticalAlignment = VerticalAlignment.Center };

    void ShowReady() =>
        IsPrimaryButtonEnabled = !_starting && _folder is not null && !string.IsNullOrWhiteSpace(What.Text) && _tool is not null;

    void OnWhatText(object sender, TextChangedEventArgs e) => ShowReady();

    void OnFolderFocus(object sender, RoutedEventArgs e)
    {
        _typingFolder = true;
        ShowFolderProblem();
        if (_folderMissing) _ = CheckFolderAsync();
        Folder.ItemsSource = _recent;
        Folder.IsSuggestionListOpen = _recent.Count > 0;
    }

    void OnFolderLeft(object sender, RoutedEventArgs e)
    {
        _typingFolder = false;
        ShowFolderProblem();
    }

    void ShowFolderProblem() => FolderProblem.Text = _folderMissing && !_typingFolder ? "That folder doesn't exist." : "";

    void OnFolderText(AutoSuggestBox sender, AutoSuggestBoxTextChangedEventArgs e)
    {
        if (e.Reason == AutoSuggestionBoxTextChangeReason.UserInput)
            Folder.ItemsSource = _recent.Where(f => f.Contains(Folder.Text.Trim(), StringComparison.CurrentCultureIgnoreCase)).ToList();
        _ = CheckFolderAsync();
    }

    async Task CheckFolderAsync()
    {
        var check = ++_folderCheck;
        ShowFolder(null, missing: false);
        if (ProjectFolder.Resolve(Folder.Text) is not { } typed) return;
        // Looking for a network folder can take seconds.
        var exists = await Task.Run(() => Directory.Exists(typed));
        if (check == _folderCheck) ShowFolder(exists ? typed : null, missing: !exists);
    }

    void ShowFolder(string? folder, bool missing)
    {
        (_folder, _folderMissing) = (folder, missing);
        ShowFolderProblem();
        ShowReady();
    }

    async void OnBrowse(object sender, RoutedEventArgs e)
    {
        try
        {
            var picker = new FolderPicker(Win32Interop.GetWindowIdFromWindow(_owner));
            if (await picker.PickSingleFolderAsync() is { } picked) Folder.Text = ProjectFolder.Shorten(picked.Path);
        }
        catch (Exception x) { Show(x); }
    }

    async void OnStart(ContentDialog sender, ContentDialogButtonClickEventArgs args)
    {
        // It stays open and can be cancelled until the task has started.
        args.Cancel = true;
        (_starting, Body.IsEnabled) = (true, false);
        ShowReady();
        var (agent, folder, prompt) = (_tool!, _folder!, What.Text.Trim().ReplaceLineEndings("\n"));
        var system = _system;
        try
        {
            if (system is not null)
            {
                PrimaryButtonText = $"Turning on {system.Title}";
                var on = await _turnOn(system.Id);
                PrimaryButtonText = $"Start {agent.Name}";
                if (_closed) return;
                if (!on) throw new InvalidOperationException($"{system.Title} isn't on, so the task hasn't started. Try again{(_systems.Count > 1 ? ", or choose another desktop" : "")}.");
            }
            _started = await Task.Run(() => _runner.Start(agent, folder, prompt, system?.Id ?? DeskSystem.Windows));
            (_last, _lastSystem) = (agent.Id, system?.Id);
            Hide();
        }
        catch (Exception x)
        {
            Show(x);
            (_starting, Body.IsEnabled) = (false, true);
            ShowReady();
        }
    }

    void Show(Exception problem)
    {
        Problem.Message = problem.Message;
        Problem.Visibility = Visibility.Visible;
    }

    // In a small window the message starts out below the visible part.
    void OnProblemShown(object sender, SizeChangedEventArgs e) => Body.ChangeView(null, double.MaxValue, null);
}
