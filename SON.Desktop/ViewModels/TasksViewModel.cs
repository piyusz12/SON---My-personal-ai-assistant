// SON.Desktop/ViewModels/TasksViewModel.cs — Multi-Step Agent Execution Workspace
//
// Architectural role in SON.Desktop:
//   - Auxiliary/legacy quick task monitor that runs a 3-step preflight -> `task_execute` -> audit-checkpoint sequence
//     and persists the resulting step list in `agent_tasks.json`.
using System;
using System.Collections.ObjectModel;
using System.Diagnostics;
using System.IO;
using System.Text.Json;
using System.Threading.Tasks;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using SON.Desktop.Models;
using SON.Desktop.Services;

namespace SON.Desktop.ViewModels
{
    /// <summary>
    /// ViewModel for running and persisting quick multi-step agent task traces.
    /// </summary>
    public partial class TasksViewModel : ViewModelBase
    {
        private readonly IIpcClient _ipcClient;
        private readonly string _storagePath = System.IO.Path.Combine(SonPaths.DataDirectory, "agent_tasks.json");

        [ObservableProperty]
        private string taskTitle = "Autonomous Agent Workflow Monitor";

        [ObservableProperty]
        private string taskGoal = "No workflow active. Enter a goal below to generate and execute an autonomous plan.";

        [ObservableProperty]
        private string newGoalInput = "Run test suite and check repository health";

        [ObservableProperty]
        private double progressPercent = 0;

        [ObservableProperty]
        private string currentStatus = "Standby";

        [ObservableProperty]
        private bool isExecuting = false;

        [ObservableProperty]
        private string statusMessage = "Task monitor ready. Enter an objective to execute.";

        public ObservableCollection<AgentTaskStep> Steps { get; } = new();
        public ObservableCollection<string> AuditTrace { get; } = new();

        public TasksViewModel(IIpcClient ipcClient)
        {
            _ipcClient = ipcClient;
            LoadPersistedTask();
        }

        private void LoadPersistedTask()
        {
            try
            {
                if (File.Exists(_storagePath))
                {
                    string json = File.ReadAllText(_storagePath);
                    var steps = JsonSerializer.Deserialize<ObservableCollection<AgentTaskStep>>(json);
                    if (steps != null && steps.Count > 0)
                    {
                        Steps.Clear();
                        foreach (var s in steps) Steps.Add(s);
                        TaskGoal = "Previous plan loaded from disk.";
                        ProgressPercent = 100;
                        CurrentStatus = "Completed";
                    }
                }
            }
            catch { }
        }

        private void SaveTasksToDisk()
        {
            try
            {
                string dir = Path.GetDirectoryName(_storagePath)!;
                if (!Directory.Exists(dir)) Directory.CreateDirectory(dir);

                var options = new JsonSerializerOptions { WriteIndented = true };
                string json = JsonSerializer.Serialize(Steps, options);
                File.WriteAllText(_storagePath, json);
            }
            catch { }
        }

        /// <summary>Executes the user's objective through the Rust backend workflow engine, agent orchestrator, or allowlisted CLI.</summary>
        [RelayCommand]
        public async Task ExecuteNewTaskAsync()
        {
            if (string.IsNullOrWhiteSpace(NewGoalInput) || IsExecuting) return;

            string goal = NewGoalInput.Trim();
            IsExecuting = true;
            CurrentStatus = "Executing";
            ProgressPercent = 5;
            TaskGoal = goal;
            TaskTitle = $"Task: {goal}";
            Steps.Clear();
            AuditTrace.Clear();

            StatusMessage = "Connecting and planning objective with SON Rust backend...";
            AuditTrace.Insert(0, $"[{DateTime.Now:HH:mm:ss}] [PLAN] Submitting objective: '{goal}'");

            var totalSw = Stopwatch.StartNew();

            try
            {
                if (!_ipcClient.IsConnected && !await _ipcClient.ConnectAsync())
                {
                    CurrentStatus = "Offline";
                    StatusMessage = "Backend IPC offline — connect the SON Rust backend before executing tasks.";
                    AuditTrace.Insert(0, $"[{DateTime.Now:HH:mm:ss}] [OFFLINE] Backend IPC disconnected.");
                    return;
                }

                // Step 1: Environment & Policy Pre-Flight
                var s1Timer = Stopwatch.StartNew();
                var profile = await _ipcClient.GetActiveProfileAsync();
                s1Timer.Stop();

                var step1 = new AgentTaskStep
                {
                    StepNumber = 1,
                    Title = "Profile & Policy Pre-Flight",
                    Description = "Resolving active assistant profile, operating mode, and model routing.",
                    Status = "Completed",
                    Duration = $"{s1Timer.ElapsedMilliseconds}ms",
                    ToolUsed = "profile.get_active",
                    Output = profile != null
                        ? $"✓ Profile '{profile.Identity.Name}' ({profile.OperatingMode}), Model: {_ipcClient.ActiveModel ?? "default"}"
                        : $"✓ Backend online (Model: {_ipcClient.ActiveModel ?? "default"})"
                };
                Steps.Add(step1);
                AuditTrace.Insert(0, $"[{DateTime.Now:HH:mm:ss}] [STEP 1] Pre-flight completed in {step1.Duration}");
                ProgressPercent = 25;

                // Explicit allowlisted CLI shortcuts (`git ...`, `docker ...`, `get-process`) route directly through task_execute
                string lower = goal.ToLowerInvariant();
                if (lower.StartsWith("git ") || lower.StartsWith("docker ") || lower.Contains("get-process"))
                {
                    var sCmd = Stopwatch.StartNew();
                    var cmdOutcome = await _ipcClient.ExecuteTaskCommandAsync(goal);
                    sCmd.Stop();

                    Steps.Add(new AgentTaskStep
                    {
                        StepNumber = 2,
                        Title = "Execute Controlled Command",
                        Description = $"Running allowlisted command: '{goal}'",
                        Status = cmdOutcome.Success ? "Completed" : "Failed",
                        Duration = $"{sCmd.ElapsedMilliseconds}ms",
                        ToolUsed = "task_execute",
                        Output = string.IsNullOrWhiteSpace(cmdOutcome.Output)
                            ? (cmdOutcome.Success ? "✓ Command completed." : "Command blocked or failed.")
                            : cmdOutcome.Output.Trim()
                    });
                    ProgressPercent = 100;
                    totalSw.Stop();
                    CurrentStatus = cmdOutcome.Success ? "Completed" : "Failed";
                    AuditTrace.Insert(0, $"[{DateTime.Now:HH:mm:ss}] [{CurrentStatus.ToUpperInvariant()}] Command finished in {totalSw.ElapsedMilliseconds}ms");
                    StatusMessage = $"Command completed ({CurrentStatus}) in {totalSw.ElapsedMilliseconds}ms.";
                    SaveTasksToDisk();
                    return;
                }

                // Step 2+: Plan & execute through durable Rust WorkflowEngine (falls back to agent task turn if unplanned)
                var wfSw = Stopwatch.StartNew();
                var wfDetail = await _ipcClient.CreateWorkflowAsync(goal, autoPlan: true, autoExecute: true);
                wfSw.Stop();

                if (wfDetail != null && wfDetail.Steps.Count > 0)
                {
                    int idx = 2;
                    foreach (var s in wfDetail.Steps)
                    {
                        Steps.Add(new AgentTaskStep
                        {
                            StepNumber = idx++,
                            Title = s.Title,
                            Description = s.Description,
                            Status = s.Status,
                            Duration = s.DurationText,
                            ToolUsed = string.IsNullOrWhiteSpace(s.ToolName) ? "workflow" : s.ToolName,
                            Output = s.OutputPreview
                        });
                    }
                    ProgressPercent = Math.Max(25, wfDetail.Progress.Percent);
                    CurrentStatus = wfDetail.Workflow.State;
                    totalSw.Stop();
                    AuditTrace.Insert(0, $"[{DateTime.Now:HH:mm:ss}] [WORKFLOW] '{wfDetail.Workflow.WorkflowId}' state={wfDetail.Workflow.State} ({wfDetail.Steps.Count} step(s)) in {totalSw.ElapsedMilliseconds}ms");
                    StatusMessage = wfDetail.Workflow.Summary ?? wfDetail.Workflow.ErrorMessage ?? $"Workflow state: {wfDetail.Workflow.State}";
                }
                else if (wfDetail != null && IsPolicyOrApprovalStop(wfDetail))
                {
                    // Never bypass a blocked/failed/approval-gated workflow by silently falling back to free-form chat.
                    string stopMsg = wfDetail.ErrorMessage ?? wfDetail.Workflow.ErrorMessage ?? $"Workflow halted ({wfDetail.Workflow.State}).";
                    Steps.Add(new AgentTaskStep
                    {
                        StepNumber = 2,
                        Title = "Workflow Gate",
                        Description = "Stopped by workflow policy or approval boundary",
                        Status = wfDetail.Status == "AWAITING_APPROVAL" ? "AwaitingApproval" : "Blocked",
                        Duration = $"{wfSw.ElapsedMilliseconds}ms",
                        ToolUsed = "workflow_policy",
                        Output = stopMsg
                    });
                    ProgressPercent = 25;
                    totalSw.Stop();
                    CurrentStatus = wfDetail.Status == "AWAITING_APPROVAL" ? "AwaitingApproval" : "Blocked";
                    AuditTrace.Insert(0, $"[{DateTime.Now:HH:mm:ss}] [BLOCKED] Fallback suppressed: {stopMsg}");
                    StatusMessage = stopMsg;
                }
                else
                {
                    var agentSw = Stopwatch.StartNew();
                    var chatRes = await _ipcClient.SendChatV5Async(goal, "conv_tasks", agentMode: "task");
                    agentSw.Stop();

                    bool ok = chatRes != null && string.IsNullOrEmpty(chatRes.Error);
                    int nextNum = 2;
                    if (chatRes?.ToolResults != null && chatRes.ToolResults.Count > 0)
                    {
                        foreach (var tr in chatRes.ToolResults)
                        {
                            Steps.Add(new AgentTaskStep
                            {
                                StepNumber = nextNum++,
                                Title = $"Tool: {tr.ToolName}",
                                Description = "Executed via Rust agent policy engine",
                                Status = tr.Success ? "Completed" : "Failed",
                                Duration = $"{agentSw.ElapsedMilliseconds}ms",
                                ToolUsed = tr.ToolName,
                                Output = string.IsNullOrWhiteSpace(tr.Output) ? (tr.Error ?? "Done") : tr.Output.Trim()
                            });
                        }
                    }
                    else
                    {
                        Steps.Add(new AgentTaskStep
                        {
                            StepNumber = nextNum++,
                            Title = "Execute Agent Task",
                            Description = goal,
                            Status = ok ? "Completed" : "Failed",
                            Duration = $"{agentSw.ElapsedMilliseconds}ms",
                            ToolUsed = "agent_task",
                            Output = chatRes?.Response ?? chatRes?.Error ?? "No output returned from backend."
                        });
                    }

                    ProgressPercent = 100;
                    totalSw.Stop();
                    CurrentStatus = ok ? "Completed" : "Failed";
                    AuditTrace.Insert(0, $"[{DateTime.Now:HH:mm:ss}] [AGENT] Finished in {totalSw.ElapsedMilliseconds}ms (status={chatRes?.Status ?? "null"})");
                    StatusMessage = ok
                        ? $"Task '{goal}' completed in {totalSw.ElapsedMilliseconds}ms."
                        : (chatRes?.Error ?? "Task failed.");
                }

                SaveTasksToDisk();
            }
            catch (Exception ex)
            {
                totalSw.Stop();
                CurrentStatus = "Failed";
                AuditTrace.Insert(0, $"[{DateTime.Now:HH:mm:ss}] [ERROR] Task execution failed: {ex.Message}");
                StatusMessage = $"Task error: {ex.Message}";
            }
            finally
            {
                IsExecuting = false;
            }
        }

        private static bool IsPolicyOrApprovalStop(WorkflowDetailDto wf)
        {
            if (wf.Status is "AWAITING_APPROVAL" or "BLOCKED" or "ERROR")
                return true;
            string st = wf.Workflow?.State ?? string.Empty;
            if (st is "AwaitingApproval" or "Failed" or "Cancelled" or "RecoveryRequired")
                return true;
            string err = (wf.ErrorMessage ?? wf.Workflow?.ErrorMessage ?? string.Empty).ToLowerInvariant();
            return err.Contains("security policy")
                || err.Contains("unauthorized")
                || err.Contains("denied")
                || err.Contains("approval");
        }
    }
}
