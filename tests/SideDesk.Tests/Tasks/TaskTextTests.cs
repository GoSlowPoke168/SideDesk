using System.Collections.ObjectModel;
using SideDesk.Core;

namespace SideDesk.Tests.Tasks;

public class TaskTextTests
{
    static readonly string Home = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);

    [Theory]
    [InlineData(@"Documents\app", @"~\Documents\app")]
    [InlineData(@"  ""C:\my code\app""  ", @"C:\my code\app")]
    [InlineData(@"C:\code\app\", @"C:\code\app")]
    [InlineData(@"C:\", @"C:\")]
    [InlineData(@"%USERPROFILE%\app", @"~\app")]
    [InlineData("", null)]
    [InlineData("   ", null)]
    public void Typed_folder_becomes_a_full_path(string typed, string? expected) =>
        Assert.Equal(expected?.Replace("~", Home), ProjectFolder.Resolve(typed));

    [Fact]
    public void Folders_in_the_users_own_folder_are_shown_short()
    {
        Assert.Equal(@"Documents\app", ProjectFolder.Shorten(Path.Combine(Home, @"Documents\app")));
        Assert.Equal(@"D:\app", ProjectFolder.Shorten(@"D:\app"));
        Assert.Equal(Home, ProjectFolder.Shorten(Home));
        Assert.Equal(Home + @"2\app", ProjectFolder.Shorten(Home + @"2\app"));
    }

    static HistoryEntry Line(long id, string text = "Clicked", bool byUser = false) => new(id, DateTimeOffset.UnixEpoch, text, byUser, false);

    [Fact]
    public void New_history_goes_on_top_and_old_lines_stay()
    {
        ObservableCollection<HistoryEntry> shown = [Line(2), Line(1)];
        var actions = new List<string>();
        shown.CollectionChanged += (_, e) => actions.Add($"{e.Action} {e.NewStartingIndex}");
        HistoryLines.Merge(shown, [Line(2), Line(4), Line(3)]);
        Assert.Equal([4, 3, 2, 1], shown.Select(l => l.Id));
        Assert.Equal(["Add 0", "Add 0"], actions);
    }

    [Fact]
    public void A_line_that_changed_is_replaced_in_place()
    {
        ObservableCollection<HistoryEntry> shown = [Line(2), Line(1)];
        HistoryLines.Merge(shown, [Line(2) with { Failed = true }, Line(1)]);
        Assert.Equal([Line(2) with { Failed = true }, Line(1)], shown);
    }

    [Fact]
    public void Numbering_that_starts_again_clears_the_old_lines()
    {
        ObservableCollection<HistoryEntry> shown = [Line(9), Line(8)];
        HistoryLines.Merge(shown, [Line(1, "Opened calc")]);
        Assert.Equal([Line(1, "Opened calc")], shown);
    }

    [Theory]
    [InlineData("Typed 5 characters", "typed 5 characters")]
    [InlineData("You took over", "took over")]
    public void Your_own_lines_read_after_the_word_You(string text, string expected) =>
        Assert.Equal(expected, HistoryLines.AfterYou(text));
}
