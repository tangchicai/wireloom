using System.Buffers.Binary;
using System.Text;
using TUnit.Assertions;
using TUnit.Assertions.Extensions;
using TUnit.Core;
using WireLoom.Avalonia.Forza;

namespace WireLoom.Avalonia.Tests;

public sealed class ForzaShmReaderTests
{
    [Test]
    public async Task ForzaShmConstants_MatchRustAndQt6ShmV2LayoutExactOffsets()
    {
        await Assert.That(ForzaShmConstants.Version).IsEqualTo(2u);
        await Assert.That(ForzaShmConstants.TracePoints).IsEqualTo(3600);
        await Assert.That(ForzaShmConstants.OffsetDrivers).IsEqualTo(128);
        await Assert.That(ForzaShmConstants.OffsetTrackA).IsEqualTo(17280);
        await Assert.That(ForzaShmConstants.OffsetTrackB).IsEqualTo(41888);
        await Assert.That(ForzaShmConstants.OffsetTrace).IsEqualTo(66496);
        await Assert.That(ForzaShmConstants.TraceRingBytes).IsEqualTo(57632);
        await Assert.That(ForzaShmConstants.OffsetGTrail).IsEqualTo(124128);
        await Assert.That(ForzaShmConstants.TotalBytes).IsEqualTo(124656);
    }

    [Test]
    public async Task ForzaShmReader_OpensConcurrentReadWriteFileAndDecodesDriver()
    {
        string path = Path.Combine(Path.GetTempPath(), $"wireloom-forza-test-{Guid.NewGuid():N}.shm");
        try
        {
            byte[] buf = new byte[ForzaShmConstants.TotalBytes];
            Encoding.ASCII.GetBytes("WLFZ").CopyTo(buf, 0);
            BinaryPrimitives.WriteUInt32LittleEndian(buf.AsSpan(4, 4), ForzaShmConstants.Version);
            BinaryPrimitives.WriteUInt32LittleEndian(buf.AsSpan(8, 4), ForzaShmConstants.ActiveStreaming | ForzaShmConstants.ActiveUdpListening);
            BinaryPrimitives.WriteUInt32LittleEndian(buf.AsSpan(12, 4), 1); // driver_count
            BinaryPrimitives.WriteUInt64LittleEndian(buf.AsSpan(16, 8), 42); // generation
            BinaryPrimitives.WriteUInt32LittleEndian(buf.AsSpan(24, 4), 0); // primary_idx
            BinaryPrimitives.WriteUInt32LittleEndian(buf.AsSpan(28, 4), uint.MaxValue); // secondary_idx
            BinaryPrimitives.WriteUInt32LittleEndian(buf.AsSpan(32, 4), 600); // 60.0 Hz

            int slotOff = ForzaShmConstants.OffsetDrivers;
            BinaryPrimitives.WriteUInt64LittleEndian(buf.AsSpan(slotOff + 0, 8), 10); // even seq
            BinaryPrimitives.WriteUInt32LittleEndian(buf.AsSpan(slotOff + 8, 4), 1); // active
            BinaryPrimitives.WriteUInt32LittleEndian(buf.AsSpan(slotOff + 12, 4), 600); // driver_hz_x10
            byte[] idBytes = Encoding.UTF8.GetBytes("local");
            byte[] nameBytes = Encoding.UTF8.GetBytes("ZEN4-M");
            byte[] carBytes = Encoding.UTF8.GetBytes("Porsche 911 GT3 RS");
            BinaryPrimitives.WriteUInt32LittleEndian(buf.AsSpan(slotOff + 64, 4), (uint)idBytes.Length);
            BinaryPrimitives.WriteUInt32LittleEndian(buf.AsSpan(slotOff + 68, 4), (uint)nameBytes.Length);
            BinaryPrimitives.WriteUInt32LittleEndian(buf.AsSpan(slotOff + 72, 4), (uint)carBytes.Length);
            BinaryPrimitives.WriteUInt32LittleEndian(buf.AsSpan(slotOff + 76, 4), 5); // FH6
            idBytes.CopyTo(buf, slotOff + 80);
            nameBytes.CopyTo(buf, slotOff + 144);
            carBytes.CopyTo(buf, slotOff + 208);

            int currOff = slotOff + 688;
            BinaryPrimitives.WriteSingleLittleEndian(buf.AsSpan(currOff + 0, 4), 7850f); // RPM
            BinaryPrimitives.WriteSingleLittleEndian(buf.AsSpan(currOff + 4, 4), 9000f); // MaxRPM
            BinaryPrimitives.WriteSingleLittleEndian(buf.AsSpan(currOff + 16, 4), 245.5f); // SpeedKph
            BinaryPrimitives.WriteUInt32LittleEndian(buf.AsSpan(currOff + 312, 4), ForzaShmConstants.FlagRaceOn | ForzaShmConstants.FlagOnline);
            BinaryPrimitives.WriteUInt32LittleEndian(buf.AsSpan(currOff + 316, 4), 5); // Gear 5
            BinaryPrimitives.WriteInt32LittleEndian(buf.AsSpan(currOff + 324, 4), 6); // Class R (FH6)
            BinaryPrimitives.WriteInt32LittleEndian(buf.AsSpan(currOff + 328, 4), 968); // PI

            // Hold an open ReadWrite writer handle concurrently (simulating wireloomd.exe on Windows).
            using var writer = new FileStream(path, FileMode.Create, FileAccess.ReadWrite, FileShare.ReadWrite);
            writer.Write(buf, 0, buf.Length);
            writer.Flush();

            using var reader = new ForzaShmReader();
            bool opened = reader.Open(path);
            await Assert.That(opened).IsTrue();
            await Assert.That(reader.LastError).IsNull();

            ForzaHeaderSnapshot hdr = reader.ReadHeader();
            await Assert.That(hdr.IsStreaming).IsTrue();
            await Assert.That(hdr.DriverCount).IsEqualTo(1u);
            await Assert.That(hdr.Generation).IsEqualTo(42UL);

            bool ok = reader.ReadDriver(0, out ForzaDriverSnapshot drv);
            await Assert.That(ok).IsTrue();
            await Assert.That(drv.Name).IsEqualTo("ZEN4-M");
            await Assert.That(drv.CarName).IsEqualTo("Porsche 911 GT3 RS");
            await Assert.That(drv.GameName).IsEqualTo("FH6");
            await Assert.That(drv.CarClassText).IsEqualTo("R");
            await Assert.That(drv.CarPi).IsEqualTo(968);
            await Assert.That(drv.GearText).IsEqualTo("5");
            await Assert.That(Math.Abs(drv.SpeedKph - 245.5f) < 0.01f).IsTrue();

            var list = reader.ReadActiveDrivers(0);
            await Assert.That(list.Count).IsEqualTo(1);
            await Assert.That(list[0].Name).IsEqualTo("ZEN4-M");
        }
        finally
        {
            try { File.Delete(path); } catch { }
        }
    }
}
