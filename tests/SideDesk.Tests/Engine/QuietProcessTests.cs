using SideDesk.Engine;

public sealed class QuietProcessTests
{
    const long MB = 1 << 20;
    readonly QuietProcess _program = new();
    TimeSpan _cpu = TimeSpan.FromSeconds(5);

    bool Look(double worked, long memory) => _program.Look(_cpu += TimeSpan.FromSeconds(worked), memory * MB);

    [Fact] public void Gives_back_after_three_quiet_looks() =>
        Assert.Equal([false, false, false, true], new[] { Look(0, 200), Look(0.1, 200), Look(0.1, 200), Look(0.1, 200) });

    [Fact] public void Work_starts_the_wait_again()
    {
        Look(0, 200); Look(0.1, 200); Look(0.1, 200);
        Assert.Equal([false, false, false, true], new[] { Look(2, 200), Look(0, 200), Look(0, 200), Look(0, 200) });
    }

    [Fact] public void A_small_program_is_left_alone() => Assert.DoesNotContain(true, Enumerable.Range(0, 10).Select(_ => Look(0, 20)));

    [Fact] public void Gives_back_again_only_after_growing()
    {
        for (var i = 0; i < 4; i++) Look(0, 200);
        _program.GaveBack(15 * MB);
        Assert.False(Look(0, 40));
        Assert.True(Look(0, 60));
    }
}
