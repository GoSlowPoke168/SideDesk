using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;
using Microsoft.UI.Xaml.Shapes;
using SideDesk.Core.Updates;

namespace SideDesk.Manage;

/// <summary>What a version brings: after an update to read, and before one with the button that installs it.</summary>
sealed class UpdateDialog
{
    const double Wide = 440;

    readonly Updates _updates;
    readonly ContentDialog _dialog;
    readonly StackPanel _foot = new() { Spacing = 8, Visibility = Visibility.Collapsed };
    readonly TextBlock _word = new() { TextWrapping = TextWrapping.Wrap };
    readonly ProgressBar _bar = new() { Maximum = 1, Visibility = Visibility.Collapsed };
    CancellationTokenSource? _download;
    bool _installing;

    UpdateDialog(XamlRoot root, Updates updates, string title, string notes, string page)
    {
        _updates = updates;
        _foot.Children.Add(_word);
        _foot.Children.Add(_bar);
        var link = new HyperlinkButton { Content = "Full notes on GitHub", NavigateUri = new(page), Padding = new(0), BorderThickness = new(0), Margin = new(0, 4, 0, 0) };
        _dialog = new ContentDialog
        {
            XamlRoot = root,
            RequestedTheme = ((FrameworkElement)root.Content).ActualTheme,
            Title = title,
            Content = new StackPanel { Width = Wide, Spacing = 12, Children = { Notes(notes), link, _foot } },
            CloseButtonText = "Close",
            DefaultButton = ContentDialogButton.Close,
        };
        _dialog.MatchApp();
    }

    public static async Task ShowNewsAsync(XamlRoot root, Updates updates) =>
        await new UpdateDialog(root, updates, $"What's new in SideDesk {updates.Own}", await updates.OwnNotesAsync(), updates.Page)._dialog.ShowAsync();

    /// <param name="closes">What installing closes; null when nothing is on.</param>
    /// <param name="install">Gets the installer's path; does not come back when it works. Null when this copy can only be replaced by hand.</param>
    public static async Task OfferAsync(XamlRoot root, Updates updates, string? closes, Func<string, Task>? install)
    {
        var release = updates.Found!;
        var it = new UpdateDialog(root, updates, $"SideDesk {release.Version} is available", release.Notes, release.Page);
        it._dialog.CloseButtonText = "Later";
        it._dialog.DefaultButton = ContentDialogButton.Primary;
        if (closes is not null) it.Say(closes);
        if (install is null || !release.CanInstall)
        {
            it._dialog.PrimaryButtonText = "Get it on GitHub";
            it._dialog.PrimaryButtonClick += (_, _) => _ = Windows.System.Launcher.LaunchUriAsync(new(release.Page));
        }
        else
        {
            it._dialog.PrimaryButtonText = "Update now";
            it._dialog.PrimaryButtonClick += async (_, e) => { e.Cancel = true; await it.InstallAsync(install); };
            it._dialog.Closing += (_, e) => { e.Cancel = it._installing; it._download?.Cancel(); };
        }
        await it._dialog.ShowAsync();
    }

    async Task InstallAsync(Func<string, Task> install)
    {
        _dialog.IsPrimaryButtonEnabled = false;
        _dialog.CloseButtonText = "Cancel";
        _bar.Visibility = Visibility.Visible;
        Say("Downloading");
        using var download = _download = new();
        try
        {
            var file = await _updates.DownloadAsync(new Progress<double>(part => { if (_installing) return; _bar.Value = part; Say($"Downloading, {part:P0}"); }), download.Token);
            _installing = true;
            _bar.IsIndeterminate = true;
            Say("Installing. SideDesk closes and opens again.");
            await install(file);
        }
        catch (OperationCanceledException) { }
        catch (Exception e)
        {
            _installing = false;
            _bar.Visibility = Visibility.Collapsed;
            _bar.IsIndeterminate = false;
            Say(e is InvalidOperationException ? e.Message : "The update couldn't be installed: " + e.Message);
            _dialog.PrimaryButtonText = "Try again";
            _dialog.CloseButtonText = "Close";
            _dialog.IsPrimaryButtonEnabled = true;
        }
        finally { _download = null; }
    }

    void Say(string text) { _word.Text = text; _foot.Visibility = Visibility.Visible; }

    static UIElement Notes(string markdown)
    {
        var lines = ReleaseNotes.Read(markdown);
        if (lines.Count == 0) lines = [new(NoteKind.Text, "See on GitHub what changed in this version.")];
        // Room at the right for the scroll bar.
        var list = new StackPanel { Spacing = 6, Padding = new(0, 0, 16, 0) };
        foreach (var line in lines) list.Children.Add(line.Kind switch
        {
            NoteKind.Heading => new TextBlock { Text = line.Text, Style = Look("BodyStrongTextBlockStyle"), Margin = new(0, list.Children.Count > 0 ? 10 : 0, 0, 0) },
            NoteKind.Item => Item(line.Text),
            _ => new TextBlock { Text = line.Text, Style = Look("SecondaryBody"), TextWrapping = TextWrapping.Wrap },
        });
        return new ScrollViewer { Content = list, MaxHeight = 320, HorizontalScrollMode = ScrollMode.Disabled, VerticalScrollBarVisibility = ScrollBarVisibility.Auto };
    }

    static Grid Item(string text)
    {
        var words = new TextBlock { Text = text, TextWrapping = TextWrapping.Wrap };
        var row = new Grid { ColumnSpacing = 10, Children = { new Ellipse { Style = Look("DotAccent"), Width = 5, Height = 5, VerticalAlignment = VerticalAlignment.Top, Margin = new(2, 8, 0, 0) }, words } };
        row.ColumnDefinitions.Add(new() { Width = GridLength.Auto });
        row.ColumnDefinitions.Add(new());
        Grid.SetColumn(words, 1);
        return row;
    }

    static Style Look(string name) => (Style)Application.Current.Resources[name];
}
