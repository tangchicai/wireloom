using System.IO.MemoryMappedFiles;
using System.Runtime.InteropServices;
using System.Text;

namespace WireLoom.Avalonia.Forza;

// Exact binary layout matching `core/crates/core-forza/src/shm.rs` & `parser.rs`.
public static class ForzaShmConstants
{
    public const uint Version = 1;
    public const int MaxDrivers = 16;
    public const int TrackPoints = 2048;
    public const int TracePoints = 600;
    public const int GTrailPoints = 64;
    public const int HeaderSize = 128;
    public const int TelemetrySize = 384;
    public const int DriverSlotSize = 1072;

    public const uint ActiveStreaming = 1u << 0;
    public const uint ActiveDemo = 1u << 1;
    public const uint ActiveDemoDual = 1u << 2;
    public const uint ActiveDualPk = 1u << 3;
    public const uint FlagRaceOn = 1u << 0;

    public const int OffsetDrivers = HeaderSize;
    public const int OffsetTrackA = OffsetDrivers + MaxDrivers * DriverSlotSize;
    public const int TrackRingBytes = 32 + TrackPoints * 12;
    public const int OffsetTrackB = OffsetTrackA + TrackRingBytes;
    public const int OffsetTrace = OffsetTrackB + TrackRingBytes;
    public const int TraceRingBytes = 32 + TracePoints * 16;
    public const int OffsetGTrail = OffsetTrace + TraceRingBytes;
    public const int GTrailRingBytes = 16 + GTrailPoints * 8;
    public const int TotalBytes = OffsetGTrail + GTrailRingBytes;
}

public readonly record struct ForzaTrackPoint(float X, float Z, float SpeedKph);
public readonly record struct ForzaTracePoint(float TSec, float SpeedKph, float RpmNorm, float Throttle);
public readonly record struct ForzaGPoint(float GLat, float GLong);

public struct ForzaHeaderSnapshot
{
    public uint ActiveFlags;
    public uint DriverCount;
    public ulong Generation;
    public uint PrimaryIdx;
    public uint SecondaryIdx;
    public uint UdpHzX10;
    public bool UseImperial;

    public readonly bool IsStreaming => (ActiveFlags & ForzaShmConstants.ActiveStreaming) != 0;
    public readonly float UdpHz => UdpHzX10 / 10.0f;
}

public struct ForzaDriverSnapshot
{
    public bool Active;
    public float TopSpeedKph;
    public float PeakG;
    public float PeakDriftDeg;
    public uint GameId;
    public string Name;
    public string CarName;
    public float Rpm;
    public float MaxRpm;
    public float SpeedKph;
    public float SpeedMph;
    public float PowerHp;
    public float TorqueNm;
    public float BoostBar;
    public float Fuel;
    public float GLat;
    public float GLong;
    public float PitchDeg;
    public float RollDeg;
    public float PosX;
    public float PosZ;
    public float Throttle;
    public float Brake;
    public float Clutch;
    public float Handbrake;
    public float Steer;
    public float TireTempC0, TireTempC1, TireTempC2, TireTempC3;
    public float TireSlip0, TireSlip1, TireSlip2, TireSlip3;
    public float TireSusp0, TireSusp1, TireSusp2, TireSusp3;
    public uint Flags;
    public uint GearRaw;
    public int CarPi;
    public int CarOrdinal;

    public readonly bool IsRaceOn => (Flags & ForzaShmConstants.FlagRaceOn) != 0;
    public readonly string GearText => !IsRaceOn || GearRaw == 11 ? "N" : GearRaw == 0 ? "R" : GearRaw <= 10 ? GearRaw.ToString() : "-";
}

public sealed unsafe class ForzaShmReader : IDisposable
{
    private MemoryMappedFile? _mmf;
    private MemoryMappedViewAccessor? _acc;
    private byte* _ptr;
    private string _path = string.Empty;

    public bool IsOpen => _ptr != null;

    public bool Open(string path)
    {
        if (string.IsNullOrWhiteSpace(path)) return false;
        if (_ptr != null && _path == path) return true;
        Close();
        if (!File.Exists(path)) return false;
        try
        {
            _mmf = MemoryMappedFile.CreateFromFile(path, FileMode.Open, null, 0, MemoryMappedFileAccess.Read);
            _acc = _mmf.CreateViewAccessor(0, ForzaShmConstants.TotalBytes, MemoryMappedFileAccess.Read);
            byte* p = null;
            _acc.SafeMemoryMappedViewHandle.AcquirePointer(ref p);
            if (p == null || p[0] != (byte)'W' || p[1] != (byte)'L' || p[2] != (byte)'F' || p[3] != (byte)'Z')
            {
                _acc.SafeMemoryMappedViewHandle.ReleasePointer();
                Close();
                return false;
            }
            uint ver = *(uint*)(p + 4);
            if (ver != ForzaShmConstants.Version)
            {
                _acc.SafeMemoryMappedViewHandle.ReleasePointer();
                Close();
                return false;
            }
            _ptr = p;
            _path = path;
            return true;
        }
        catch
        {
            Close();
            return false;
        }
    }

    public void Close()
    {
        if (_acc != null && _ptr != null)
        {
            _acc.SafeMemoryMappedViewHandle.ReleasePointer();
            _ptr = null;
        }
        _acc?.Dispose();
        _acc = null;
        _mmf?.Dispose();
        _mmf = null;
        _path = string.Empty;
    }

    public ulong CurrentGeneration()
    {
        if (_ptr == null) return 0;
        return Volatile.Read(ref *(ulong*)(_ptr + 16));
    }

    public ForzaHeaderSnapshot ReadHeader()
    {
        if (_ptr == null) return default;
        return new ForzaHeaderSnapshot
        {
            Generation = CurrentGeneration(),
            ActiveFlags = *(uint*)(_ptr + 8),
            DriverCount = *(uint*)(_ptr + 12),
            PrimaryIdx = *(uint*)(_ptr + 24),
            SecondaryIdx = *(uint*)(_ptr + 28),
            UdpHzX10 = *(uint*)(_ptr + 32),
            UseImperial = *(uint*)(_ptr + 108) != 0,
        };
    }

    public bool ReadDriver(int idx, out ForzaDriverSnapshot snap)
    {
        snap = default;
        if (_ptr == null || idx < 0 || idx >= ForzaShmConstants.MaxDrivers) return false;
        byte* slot = _ptr + ForzaShmConstants.OffsetDrivers + idx * ForzaShmConstants.DriverSlotSize;
        for (int attempt = 0; attempt < 8; attempt++)
        {
            ulong s1 = Volatile.Read(ref *(ulong*)slot);
            if (s1 == 0) return false;
            if ((s1 & 1) != 0) continue;

            uint active = *(uint*)(slot + 8);
            uint nameLen = Math.Min(*(uint*)(slot + 68), 64u);
            uint carLen = Math.Min(*(uint*)(slot + 72), 96u);
            uint gameId = *(uint*)(slot + 76);
            string name = nameLen > 0 ? Encoding.UTF8.GetString(slot + 144, (int)nameLen) : string.Empty;
            string car = carLen > 0 ? Encoding.UTF8.GetString(slot + 208, (int)carLen) : string.Empty;

            // `curr` telemetry frame sits at offset 688 within the 1072-byte slot.
            float* f = (float*)(slot + 688);
            byte* c = slot + 688;
            var res = new ForzaDriverSnapshot
            {
                Active = active != 0,
                TopSpeedKph = *(float*)(slot + 32),
                PeakG = *(float*)(slot + 36),
                PeakDriftDeg = *(float*)(slot + 40),
                GameId = gameId,
                Name = name,
                CarName = car,
                Rpm = f[0],
                MaxRpm = f[1],
                SpeedKph = f[4],
                SpeedMph = f[5],
                PowerHp = f[7],
                TorqueNm = f[8],
                BoostBar = f[10],
                Fuel = f[11],
                GLat = f[12],
                GLong = f[13],
                PitchDeg = f[18],
                RollDeg = f[19],
                PosX = f[21],
                PosZ = f[23],
                Throttle = f[24],
                Brake = f[25],
                Clutch = f[26],
                Handbrake = f[27],
                Steer = f[28],
                TireTempC0 = *(float*)(c + 132),
                TireTempC1 = *(float*)(c + 136),
                TireTempC2 = *(float*)(c + 140),
                TireTempC3 = *(float*)(c + 144),
                TireSlip0 = *(float*)(c + 148),
                TireSlip1 = *(float*)(c + 152),
                TireSlip2 = *(float*)(c + 156),
                TireSlip3 = *(float*)(c + 160),
                TireSusp0 = *(float*)(c + 196),
                TireSusp1 = *(float*)(c + 200),
                TireSusp2 = *(float*)(c + 204),
                TireSusp3 = *(float*)(c + 208),
                Flags = *(uint*)(c + 312),
                GearRaw = *(uint*)(c + 316),
                CarOrdinal = *(int*)(c + 320),
                CarPi = *(int*)(c + 328),
            };
            Thread.MemoryBarrier();
            ulong s2 = Volatile.Read(ref *(ulong*)slot);
            if (s1 == s2)
            {
                snap = res;
                return res.Active;
            }
        }
        return false;
    }

    public int ReadTrack(bool secondary, ForzaTrackPoint[] dst, out float minX, out float maxX, out float minZ, out float maxZ, out bool valid)
    {
        minX = maxX = minZ = maxZ = 0;
        valid = false;
        if (_ptr == null) return 0;
        int bOff = secondary ? ForzaShmConstants.OffsetTrackB : ForzaShmConstants.OffsetTrackA;
        byte* b = _ptr + bOff;
        int writeIdx = (int)(*(uint*)b % ForzaShmConstants.TrackPoints);
        int count = (int)Math.Min(*(uint*)(b + 4), ForzaShmConstants.TrackPoints);
        minX = *(float*)(b + 8);
        maxX = *(float*)(b + 12);
        minZ = *(float*)(b + 16);
        maxZ = *(float*)(b + 20);
        valid = *(uint*)(b + 24) != 0;
        int n = Math.Min(count, dst.Length);
        int start = count < ForzaShmConstants.TrackPoints
            ? count - n
            : (writeIdx + ForzaShmConstants.TrackPoints - n) % ForzaShmConstants.TrackPoints;
        for (int i = 0; i < n; i++)
        {
            int idx = (start + i) % ForzaShmConstants.TrackPoints;
            float* p = (float*)(b + 32 + idx * 12);
            dst[i] = new ForzaTrackPoint(p[0], p[1], p[2]);
        }
        return n;
    }

    public int ReadTrace(ForzaTracePoint[] dst)
    {
        if (_ptr == null) return 0;
        byte* b = _ptr + ForzaShmConstants.OffsetTrace;
        int writeIdx = (int)(*(uint*)b % ForzaShmConstants.TracePoints);
        int count = (int)Math.Min(*(uint*)(b + 4), ForzaShmConstants.TracePoints);
        int n = Math.Min(count, dst.Length);
        int start = count < ForzaShmConstants.TracePoints
            ? count - n
            : (writeIdx + ForzaShmConstants.TracePoints - n) % ForzaShmConstants.TracePoints;
        for (int i = 0; i < n; i++)
        {
            int idx = (start + i) % ForzaShmConstants.TracePoints;
            float* p = (float*)(b + 32 + idx * 16);
            dst[i] = new ForzaTracePoint(p[0], p[1], p[2], p[3]);
        }
        return n;
    }

    public int ReadGTrail(ForzaGPoint[] dst)
    {
        if (_ptr == null) return 0;
        byte* b = _ptr + ForzaShmConstants.OffsetGTrail;
        int writeIdx = (int)(*(uint*)b % ForzaShmConstants.GTrailPoints);
        int count = (int)Math.Min(*(uint*)(b + 4), ForzaShmConstants.GTrailPoints);
        int n = Math.Min(count, dst.Length);
        int start = count < ForzaShmConstants.GTrailPoints
            ? count - n
            : (writeIdx + ForzaShmConstants.GTrailPoints - n) % ForzaShmConstants.GTrailPoints;
        for (int i = 0; i < n; i++)
        {
            int idx = (start + i) % ForzaShmConstants.GTrailPoints;
            float* p = (float*)(b + 16 + idx * 8);
            dst[i] = new ForzaGPoint(p[0], p[1]);
        }
        return n;
    }

    public void Dispose() => Close();
}
