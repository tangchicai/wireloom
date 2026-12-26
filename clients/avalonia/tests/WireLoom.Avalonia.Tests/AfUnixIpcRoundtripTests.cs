using System.Diagnostics;
using TUnit.Assertions;
using TUnit.Assertions.Extensions;
using TUnit.Core;
using Wireloom.Ipc.V1;
using WireLoom.Avalonia.Ipc;

namespace WireLoom.Avalonia.Tests;

public sealed class AfUnixIpcRoundtripTests
{
    [Test]
    public async Task CSharpAvaloniaClient_InteroperatesWithRustWireloomdOverAfUnix()
    {
        string daemonExe = LocateWireloomd();
        string tempDir = Path.Combine(Path.GetTempPath(), $"wl-avalonia-ipc-{Guid.NewGuid():N}");
        Directory.CreateDirectory(tempDir);
        string sockPath = Path.Combine(tempDir, "ipc.sock");

        using Process proc = new()
        {
            StartInfo = new ProcessStartInfo
            {
                FileName = daemonExe,
                UseShellExecute = false,
                CreateNoWindow = true,
                RedirectStandardOutput = true,
                RedirectStandardError = true
            }
        };
        proc.StartInfo.ArgumentList.Add("--data-dir");
        proc.StartInfo.ArgumentList.Add(tempDir);
        proc.StartInfo.ArgumentList.Add("--socket");
        proc.StartInfo.ArgumentList.Add(sockPath);
        proc.StartInfo.ArgumentList.Add("--name");
        proc.StartInfo.ArgumentList.Add("avalonia-e2e");
        proc.StartInfo.ArgumentList.Add("--bind-ip");
        proc.StartInfo.ArgumentList.Add("127.0.0.1");
        proc.StartInfo.ArgumentList.Add("--listen-port");
        proc.StartInfo.ArgumentList.Add("0");
        proc.Start();

        try
        {
            await WaitForSocketAsync(sockPath, TimeSpan.FromSeconds(5));

            await using WireLoomIpcClient client1 = await WireLoomIpcClient.ConnectAsync(sockPath, "0.1.0");
            await using WireLoomIpcClient client2 = await WireLoomIpcClient.ConnectAsync(sockPath, "0.1.0");

            await Assert.That(client1.HelloAck.Accepted).IsTrue();
            await Assert.That(client1.HelloAck.DisplayName).IsEqualTo("avalonia-e2e");

            TaskCompletionSource<ChatMessage> pushedOnClient2 = new(TaskCreationOptions.RunContinuationsAsynchronously);
            client2.EventReceived += ev =>
            {
                if (ev.PayloadCase == Event.PayloadOneofCase.ChatMessageReceived && ev.ChatMessageReceived.Message is { } msg)
                {
                    pushedOnClient2.TrySetResult(msg);
                }
            };

            Response statusResp = await client1.RequestAsync(new Request { GetStatus = new GetStatusRequest() });
            await Assert.That(statusResp.Ok).IsTrue();
            await Assert.That(statusResp.GetStatus.ConnectedIpcClients).IsEqualTo(2u);

            Response sendResp = await client1.RequestAsync(new Request
            {
                SendMessage = new SendMessageRequest
                {
                    ChannelId = "general",
                    BodyText = "Avalonia C# ↔ Rust AF_UNIX 超高清投屏跨语言验证"
                }
            });
            await Assert.That(sendResp.Ok).IsTrue();

            ChatMessage received = await pushedOnClient2.Task.WaitAsync(TimeSpan.FromSeconds(5));
            await Assert.That(received.BodyText).Contains("超高清投屏");

            Response searchResp = await client2.RequestAsync(new Request
            {
                ListMessages = new ListMessagesRequest
                {
                    ChannelId = "general",
                    Limit = 20,
                    SearchQuery = "超高清投屏"
                }
            });
            await Assert.That(searchResp.Ok).IsTrue();
            await Assert.That(searchResp.ListMessages.Messages.Count).IsEqualTo(1);
        }
        finally
        {
            if (!proc.HasExited)
            {
                proc.Kill(entireProcessTree: true);
                await proc.WaitForExitAsync();
            }
            try { Directory.Delete(tempDir, recursive: true); } catch { /* best effort */ }
        }
    }

    private static string LocateWireloomd()
    {
        string exeName = OperatingSystem.IsWindows() ? "wireloomd.exe" : "wireloomd";
        DirectoryInfo? dir = new(AppContext.BaseDirectory);
        while (dir is not null)
        {
            string candidate = Path.Combine(dir.FullName, "target", "debug", exeName);
            if (File.Exists(candidate))
            {
                return candidate;
            }
            dir = dir.Parent;
        }
        throw new FileNotFoundException($"Could not locate {exeName} under target/debug.");
    }

    private static async Task WaitForSocketAsync(string sockPath, TimeSpan timeout)
    {
        Stopwatch sw = Stopwatch.StartNew();
        while (sw.Elapsed < timeout)
        {
            if (File.Exists(sockPath))
            {
                await Task.Delay(120);
                return;
            }
            await Task.Delay(50);
        }
        throw new TimeoutException($"Timed out waiting for daemon AF_UNIX socket at {sockPath}");
    }
}
