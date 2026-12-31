using System.Collections.ObjectModel;
using System.Globalization;
using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using SideDesk.Core;

namespace SideDesk.Manage;

public sealed partial class HistoryPane : UserControl
{
    static readonly string TimePattern = CultureInfo.CurrentCulture.DateTimeFormat.LongTimePattern.Replace("tt", "").Trim();

    readonly DispatcherQueueTimer _timer;
    IEngine? _engine;
    string _key = "", _name = "";
    bool _asking;

    internal ObservableCollection<HistoryEntry> Lines { get; } = [];

    public HistoryPane()
    {
        InitializeComponent();
        _timer = DispatcherQueue.CreateTimer();
        _timer.Interval = TimeSpan.FromSeconds(1);
        _timer.Tick += (_, _) => _ = RefreshAsync();
        Unloaded += (_, _) => _timer.Stop();
        Loaded += (_, _) => { if (_engine is not null) _timer.Start(); };
    }

    public void Show(IEngine engine, string key, string name)
    {
        if (ReferenceEquals(engine, _engine) && key == _key && name == _name) return;
        Clear();
        (_engine, _key, _name) = (engine, key, name);
        Heading.Text = $"What {name} did";
        _timer.Start();
        _ = RefreshAsync();
    }

    public void Clear()
    {
        _timer.Stop();
        _engine = null;
        _asking = false;
        Lines.Clear();
        Heading.Text = Message.Text = "";
    }

    async Task RefreshAsync()
    {
        if (_asking || _engine is not { } engine) return;
        var key = _key;
        _asking = true;
        IReadOnlyList<HistoryEntry>? latest = null;
        try { latest = await engine.HistoryAsync(key); }
        catch (Exception e) when (e is not OutOfMemoryException) { }

        if (!ReferenceEquals(engine, _engine) || key != _key) return;
        _asking = false;
        if (latest is not null) HistoryLines.Merge(Lines, latest);
        Message.Text = Lines.Count > 0 ? ""
            : latest is null ? "The history can't be read right now."
            : $"Nothing yet. What {_name} does on its desktop shows up here.";
    }

    // Screen readers would otherwise read out the record itself.
    void OnContainer(ListViewBase sender, ContainerContentChangingEventArgs e)
    {
        if (e.Item is HistoryEntry entry)
            AutomationProperties.SetName(e.ItemContainer, $"{Time(entry.At)}, {Who(entry.ByUser)}{What(entry.Text, entry.ByUser)}{(entry.Failed ? ", didn't work" : "")}");
    }

    public static string Time(DateTimeOffset at) => at.ToLocalTime().ToString(TimePattern, CultureInfo.CurrentCulture);
    public static string Who(bool byUser) => byUser ? "You " : "";
    public static string What(string text, bool byUser) => byUser ? HistoryLines.AfterYou(text) : text;
}
