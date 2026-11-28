using System.Runtime.InteropServices;
using System.Text;
using LatticeLog.Storage.Json;

namespace LatticeLog.Storage;

/// <summary>
/// A record sink that writes through the native (Rust) store writer: the versioned C ABI <c>llog_writer_*_v1</c> of
/// <c>llog_scan.dll</c> / <c>libllog_scan.so</c> / <c>libllog_scan.dylib</c> built with the <c>server-pilot</c>
/// feature (tools/llog-scan-rust). Opt-in: load a trusted library built for this OS and architecture. Each batch
/// crosses the boundary as latticelog.jsonl text, so every record field, context and schema is kept; the native store
/// assigns the sequence numbers. The store files are the same v0 segments the managed reader opens.
/// </summary>
public sealed unsafe class NativeStoreSink : IRecordSink
{
    private const int ErrorCapacity = 1024;
    private readonly LibraryHandle _library;
    private readonly delegate* unmanaged[Cdecl]<byte*, nuint, byte*, nuint, IntPtr> _open;
    private readonly delegate* unmanaged[Cdecl]<IntPtr, byte*, nuint, int, ulong*, byte*, nuint, long> _append;
    private readonly delegate* unmanaged[Cdecl]<IntPtr, byte*, nuint, int> _sync;
    private readonly delegate* unmanaged[Cdecl]<IntPtr, ulong> _lastSequence;
    private readonly delegate* unmanaged[Cdecl]<IntPtr, byte*, nuint, int> _close;
    private readonly object _gate = new();
    private readonly MemoryStream _buffer = new();
    private IntPtr _writer;
    private ulong _last;
    private ulong _durable;

    private NativeStoreSink(string libraryPath)
    {
        _library = new LibraryHandle(NativeLibrary.Load(Path.GetFullPath(libraryPath)));
        try
        {
            var h = _library.DangerousGetHandle();
            _open = (delegate* unmanaged[Cdecl]<byte*, nuint, byte*, nuint, IntPtr>)NativeLibrary.GetExport(h, "llog_writer_open_v1");
            _append = (delegate* unmanaged[Cdecl]<IntPtr, byte*, nuint, int, ulong*, byte*, nuint, long>)NativeLibrary.GetExport(h, "llog_writer_append_v1");
            _sync = (delegate* unmanaged[Cdecl]<IntPtr, byte*, nuint, int>)NativeLibrary.GetExport(h, "llog_writer_sync_v1");
            _lastSequence = (delegate* unmanaged[Cdecl]<IntPtr, ulong>)NativeLibrary.GetExport(h, "llog_writer_last_sequence_v1");
            _close = (delegate* unmanaged[Cdecl]<IntPtr, byte*, nuint, int>)NativeLibrary.GetExport(h, "llog_writer_close_v1");
        }
        catch
        {
            _library.Dispose();
            throw;
        }
    }

    /// <summary>Opens (creating when needed) the store in <paramref name="directory"/> with the native writer in <paramref name="libraryPath"/>.</summary>
    public static NativeStoreSink Open(string directory, string libraryPath)
    {
        var sink = new NativeStoreSink(libraryPath);
        try
        {
            var path = Encoding.UTF8.GetBytes(Path.GetFullPath(directory));
            var error = stackalloc byte[ErrorCapacity];
            fixed (byte* p = path)
                sink._writer = sink._open(p, (nuint)path.Length, error, ErrorCapacity);
            if (sink._writer == IntPtr.Zero) throw new IOException("native writer: " + Message(error));
            sink._last = sink._durable = sink._lastSequence(sink._writer);
            return sink;
        }
        catch
        {
            sink._library.Dispose();
            throw;
        }
    }

    public ulong LastSequence => Volatile.Read(ref _last);

    /// <summary>Records are encoded during <see cref="WriteBatch"/>; none is kept afterwards.</summary>
    public bool RetainsRecords => false;

    public ulong DurableSequence => Volatile.Read(ref _durable);

    public long WriteBatch(IReadOnlyList<LogRecord> batch)
    {
        if (batch.Count == 0) return 0;
        lock (_gate)
        {
            ObjectDisposedException.ThrowIf(_writer == IntPtr.Zero, this);
            _buffer.SetLength(0);
            using (var w = new JsonlExchangeWriter(_buffer, storeId: null, leaveOpen: true))
                foreach (var r in batch) w.Write(r);
            var data = _buffer.GetBuffer();
            var length = (int)_buffer.Length;
            var error = stackalloc byte[ErrorCapacity];
            ulong last = 0;
            long written;
            fixed (byte* p = data)
                written = _append(_writer, p, (nuint)length, 0, &last, error, ErrorCapacity);
            if (written < 0) throw new IOException("native writer: " + Message(error));
            Volatile.Write(ref _last, last);
            return length;
        }
    }

    public AckLevel Flush(AckLevel level)
    {
        if (level < AckLevel.FsyncConfirmed) return AckLevel.WrittenToOs; // appended blocks are in the OS already
        lock (_gate)
        {
            ObjectDisposedException.ThrowIf(_writer == IntPtr.Zero, this);
            var error = stackalloc byte[ErrorCapacity];
            if (_sync(_writer, error, ErrorCapacity) != 0) throw new IOException("native writer: " + Message(error));
            Volatile.Write(ref _durable, _last);
            return AckLevel.FsyncConfirmed;
        }
    }

    public void Dispose()
    {
        lock (_gate)
        {
            if (_writer == IntPtr.Zero) return;
            var error = stackalloc byte[ErrorCapacity];
            var code = _close(_writer, error, ErrorCapacity);
            _writer = IntPtr.Zero;
            _library.Dispose();
            if (code != 0) throw new IOException("native writer: " + Message(error));
        }
    }

    private static string Message(byte* error)
    {
        var length = 0;
        while (length < ErrorCapacity && error[length] != 0) length++;
        return Encoding.UTF8.GetString(error, length);
    }

    private sealed class LibraryHandle : SafeHandle
    {
        public LibraryHandle(IntPtr pointer) : base(IntPtr.Zero, ownsHandle: true) => SetHandle(pointer);
        public override bool IsInvalid => handle == IntPtr.Zero;
        protected override bool ReleaseHandle() { NativeLibrary.Free(handle); return true; }
    }
}
