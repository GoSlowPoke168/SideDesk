using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using SideDesk.Core;
using SideDesk.Core.Updates;
using SideDesk.Engine;
using SideDesk.Manage;

namespace SideDesk;

public sealed partial class MainWindow
{
    Updates _updates = null!;
    Action<string>? _startSetup;
    bool _replaceable;

    /// <param name="startSetup">Starts the installer and closes SideDesk; null in the demo.</param>
    /// <param name="replaceable">Whether the installer put this copy here, so that it can also replace it.</param>
    /// <param name="news">Whether this version is new to the user.</param>
    internal void UseUpdates(Updates updates, Action<string>? startSetup, bool replaceable, bool news)
    {
        (_updates, _startSetup, _replaceable) = (updates, startSetup, replaceable);
        CheckUpdates.IsChecked = updates.Enabled;
        updates.Changed += ShowUpdate;
        ShowUpdate();
        if (updates.Problem is { } problem) Tell(InfoBarSeverity.Warning, problem);
        if (!news) return;
        if (Root.IsLoaded) _ = ShowNewsAsync();
        else Root.Loaded += (_, _) => _ = ShowNewsAsync();
    }

    internal void OpenSettings() => SettingsButton.Flyout.ShowAt(SettingsButton);

    void ShowUpdate()
    {
        var found = _updates.Found;
        UpdateButton.Visibility = found is null ? Visibility.Collapsed : Visibility.Visible;
        if (found is not null) ToolTipService.SetToolTip(UpdateButton, $"SideDesk {found.Version} is available");
        CheckNow.Content = found is null ? "Check now" : "See the update";
        CheckNow.IsEnabled = !_updates.Checking;
        UpdateNote.Text = _updates.Checking ? "Asking GitHub\u2026"
            : found is not null ? $"SideDesk {found.Version} is available. You have {_updates.Own}."
            : _updates.Problem ?? (_updates.CheckedAt is { } at ? $"SideDesk {_updates.Own} is the newest version. Checked {When(at.ToLocalTime())}." : $"You have SideDesk {_updates.Own}.");

        static string When(DateTimeOffset at) => at.Date == DateTime.Today ? $"today at {at:t}" : at.Date == DateTime.Today.AddDays(-1) ? $"yesterday at {at:t}" : $"on {at:d}";
    }

    void OnCheckUpdates(object sender, RoutedEventArgs e) => _updates.Enabled = CheckUpdates.IsChecked == true;

    void OnCheckNow(object sender, RoutedEventArgs e)
    {
        if (_updates.Found is null) { _ = _updates.CheckAsync(); return; }
        SettingsButton.Flyout.Hide();
        _ = OfferUpdateAsync();
    }

    void OnNews(object sender, RoutedEventArgs e) { SettingsButton.Flyout.Hide(); _ = ShowNewsAsync(); }

    void OnUpdate(object sender, RoutedEventArgs e) => _ = OfferUpdateAsync();

    internal Task ShowNewsAsync() => OverPictureAsync(async () =>
    {
        await UpdateDialog.ShowNewsAsync(Root.XamlRoot, _updates);
        _updates.Saw();
    });

    internal Task OfferUpdateAsync() => _updates.Found is null ? Task.CompletedTask : OverPictureAsync(async () =>
    {
        List<string> on = [.. On.Select(s => s.Title)];
        var closes = on.Count == 0 ? null : $"Updating turns off {string.Join(" and ", on)} and closes every app open there. Work that isn't saved is lost.";
        await UpdateDialog.OfferAsync(Root.XamlRoot, _updates, closes, _replaceable ? InstallAsync : null);
    });

    IEnumerable<DeskSystem> On => _work.Snapshot.Systems.Where(s => s.State is not (DesktopState.Off or DesktopState.SettingDisabled));

    async Task InstallAsync(string setup)
    {
        if (_startSetup is null) throw new InvalidOperationException("This is the demo, so nothing is installed.");
        if (_held is not null) Release();
        _work.Select(null);
        foreach (var system in On.ToList()) await Quietly(_work.Engine.TurnOffAsync(system.Id));
        if (await Task.Run(() => new EngineLink().IsAnyOn())) throw new InvalidOperationException("The desktops didn't turn off, so nothing was installed. Close the apps that are open there, then try again.");
        _updates.Installing();
        _startSetup(setup);
    }
}
