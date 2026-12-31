using System.Buffers;
using System.Buffers.Binary;
using System.Collections.Concurrent;
using System.Net.Sockets;
using Google.Protobuf;
using Wireloom.Ipc.V1;

namespace WireLoom.Avalonia.Ipc;

/// <summary>
/// Cross-platform AF_UNIX length-prefixed Protobuf IPC client talking strictly to local wireloomd.
/// Framing: [4-byte u32 LE length][serialized wireloom.ipc.v1.IpcEnvelope], max 4 MiB.
/// </summary>
public sealed class WireLoomIpcClient : IAsyncDisposable
{
    public const uint ProtocolMajor = 1;
    public const uint ProtocolMinor = 0;
    public const int MaxFrameBytes = 4 * 1024 * 1024;

    private readonly Socket _socket;
    private readonly SemaphoreSlim _writeLock = new(1, 1);
    private readonly ConcurrentDictionary<ulong, TaskCompletionSource<IpcEnvelope>> _pending = new();
    private readonly CancellationTokenSource _cts = new();
    private readonly Task _readLoopTask;
    private long _nextCorrelationId = 1;

    private WireLoomIpcClient(Socket socket, HelloAck helloAck)
    {
        _socket = socket;
        HelloAck = helloAck;
        _readLoopTask = Task.Run(ReadLoopAsync);
    }

    public HelloAck HelloAck { get; }

    public event Action<Event>? EventReceived;

    public event Action<string>? Disconnected;

    public static string GetDefaultSocketPath()
    {
        string? envOverride = Environment.GetEnvironmentVariable("WIRELOOM_SOCKET");
        if (!string.IsNullOrWhiteSpace(envOverride))
        {
            return envOverride;
        }

        if (OperatingSystem.IsWindows())
        {
            string localAppData = Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);
            return Path.Combine(localAppData, "wireloom", "ipc.sock");
        }

        string? xdgRuntime = Environment.GetEnvironmentVariable("XDG_RUNTIME_DIR");
        if (!string.IsNullOrWhiteSpace(xdgRuntime))
        {
            return Path.Combine(xdgRuntime, "wireloom", "ipc.sock");
        }

        return "/tmp/wireloom/ipc.sock";
    }

    public static async Task<WireLoomIpcClient> ConnectAsync(string socketPath, string clientVersion, CancellationToken ct = default)
    {
        if (string.IsNullOrWhiteSpace(socketPath))
        {
            throw new ArgumentException("Socket path cannot be empty.", nameof(socketPath));
        }

        Socket socket = new(AddressFamily.Unix, SocketType.Stream, ProtocolType.Unspecified);
        try
        {
            await socket.ConnectAsync(new UnixDomainSocketEndPoint(socketPath), ct).ConfigureAwait(false);

            IpcEnvelope hello = new()
            {
                CorrelationId = 1,
                Hello = new Hello
                {
                    ProtocolMajor = ProtocolMajor,
                    ProtocolMinor = ProtocolMinor,
                    ClientKind = "avalonia",
                    ClientVersion = clientVersion,
                    Subscriptions = { "all" }
                }
            };
            await WriteEnvelopeRawAsync(socket, hello, ct).ConfigureAwait(false);

            IpcEnvelope? ackEnv = await ReadEnvelopeRawAsync(socket, ct).ConfigureAwait(false);
            if (ackEnv is null || ackEnv.BodyCase != IpcEnvelope.BodyOneofCase.HelloAck)
            {
                throw new InvalidOperationException("Daemon closed connection or returned unexpected handshake frame.");
            }

            if (!ackEnv.HelloAck.Accepted)
            {
                throw new InvalidOperationException($"Daemon rejected handshake: {ackEnv.HelloAck.RejectReason}");
            }

            return new WireLoomIpcClient(socket, ackEnv.HelloAck);
        }
        catch
        {
            socket.Dispose();
            throw;
        }
    }

    public async Task<Response> RequestAsync(Request request, CancellationToken ct = default)
    {
        ArgumentNullException.ThrowIfNull(request);

        ulong corrId = (ulong)Interlocked.Increment(ref _nextCorrelationId);
        TaskCompletionSource<IpcEnvelope> tcs = new(TaskCreationOptions.RunContinuationsAsynchronously);
        _pending[corrId] = tcs;

        try
        {
            IpcEnvelope env = new()
            {
                CorrelationId = corrId,
                Request = request
            };

            await _writeLock.WaitAsync(ct).ConfigureAwait(false);
            try
            {
                await WriteEnvelopeRawAsync(_socket, env, ct).ConfigureAwait(false);
            }
            finally
            {
                _writeLock.Release();
            }

            using CancellationTokenSource timeoutCts = CancellationTokenSource.CreateLinkedTokenSource(ct);
            timeoutCts.CancelAfter(TimeSpan.FromSeconds(10));
            IpcEnvelope reply = await tcs.Task.WaitAsync(timeoutCts.Token).ConfigureAwait(false);
            if (reply.BodyCase != IpcEnvelope.BodyOneofCase.Response)
            {
                throw new InvalidOperationException($"Unexpected IPC body {reply.BodyCase} for correlation {corrId}.");
            }
            return reply.Response;
        }
        finally
        {
            _pending.TryRemove(corrId, out _);
        }
    }

    private async Task ReadLoopAsync()
    {
        string reason = "IPC stream closed";
        try
        {
            while (!_cts.IsCancellationRequested)
            {
                IpcEnvelope? env = await ReadEnvelopeRawAsync(_socket, _cts.Token).ConfigureAwait(false);
                if (env is null)
                {
                    break;
                }

                if (env.CorrelationId == 0 && env.BodyCase == IpcEnvelope.BodyOneofCase.Event)
                {
                    try
                    {
                        EventReceived?.Invoke(env.Event);
                    }
                    catch (Exception evEx)
                    {
                        CrashLogger.LogException("WireLoomIpcClient.EventReceived", evEx);
                    }
                    continue;
                }

                if (_pending.TryRemove(env.CorrelationId, out TaskCompletionSource<IpcEnvelope>? waiter))
                {
                    waiter.TrySetResult(env);
                }
            }
        }
        catch (OperationCanceledException)
        {
            reason = "Client disposed";
        }
        catch (Exception ex)
        {
            reason = ex.Message;
        }
        finally
        {
            foreach (KeyValuePair<ulong, TaskCompletionSource<IpcEnvelope>> kv in _pending)
            {
                kv.Value.TrySetException(new IOException($"IPC disconnected: {reason}"));
            }
            _pending.Clear();
            Disconnected?.Invoke(reason);
        }
    }

    private static async Task WriteEnvelopeRawAsync(Socket socket, IpcEnvelope env, CancellationToken ct)
    {
        int size = env.CalculateSize();
        if (size <= 0 || size > MaxFrameBytes)
        {
            throw new InvalidOperationException($"Invalid IPC frame size: {size}");
        }

        byte[] rented = ArrayPool<byte>.Shared.Rent(4 + size);
        try
        {
            BinaryPrimitives.WriteUInt32LittleEndian(rented.AsSpan().Slice(0, 4), (uint)size);
            env.WriteTo(rented.AsSpan().Slice(4, size));

            int total = 4 + size;
            int sent = 0;
            while (sent < total)
            {
                int n = await socket.SendAsync(rented.AsMemory().Slice(sent, total - sent), SocketFlags.None, ct).ConfigureAwait(false);
                if (n <= 0)
                {
                    throw new IOException("AF_UNIX socket closed while writing frame.");
                }
                sent += n;
            }
        }
        finally
        {
            ArrayPool<byte>.Shared.Return(rented);
        }
    }

    private static async Task<IpcEnvelope?> ReadEnvelopeRawAsync(Socket socket, CancellationToken ct)
    {
        byte[] hdr = new byte[4];
        if (!await ReadExactAsync(socket, hdr.AsMemory().Slice(0, 4), ct).ConfigureAwait(false))
        {
            return null;
        }

        uint len = BinaryPrimitives.ReadUInt32LittleEndian(hdr.AsSpan().Slice(0, 4));
        if (len == 0 || len > MaxFrameBytes)
        {
            throw new InvalidDataException($"Invalid incoming IPC frame length: {len}");
        }

        byte[] rented = ArrayPool<byte>.Shared.Rent((int)len);
        try
        {
            if (!await ReadExactAsync(socket, rented.AsMemory().Slice(0, (int)len), ct).ConfigureAwait(false))
            {
                return null;
            }

            return IpcEnvelope.Parser.ParseFrom(rented.AsSpan().Slice(0, (int)len));
        }
        finally
        {
            ArrayPool<byte>.Shared.Return(rented);
        }
    }

    private static async Task<bool> ReadExactAsync(Socket socket, Memory<byte> buffer, CancellationToken ct)
    {
        int offset = 0;
        while (offset < buffer.Length)
        {
            int n = await socket.ReceiveAsync(buffer.Slice(offset, buffer.Length - offset), SocketFlags.None, ct).ConfigureAwait(false);
            if (n == 0)
            {
                return false;
            }
            offset += n;
        }
        return true;
    }

    public async ValueTask DisposeAsync()
    {
        await _cts.CancelAsync().ConfigureAwait(false);
        try { _socket.Shutdown(SocketShutdown.Both); } catch { /* ignore */ }
        _socket.Dispose();
        try { await _readLoopTask.ConfigureAwait(false); } catch { /* ignore */ }
        _writeLock.Dispose();
        _cts.Dispose();
    }
}
