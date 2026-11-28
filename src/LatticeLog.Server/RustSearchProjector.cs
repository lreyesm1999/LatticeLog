using System.Runtime.InteropServices;
using LatticeLog.Storage.Codecs;
using LatticeLog.Storage.Format;

namespace LatticeLog.Server;

/// <summary>Loads the explicitly configured, versioned Rust search projection ABI.</summary>
internal sealed unsafe class RustSearchProjector : IRecordProjector, IDisposable
{
    private readonly LibraryHandle _library;
    private readonly delegate* unmanaged[Cdecl]<byte*, nuint, byte*, nuint, uint, uint, uint, Selection*, ProjectedRecord*, int> _project;

    public RustSearchProjector(string path)
    {
        _library = new LibraryHandle(NativeLibrary.Load(Path.GetFullPath(path)));
        try
        {
            _project = (delegate* unmanaged[Cdecl]<byte*, nuint, byte*, nuint, uint, uint, uint, Selection*, ProjectedRecord*, int>)
                NativeLibrary.GetExport(_library.DangerousGetHandle(), "llog_project_block_v1");
        }
        catch
        {
            _library.Dispose();
            throw;
        }
    }

    public int Select(CodecId codec, ReadOnlySpan<byte> payload, int recordCount, ReadOnlySpan<byte> schemas, int contexts,
        RecordProjection filter, Span<ProjectedRecord> output)
    {
        var selection = new Selection
        {
            Since = filter.Since,
            Until = filter.Until,
            Cursor = filter.Cursor.GetValueOrDefault(),
            Flags = (filter.Descending ? 1u : 0u) | (filter.Cursor.HasValue ? 2u : 0u),
            MinLevel = filter.MinSeverity,
            MaxLevel = filter.MaxSeverity,
            Capacity = (uint)output.Length,
        };
        var retained = false;
        try
        {
            _library.DangerousAddRef(ref retained);
            fixed (byte* bytes = payload, kinds = schemas)
            fixed (ProjectedRecord* rows = output)
                return _project(bytes, (nuint)payload.Length, kinds, (nuint)schemas.Length,
                    (uint)contexts, (uint)codec, (uint)recordCount, &selection, rows);
        }
        finally { if (retained) _library.DangerousRelease(); }
    }

    public void Dispose() => _library.Dispose();

    [StructLayout(LayoutKind.Sequential)]
    private struct Selection
    {
        public long Since;
        public long Until;
        public ulong Cursor;
        public uint Flags;
        public uint MinLevel;
        public uint MaxLevel;
        public uint Capacity;
    }

    private sealed class LibraryHandle : SafeHandle
    {
        public LibraryHandle(IntPtr pointer) : base(IntPtr.Zero, ownsHandle: true) => SetHandle(pointer);
        public override bool IsInvalid => handle == IntPtr.Zero;
        protected override bool ReleaseHandle() { NativeLibrary.Free(handle); return true; }
    }
}
