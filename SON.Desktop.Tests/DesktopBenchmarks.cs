// SON.Desktop.Tests/DesktopBenchmarks.cs — Deterministic WPF & IPC .NET Performance Benchmarks
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Linq;
using System.Text;
using System.Text.Json;
using System.Threading.Tasks;
using SON.Desktop.Models;
using SON.Desktop.Services;
using SON.Desktop.ViewModels;
using Xunit;
using Xunit.Abstractions;

namespace SON.Desktop.Tests
{
    [Trait("Category", "Benchmark")]
    public class DesktopBenchmarks
    {
        private readonly ITestOutputHelper _output;

        private static readonly JsonSerializerOptions JsonOptions = new()
        {
            PropertyNameCaseInsensitive = true,
        };

        public DesktopBenchmarks(ITestOutputHelper output)
        {
            _output = output;
        }

        private static byte[] BuildWorkflowListEnvelopeBytes(int count)
        {
            var workflows = new List<object>(count);
            for (int i = 0; i < count; i++)
            {
                workflows.Add(new
                {
                    workflow = new
                    {
                        workflow_id = $"wf_{i:D4}",
                        objective = $"Deterministic benchmark workflow objective #{i} verifying rendering and filtering throughput",
                        state = (i % 4) switch
                        {
                            0 => "Running",
                            1 => "Completed",
                            2 => "Paused",
                            _ => "Failed"
                        },
                        created_at = "2026-12-02T22:00:00Z",
                        updated_at = "2026-12-02T22:01:00Z"
                    },
                    progress = new
                    {
                        completed_steps = i % 5,
                        total_steps = 5,
                        percent = (i % 5) * 20.0,
                        display_progress_text = $"{i % 5}/5"
                    },
                    pending_approvals = i % 7 == 0 ? 1 : 0
                });
            }
            var envelope = new
            {
                protocol_version = "1.0",
                message_id = "msg_1",
                request_id = "req_1",
                message_type = "RESPONSE",
                action = "workflow.list",
                timestamp = 1764700000.0,
                payload = new { status = "SUCCESS", workflows },
                error = (string?)null
            };
            return JsonSerializer.SerializeToUtf8Bytes(envelope, JsonOptions);
        }

        [Fact]
        public void Benchmark_Json_DirectSpan_Vs_DoubleParse_And_ViewModel()
        {
            foreach (int itemCount in new[] { 4, 50, 500 })
            {
                byte[] utf8 = BuildWorkflowListEnvelopeBytes(itemCount);
                const int iters = 100;

                // Warmup
                for (int w = 0; w < 5; w++)
                {
                    var envW = JsonSerializer.Deserialize<IpcResponseEnvelope>(utf8, JsonOptions);
                    _ = envW!.Payload.Deserialize<WorkflowListResultDto>(JsonOptions);
                }

                // Legacy double-string path (GetString + Deserialize + GetRawText + Deserialize)
                long allocBeforeOld = GC.GetAllocatedBytesForCurrentThread();
                var swOld = Stopwatch.StartNew();
                for (int i = 0; i < iters; i++)
                {
                    string jsonStr = Encoding.UTF8.GetString(utf8);
                    var env = JsonSerializer.Deserialize<IpcResponseEnvelope>(jsonStr, JsonOptions);
                    _ = JsonSerializer.Deserialize<WorkflowListResultDto>(env!.Payload.GetRawText(), JsonOptions);
                }
                swOld.Stop();
                long allocOld = GC.GetAllocatedBytesForCurrentThread() - allocBeforeOld;

                // Direct UTF-8 span + JsonElement.Deserialize
                long allocBeforeNew = GC.GetAllocatedBytesForCurrentThread();
                var swNew = Stopwatch.StartNew();
                for (int i = 0; i < iters; i++)
                {
                    var env = JsonSerializer.Deserialize<IpcResponseEnvelope>(utf8.AsSpan(), JsonOptions);
                    _ = env!.Payload.Deserialize<WorkflowListResultDto>(JsonOptions);
                }
                swNew.Stop();
                long allocNew = GC.GetAllocatedBytesForCurrentThread() - allocBeforeNew;

                _output.WriteLine(
                    $"JSON payload={utf8.Length / 1024.0:F1}KB (items={itemCount}): " +
                    $"legacy={swOld.Elapsed.TotalMilliseconds / iters:F3}ms ({allocOld / iters / 1024.0:F1}KB/op) vs " +
                    $"direct={swNew.Elapsed.TotalMilliseconds / iters:F3}ms ({allocNew / iters / 1024.0:F1}KB/op)");
            }

            // ViewModel filter + navigation + command dispatch benchmark
            var mockIpc = new MockIpcClient();
            string benchChatPath = System.IO.Path.Combine(System.IO.Path.GetTempPath(), $"son_bench_conv_{Guid.NewGuid():N}.json");
            var chatVmBench = new ChatViewModel(mockIpc, null, null, benchChatPath);
            var wfVmBench = new WorkflowViewModel(mockIpc);
            var homeVmBench = new HomeViewModel(mockIpc, null!);
            var secVmBench = new SecurityViewModel(mockIpc);
            var nav = new NavigationService(page => page switch
            {
                NavigationPage.Home => homeVmBench,
                NavigationPage.Chat => chatVmBench,
                NavigationPage.Security => secVmBench,
                NavigationPage.Workflows => wfVmBench,
                _ => homeVmBench
            });

            var swNav = Stopwatch.StartNew();
            for (int i = 0; i < 1000; i++)
            {
                nav.NavigateTo(i % 2 == 0 ? NavigationPage.Chat : NavigationPage.Workflows);
            }
            swNav.Stop();
            _output.WriteLine($"ViewModel navigation 1000 switches: total={swNav.Elapsed.TotalMilliseconds:F2}ms ({swNav.Elapsed.TotalMilliseconds / 1000.0:F4}ms/op)");

            // Large 1000-item collection filter latency
            var wfVm = new WorkflowViewModel(mockIpc);
            for (int i = 0; i < 1000; i++)
            {
                wfVm.AllWorkflows.Add(new WorkflowListItemDto
                {
                    Workflow = new WorkflowRecordDto
                    {
                        WorkflowId = $"wf_{i}",
                        Objective = $"Objective {i}",
                        State = i % 3 == 0 ? "Completed" : "Running"
                    }
                });
            }
            var swFilter = Stopwatch.StartNew();
            for (int i = 0; i < 100; i++)
            {
                wfVm.SelectedFilter = i % 2 == 0 ? "Completed" : "Active";
            }
            swFilter.Stop();
            _output.WriteLine($"WorkflowViewModel 1000-item filter (100x): {swFilter.Elapsed.TotalMilliseconds / 100.0:F3}ms/op");
        }
    }
}
