using System.Runtime.InteropServices;
using LatticeLog.Storage.Format;

namespace LatticeLog.Storage.Codecs;

/// <summary>Exact time/severity and sequence constraints accepted by a projected block reader.</summary>
public readonly record struct RecordProjection(long Since, long Until, uint MinSeverity, uint MaxSeverity,
    ulong? Cursor = null, bool Descending = false);

/// <summary>Row restart state and locations inside the original block. Layout matches the version-one projector ABI.</summary>
[StructLayout(LayoutKind.Sequential)]
public struct ProjectedRecord
{
    public ulong PreviousSequence;
    public long PreviousTimestamp;
    public ulong Sequence;
    public long Timestamp;
    public uint Offset;
    public uint ContextOffset;
    public uint ContextPresence;
    public uint TraceOffset;
    public uint ContextReference;
}

/// <summary>Selects records without constructing their values. Returns the total number of matches or -1 to fall back.</summary>
public interface IRecordProjector
{
    /// <summary>
    /// Write up to <c>output.Length</c> locations in their original block order, keeping the last matches for descending queries.
    /// The schema catalog is a series of little-endian UInt16 lengths followed by field-kind bytes.
    /// </summary>
    int Select(CodecId codec, ReadOnlySpan<byte> payload, int recordCount, ReadOnlySpan<byte> schemas, int contexts,
        RecordProjection filter, Span<ProjectedRecord> output);
}
