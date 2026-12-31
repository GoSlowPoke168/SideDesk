namespace SideDesk.Engine;

/// <summary>Decides, from one look a minute, when a program has been quiet long enough to give back the memory it isn't using.</summary>
public sealed class QuietProcess
{
    public const int Looks = 3;
    /// <summary>A program that uses more of the processor than this between two looks is working.</summary>
    public static readonly TimeSpan Busy = TimeSpan.FromSeconds(0.6);
    const long Worthwhile = 30L << 20;

    TimeSpan? _cpu;
    int _quiet;
    long _kept;

    public bool Look(TimeSpan cpu, long memory)
    {
        _quiet = cpu - _cpu < Busy ? _quiet + 1 : 0;
        _cpu = cpu;
        return _quiet >= Looks && memory - _kept > Worthwhile;
    }

    public void GaveBack(long memory) => _kept = memory;
}
