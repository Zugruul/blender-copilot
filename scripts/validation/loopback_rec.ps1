<#
.SYNOPSIS
  Records what the default speakers play (WASAPI loopback) to a WAV file.

.DESCRIPTION
  Validation helper only (docs/validation/windows-validation.md, "Newbie demo v2").
  ffmpeg's gdigrab records the screen but no sound, and this Windows has no
  "Stereo Mix" device. This script records the speaker output, so the video can
  carry the spoken answers (TTS). Silence is written as zeros, so the WAV keeps
  the wall-clock timeline. It stops when the stop file exists. It prints the
  start time (UTC, ISO 8601) on the first line, to align the WAV with the video.

  loopback_rec.ps1 -Out <out.wav> -StopFile <path>
#>
param(
  [Parameter(Mandatory = $true)][string]$Out,
  [Parameter(Mandatory = $true)][string]$StopFile
)

$ErrorActionPreference = 'Stop'
Add-Type -TypeDefinition @'
using System;
using System.IO;
using System.Diagnostics;
using System.Runtime.InteropServices;

[ComImport, Guid("BCDE0395-E52F-467C-8E3D-C4579291692E")] class MMDeviceEnumeratorCo {}

[ComImport, Guid("A95664D2-9614-4F35-A746-DE8DB63617E6"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
interface IMMDeviceEnumerator {
  int EnumAudioEndpoints(int dataFlow, int mask, out IntPtr devices);
  int GetDefaultAudioEndpoint(int dataFlow, int role, out IMMDevice device);
}

[ComImport, Guid("D666063F-1587-4E43-81F1-B948E807363F"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
interface IMMDevice {
  int Activate(ref Guid iid, int clsCtx, IntPtr p, [MarshalAs(UnmanagedType.IUnknown)] out object o);
}

[ComImport, Guid("1CB9AD4C-DBFA-4c32-B178-C2F568A703B2"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
interface IAudioClient {
  int Initialize(int shareMode, int flags, long bufferDuration, long periodicity, IntPtr format, IntPtr session);
  int GetBufferSize(out uint frames);
  int GetStreamLatency(out long latency);
  int GetCurrentPadding(out uint padding);
  int IsFormatSupported(int shareMode, IntPtr format, out IntPtr closest);
  int GetMixFormat(out IntPtr format);
  int GetDevicePeriod(out long def, out long min);
  int Start();
  int Stop();
  int Reset();
  int SetEventHandle(IntPtr h);
  int GetService(ref Guid iid, [MarshalAs(UnmanagedType.IUnknown)] out object o);
}

[ComImport, Guid("C8ADBD64-E71E-48a0-A4DE-185C395CD317"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
interface IAudioCaptureClient {
  int GetBuffer(out IntPtr data, out uint frames, out uint flags, out ulong pos, out ulong qpc);
  int ReleaseBuffer(uint frames);
  int GetNextPacketSize(out uint frames);
}

public static class Loopback {
  static void Check(int hr) { if (hr < 0) Marshal.ThrowExceptionForHR(hr); }

  public static void Record(string outPath, string stopFile) {
    var en = (IMMDeviceEnumerator)new MMDeviceEnumeratorCo();
    IMMDevice dev; Check(en.GetDefaultAudioEndpoint(0, 0, out dev));
    Guid iidClient = typeof(IAudioClient).GUID; object o;
    Check(dev.Activate(ref iidClient, 23, IntPtr.Zero, out o));
    var client = (IAudioClient)o;
    IntPtr fmt; Check(client.GetMixFormat(out fmt));
    int channels = Marshal.ReadInt16(fmt, 2);
    int rate = Marshal.ReadInt32(fmt, 4);
    int blockAlign = Marshal.ReadInt16(fmt, 12);
    int cbSize = Marshal.ReadInt16(fmt, 16);
    byte[] fmtBytes = new byte[18 + cbSize];
    Marshal.Copy(fmt, fmtBytes, 0, fmtBytes.Length);
    Check(client.Initialize(0, 0x00020000, 10000000, 0, fmt, IntPtr.Zero));
    Guid iidCap = typeof(IAudioCaptureClient).GUID;
    Check(client.GetService(ref iidCap, out o));
    var cap = (IAudioCaptureClient)o;

    using (var fs = new FileStream(outPath, FileMode.Create, FileAccess.Write)) {
      var w = new BinaryWriter(fs);
      w.Write(new byte[] { 0x52, 0x49, 0x46, 0x46 }); w.Write(0);
      w.Write(new byte[] { 0x57, 0x41, 0x56, 0x45, 0x66, 0x6d, 0x74, 0x20 });
      w.Write(fmtBytes.Length); w.Write(fmtBytes);
      w.Write(new byte[] { 0x64, 0x61, 0x74, 0x61 }); long dataSizePos = fs.Position; w.Write(0);
      long dataStart = fs.Position;

      Check(client.Start());
      var clock = Stopwatch.StartNew();
      Console.WriteLine(DateTime.UtcNow.ToString("o"));
      Console.Out.Flush();
      long written = 0;
      long slack = rate / 10;  // 100 ms: pad with zeros only when nothing came for that long
      while (!File.Exists(stopFile)) {
        System.Threading.Thread.Sleep(10);
        uint next; Check(cap.GetNextPacketSize(out next));
        while (next > 0) {
          IntPtr data; uint frames, flags; ulong pos, qpc;
          Check(cap.GetBuffer(out data, out frames, out flags, out pos, out qpc));
          byte[] buf = new byte[frames * blockAlign];
          if ((flags & 0x2) == 0) Marshal.Copy(data, buf, 0, buf.Length);
          w.Write(buf); written += frames;
          Check(cap.ReleaseBuffer(frames));
          Check(cap.GetNextPacketSize(out next));
        }
        long expected = clock.ElapsedTicks * rate / Stopwatch.Frequency;
        if (expected - written > slack) {
          long pad = expected - written - slack / 2;
          w.Write(new byte[pad * blockAlign]); written += pad;
        }
      }
      client.Stop();
      w.Flush();
      long dataLen = fs.Position - dataStart;
      fs.Position = 4; w.Write((int)(fs.Length - 8));
      fs.Position = dataSizePos; w.Write((int)dataLen);
      Console.WriteLine("{0} Hz, {1} ch, {2:F1} s", rate, channels, (double)written / rate);
    }
  }
}
'@
[Loopback]::Record($Out, $StopFile)
