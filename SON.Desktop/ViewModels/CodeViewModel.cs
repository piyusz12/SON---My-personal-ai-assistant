// SON.Desktop/ViewModels/CodeViewModel.cs — AI Developer Coding Workspace
//
// Architectural role in SON.Desktop:
//   - Auxiliary developer studio for loading/saving local source files, running AI code actions
//     (Explain, Refactor, Bugs, Tests) via `SendChatAsync`, and executing policy-checked commands via `ExecuteTaskCommandAsync`.
using System;
using System.Collections.ObjectModel;
using System.Diagnostics;
using System.IO;
using System.Threading.Tasks;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using SON.Desktop.Models;
using SON.Desktop.Services;

namespace SON.Desktop.ViewModels
{
    /// <summary>
    /// ViewModel for editing local code files, requesting AI code reviews/tests, and running policy-gated terminal commands.
    /// </summary>
    public partial class CodeViewModel : ViewModelBase
    {
        private readonly IIpcClient _ipcClient;

        [ObservableProperty]
        private string activeFilePath = @"C:\AI\SON\crates\son-core\src\orchestrator.rs";

        [ObservableProperty]
        private string activeFileName = "orchestrator.rs";

        [ObservableProperty]
        private string codeSnippet = string.Empty;

        [ObservableProperty]
        private string aiSuggestion = string.Empty;

        [ObservableProperty]
        private bool isProcessingAi = false;

        [ObservableProperty]
        private string terminalInput = "git status --short";

        [ObservableProperty]
        private bool isRunningTerminal = false;

        [ObservableProperty]
        private string statusMessage = "Code workspace ready. Edit code or run terminal commands.";

        public ObservableCollection<string> TerminalLogs { get; } = new();

        public CodeViewModel(IIpcClient ipcClient)
        {
            _ipcClient = ipcClient;
            LoadSourceFile(ActiveFilePath);
            TerminalLogs.Add($"[{DateTime.Now:HH:mm:ss}] [SON Terminal] Ready. Workspace: C:\\AI\\SON");
        }

        /// <summary>Loads the specified source file into the code editor buffer.</summary>
        [RelayCommand]
        public void LoadSourceFile(string path)
        {
            if (File.Exists(path))
            {
                try
                {
                    ActiveFilePath = path;
                    ActiveFileName = Path.GetFileName(path);
                    CodeSnippet = File.ReadAllText(path);
                    StatusMessage = $"Loaded '{ActiveFileName}' ({CodeSnippet.Length} characters)";
                }
                catch (Exception ex)
                {
                    StatusMessage = $"Error loading file: {ex.Message}";
                }
            }
            else
            {
                CodeSnippet = "# Enter or paste source code here to analyze with AI...";
            }
        }

        /// <summary>Writes the edited <see cref="CodeSnippet"/> buffer back to <see cref="ActiveFilePath"/>.</summary>
        [RelayCommand]
        public void SaveActiveFile()
        {
            if (string.IsNullOrWhiteSpace(ActiveFilePath)) return;

            try
            {
                File.WriteAllText(ActiveFilePath, CodeSnippet);
                StatusMessage = $"Saved changes to '{ActiveFileName}' successfully.";
                TerminalLogs.Insert(0, $"[{DateTime.Now:HH:mm:ss}] [FS] File '{ActiveFileName}' saved to disk.");
            }
            catch (Exception ex)
            {
                StatusMessage = $"Save error: {ex.Message}";
            }
        }

        /// <summary>Runs an AI code-assistance prompt (Explain, Refactor, Bugs, Tests) against the active buffer.</summary>
        [RelayCommand]
        public async Task ExecuteCodeActionAsync(string action)
        {
            if (string.IsNullOrWhiteSpace(CodeSnippet))
            {
                StatusMessage = "Code buffer is empty. Load or enter code to analyze.";
                return;
            }

            IsProcessingAi = true;
            StatusMessage = $"Running AI {action} on {ActiveFileName}...";
            AiSuggestion = string.Empty;

            try
            {
                string snippetSample = CodeSnippet.Length > 3000 ? CodeSnippet.Substring(0, 3000) : CodeSnippet;

                string prompt = action switch
                {
                    "Explain" => $"Explain the architecture, design patterns, and logic of this code ({ActiveFileName}):\n\n```\n{snippetSample}\n```",
                    "Refactor" => $"Suggest refactoring, async/await optimizations, and modern improvements for this code ({ActiveFileName}):\n\n```\n{snippetSample}\n```",
                    "Bugs" => $"Perform a static security and vulnerability audit on this code ({ActiveFileName}). Check for injection, race conditions, and unhandled errors:\n\n```\n{snippetSample}\n```",
                    "Tests" => $"Generate comprehensive unit tests for this code ({ActiveFileName}):\n\n```\n{snippetSample}\n```",
                    _ => $"Analyze this code:\n\n```\n{snippetSample}\n```"
                };

                if (_ipcClient.IsConnected)
                {
                    var resp = await _ipcClient.SendChatAsync(prompt, "conv_code");
                    if (resp != null && !string.IsNullOrEmpty(resp.Response))
                    {
                        AiSuggestion = resp.Response;
                        StatusMessage = $"AI {action} completed.";
                        TerminalLogs.Insert(0, $"[{DateTime.Now:HH:mm:ss}] [AI] Action '{action}' completed for {ActiveFileName}");
                        return;
                    }
                }

                // Explicit offline notice — zero fake simulation
                AiSuggestion = $"Backend Offline: Could not reach SON Rust orchestrator.\n" +
                              $"• File: {ActiveFilePath}\n" +
                              $"• Action: {action}\n" +
                              $"• Connect the SON Rust backend service to enable local LLM code assistance.";
                StatusMessage = "Backend disconnected.";
            }
            catch (Exception ex)
            {
                AiSuggestion = $"Error performing {action}: {ex.Message}";
            }
            finally
            {
                IsProcessingAi = false;
            }
        }

        /// <summary>Executes <see cref="TerminalInput"/> through the Rust backend's policy-enforced <c>task_execute</c> RPC.</summary>
        [RelayCommand]
        public async Task RunTerminalCommandAsync()
        {
            if (string.IsNullOrWhiteSpace(TerminalInput) || IsRunningTerminal) return;

            string cmd = TerminalInput.Trim();
            IsRunningTerminal = true;
            StatusMessage = $"Executing via Rust IPC: {cmd}...";
            TerminalLogs.Add($"[{DateTime.Now:HH:mm:ss}] > {cmd}");

            var sw = Stopwatch.StartNew();

            try
            {
                var outcome = await _ipcClient.ExecuteTaskCommandAsync(cmd);
                sw.Stop();

                if (!string.IsNullOrWhiteSpace(outcome.Output))
                {
                    var lines = outcome.Output.Split(new[] { '\r', '\n' }, StringSplitOptions.RemoveEmptyEntries);
                    foreach (var line in lines)
                    {
                        TerminalLogs.Add($"  {line}");
                    }
                }

                TerminalLogs.Add($"[{DateTime.Now:HH:mm:ss}] Command {(outcome.Success ? "succeeded" : "blocked/failed")} in {sw.ElapsedMilliseconds}ms");
                StatusMessage = $"Command {(outcome.Success ? "finished" : "rejected")} in {sw.ElapsedMilliseconds}ms.";
            }
            catch (Exception ex)
            {
                TerminalLogs.Add($"[ERROR] Failed to run command: {ex.Message}");
                StatusMessage = "Execution failed.";
            }
            finally
            {
                IsRunningTerminal = false;
            }
        }
    }
}
