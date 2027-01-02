using System.IO.MemoryMappedFiles;
using System.Runtime.InteropServices;
using System.Text;

namespace WireLoom.Avalonia.Forza;

// Exact binary layout matching `core/crates/core-forza/src/shm.rs` & `parser.rs` (SHM v2: 60Hz x 60s trace ring).
public static class ForzaShmConstants
{
    public const uint Version = 2;
    public const int MaxDrivers = 16;
    public const int TrackPoints = 2048;
    public const int TracePoints = 3600;
    public const int GTrailPoints = 64;
    public const int HeaderSize = 128;
    public const int TelemetrySize = 384;
    public const int DriverSlotSize = 1072;

    public const uint ActiveStreaming = 1u << 0;
    public const uint ActiveDemo = 1u << 1;
    public const uint ActiveDemoDual = 1u << 2;
    public const uint ActiveDualPk = 1u << 3;
    public const uint ActiveRecording = 1u << 4;
    public const uint ActiveUdpListening = 1u << 5;
    public const uint ActiveAutoReset = 1u << 6;

    public const uint FlagRaceOn = 1u << 0;
    public const uint FlagAbsLock = 1u << 1;
    public const uint FlagWheelSpin = 1u << 2;
    public const uint FlagAirborne = 1u << 3;
    public const uint FlagOnRumble = 1u << 4;
    public const uint FlagHasWear = 1u << 5;
    public const uint FlagIsDemo = 1u << 6;
    public const uint FlagOnline = 1u << 7;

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

public readonly record struct ForzaDriverSummary(
    int SlotIndex,
    string Id,
    string Name,
    string CarName,
    string GameName,
    float SpeedKph,
    float SpeedMph,
    bool IsDemo,
    bool Online,
    bool IsPrimary);

public struct ForzaHeaderSnapshot
{
    public uint ActiveFlags;
    public uint DriverCount;
    public ulong Generation;
    public uint PrimaryIdx;
    public uint SecondaryIdx;
    public uint UdpHzX10;
    public bool UseImperial;
    public uint AutoResetSeq;

    public readonly bool IsStreaming => (ActiveFlags & ForzaShmConstants.ActiveStreaming) != 0;
    public readonly bool IsRecording => (ActiveFlags & ForzaShmConstants.ActiveRecording) != 0;
    public readonly bool IsAutoReset => (ActiveFlags & ForzaShmConstants.ActiveAutoReset) != 0;
    public readonly float UdpHz => UdpHzX10 / 10.0f;
}

public struct ForzaDriverSnapshot
{
    public bool Active;
    public float DriverHz;
    public float TopSpeedKph;
    public float PeakG;
    public float PeakDriftDeg;
    public float AirCurrentS;
    public float AirBestS;
    public float AccelResultS;
    public uint AccelPhase;
    public bool ImpactActive;
    public uint GameId;
    public string Id;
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
    public float GVert;
    public float PitchDeg;
    public float RollDeg;
    public float YawDeg;
    public float PosX;
    public float PosY;
    public float PosZ;
    public float Throttle;
    public float Brake;
    public float Clutch;
    public float Handbrake;
    public float Steer;
    public float DriftDeg;
    public float Balance;
    public float TireTempC0, TireTempC1, TireTempC2, TireTempC3;
    public float TireSlip0, TireSlip1, TireSlip2, TireSlip3;
    public float TireSusp0, TireSusp1, TireSusp2, TireSusp3;
    public float TireWear0, TireWear1, TireWear2, TireWear3;
    public float DistanceM;
    public float BestLapS;
    public float LastLapS;
    public float CurrentLapS;
    public uint Flags;
    public uint GearRaw;
    public int CarOrdinal;
    public int CarClassRaw;
    public int CarPi;
    public int Drivetrain;
    public int Cylinders;
    public int LapNumber;
    public int RacePosition;

    public readonly bool IsRaceOn => (Flags & ForzaShmConstants.FlagRaceOn) != 0;
    public readonly bool AbsLock => (Flags & ForzaShmConstants.FlagAbsLock) != 0;
    public readonly bool WheelSpin => (Flags & ForzaShmConstants.FlagWheelSpin) != 0;
    public readonly bool IsAirborne => (Flags & ForzaShmConstants.FlagAirborne) != 0;
    public readonly bool HasWear => (Flags & ForzaShmConstants.FlagHasWear) != 0;
    public readonly bool IsDemo => (Flags & ForzaShmConstants.FlagIsDemo) != 0;
    public readonly bool IsOnline => (Flags & ForzaShmConstants.FlagOnline) != 0 || Active;
    public readonly string GearText => !IsRaceOn || GearRaw == 11 ? "N" : GearRaw == 0 ? "R" : GearRaw <= 10 ? GearRaw.ToString() : "-";

    public readonly string GameName => GameId switch
    {
        1 => "SLED",
        2 => "FM7",
        3 => "FH4",
        4 => "FH5",
        5 => "FH6",
        6 => "FM23",
        7 => "FH5/FH6",
        _ => ""
    };

    public readonly string DrivetrainText => Drivetrain switch
    {
        0 => "FWD",
        1 => "RWD",
        2 => "AWD",
        _ => "-"
    };

    public readonly string CarClassText => CarClassRaw switch
    {
        0 => "D",
        1 => "C",
        2 => "B",
        3 => "A",
        4 => "S1",
        5 => "S2",
        6 => GameId == 5 ? "R" : (GameId is 3 or 4 ? "X" : (CarPi > 0 && CarPi < 999 ? "R" : "X")),
        7 => "X",
        _ => "--"
    };

    public readonly string CarClassColorHex => CarClassText switch
    {
        "D" => "#0284C7",
        "C" => "#CA8A04",
        "B" => "#EA580C",
        "A" => "#DC2626",
        "S1" => "#9333EA",
        "S2" => "#2563EB",
        "R" => "#E11D48",
        "X" => "#16A34A",
        _ => "#334155"
    };

    public static string FormatLapTime(float sec)
    {
        if (!float.IsFinite(sec) || sec <= 0.01f) return "--:--.---";
        int mins = (int)(sec / 60f);
        float rem = sec - mins * 60f;
        return $"{mins:D2}:{rem:00.000}";
    }
}

public sealed unsafe class ForzaShmReader : IDisposable
{
    private MemoryMappedFile? _mmf;
    private MemoryMappedViewAccessor? _acc;
    private byte* _ptr;
    private string _path = string.Empty;

    public bool IsOpen => _ptr != null;
    public string? LastError { get; private set; }

    public bool Open(string path)
    {
        if (string.IsNullOrWhiteSpace(path)) return false;
        if (_ptr != null && _path == path) return true;
        Close();
        if (!File.Exists(path)) return false;
        FileStream? fs = null;
        try
        {
            // CRITICAL (Windows): MemoryMappedFile.CreateFromFile(string path, ...) opens with FileShare.None,
            // which fails with ERROR_SHARING_VIOLATION while wireloomd.exe has forza-telemetry.shm mapped read/write!
            // Always open an explicit FileStream with FileShare.ReadWrite | FileShare.Delete.
            fs = new FileStream(
                path,
                FileMode.Open,
                FileAccess.Read,
                FileShare.ReadWrite | FileShare.Delete);
            if (fs.Length < ForzaShmConstants.TotalBytes)
            {
                fs.Dispose();
                return false;
            }
            _mmf = MemoryMappedFile.CreateFromFile(
                fs,
                mapName: null,
                capacity: 0,
                MemoryMappedFileAccess.Read,
                HandleInheritability.None,
                leaveOpen: false);
            fs = null; // Ownership transferred to _mmf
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
            LastError = null;
            return true;
        }
        catch (Exception ex)
        {
            fs?.Dispose();
            LastError = ex.Message;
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
            AutoResetSeq = *(uint*)(_ptr + 112),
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
            uint driverHzX10 = *(uint*)(slot + 12);
            uint idLen = Math.Min(*(uint*)(slot + 64), 64u);
            uint nameLen = Math.Min(*(uint*)(slot + 68), 64u);
            uint carLen = Math.Min(*(uint*)(slot + 72), 96u);
            uint gameId = *(uint*)(slot + 76);
            string id = idLen > 0 ? Encoding.UTF8.GetString(slot + 80, (int)idLen) : string.Empty;
            string name = nameLen > 0 ? Encoding.UTF8.GetString(slot + 144, (int)nameLen) : id;
            string car = carLen > 0 ? Encoding.UTF8.GetString(slot + 208, (int)carLen) : string.Empty;

            // `curr` telemetry frame sits at offset 688 within the 1072-byte slot.
            float* f = (float*)(slot + 688);
            byte* c = slot + 688;
            var res = new ForzaDriverSnapshot
            {
                Active = active != 0,
                DriverHz = driverHzX10 / 10.0f,
                TopSpeedKph = *(float*)(slot + 32),
                PeakG = *(float*)(slot + 36),
                PeakDriftDeg = *(float*)(slot + 40),
                AirCurrentS = *(float*)(slot + 44),
                AirBestS = *(float*)(slot + 48),
                AccelResultS = *(float*)(slot + 52),
                AccelPhase = *(uint*)(slot + 56),
                ImpactActive = *(uint*)(slot + 60) != 0,
                GameId = gameId,
                Id = id,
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
                GVert = f[14],
                PitchDeg = f[18],
                RollDeg = f[19],
                YawDeg = f[20],
                PosX = f[21],
                PosY = f[22],
                PosZ = f[23],
                Throttle = f[24],
                Brake = f[25],
                Clutch = f[26],
                Handbrake = f[27],
                Steer = f[28],
                DriftDeg = f[31],
                Balance = f[32],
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
                TireWear0 = *(float*)(c + 212),
                TireWear1 = *(float*)(c + 216),
                TireWear2 = *(float*)(c + 220),
                TireWear3 = *(float*)(c + 224),
                DistanceM = *(float*)(c + 276),
                BestLapS = *(float*)(c + 280),
                LastLapS = *(float*)(c + 284),
                CurrentLapS = *(float*)(c + 288),
                Flags = *(uint*)(c + 312),
                GearRaw = *(uint*)(c + 316),
                CarOrdinal = *(int*)(c + 320),
                CarClassRaw = *(int*)(c + 324),
                CarPi = *(int*)(c + 328),
                Drivetrain = *(int*)(c + 332),
                Cylinders = *(int*)(c + 336),
                LapNumber = *(int*)(c + 344),
                RacePosition = *(int*)(c + 348),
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

    public List<ForzaDriverSummary> ReadActiveDrivers(uint primaryIdx)
    {
        var list = new List<ForzaDriverSummary>();
        if (_ptr == null) return list;
        for (int i = 0; i < ForzaShmConstants.MaxDrivers; i++)
        {
            if (ReadDriver(i, out ForzaDriverSnapshot d) && !string.IsNullOrEmpty(d.Id))
            {
                list.Add(new ForzaDriverSummary(
                    i,
                    d.Id,
                    string.IsNullOrEmpty(d.Name) ? d.Id : d.Name,
                    d.CarName,
                    d.GameName,
                    d.SpeedKph,
                    d.SpeedMph,
                    d.IsDemo,
                    d.IsOnline,
                    i == (int)primaryIdx));
            }
        }
        return list;
    }

    public int ReadTrack(bool secondary, ForzaTrackPoint[] dst, out float minX, out float maxX, out float minZ, out float maxZ, out bool valid)
    {
        minX = maxX = minZ = maxZ = 0;
        valid = false;
        if (_ptr == null) return 0;
        byte* basePtr = _ptr + (secondary ? ForzaShmConstants.OffsetTrackB : ForzaShmConstants.OffsetTrackA);
        uint writeIdx = *(uint*)(basePtr + 0);
        uint count = Math.Min(*(uint*)(basePtr + 4), (uint)Math.Min(ForzaShmConstants.TrackPoints, dst.Length));
        minX = *(float*)(basePtr + 8);
        maxX = *(float*)(basePtr + 12);
        minZ = *(float*)(basePtr + 16);
        maxZ = *(float*)(basePtr + 20);
        valid = *(uint*)(basePtr + 24) != 0;
        ForzaTrackPoint* src = (ForzaTrackPoint*)(basePtr + 32);
        int start = (int)((writeIdx + ForzaShmConstants.TrackPoints - count) % ForzaShmConstants.TrackPoints);
        for (int i = 0; i < count; i++)
        {
            dst[i] = src[(start + i) % ForzaShmConstants.TrackPoints];
        }
        return (int)count;
    }

    public int ReadTrace(ForzaTracePoint[] dst)
    {
        if (_ptr == null) return 0;
        byte* basePtr = _ptr + ForzaShmConstants.OffsetTrace;
        uint writeIdx = *(uint*)(basePtr + 0);
        uint count = Math.Min(*(uint*)(basePtr + 4), (uint)Math.Min(ForzaShmConstants.TracePoints, dst.Length));
        ForzaTracePoint* src = (ForzaTracePoint*)(basePtr + 32);
        int start = (int)((writeIdx + ForzaShmConstants.TracePoints - count) % ForzaShmConstants.TracePoints);
        for (int i = 0; i < count; i++)
        {
            dst[i] = src[(start + i) % ForzaShmConstants.TracePoints];
        }
        return (int)count;
    }

    public int ReadGTrail(ForzaGPoint[] dst)
    {
        if (_ptr == null) return 0;
        byte* basePtr = _ptr + ForzaShmConstants.OffsetGTrail;
        uint writeIdx = *(uint*)(basePtr + 0);
        uint count = Math.Min(*(uint*)(basePtr + 4), (uint)Math.Min(ForzaShmConstants.GTrailPoints, dst.Length));
        ForzaGPoint* src = (ForzaGPoint*)(basePtr + 16);
        int start = (int)((writeIdx + ForzaShmConstants.GTrailPoints - count) % ForzaShmConstants.GTrailPoints);
        for (int i = 0; i < count; i++)
        {
            dst[i] = src[(start + i) % ForzaShmConstants.GTrailPoints];
        }
        return (int)count;
    }

    public void Dispose() => Close();
}
