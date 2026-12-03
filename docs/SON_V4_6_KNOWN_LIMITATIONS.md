# SON V4.6 — Known Limitations (Honest Scope Disclosure)

1. **Streaming Token-by-Token Chat Rendering:**  
   `NamedPipeIpcClient.SendChatAsync` calls the existing synchronous JSON-framed `"chat_send"` request/response contract in `crates/son-ipc/src/dispatcher.rs`. Chat shows an authentic active indicator (`Retrieving memory & thinking...`) and supports immediate cancellation via `CancellationTokenSource` (`Stop Generating`), rather than token-by-token streaming deltas, because changing backend IPC framing was out of scope for V4.6.
2. **Chat File Attachments:**  
   `chat_send` does not accept binary or multimodal attachments directly. Consistent with strict V4.6 rules, Chat does not display fake upload controls; screen and OCR inspection remains integrated cleanly inside **Vision** and **Computer Use**.
3. **Hindi / Hinglish Offline Speech Recognition Model:**  
   The backend `OfflineSttEngine` (`crates/son-voice/src/stt.rs`) requires external provisioning of `whisper-cli.exe` and GGML multilingual weights (`ggml-small.bin` or `ggml-medium.bin`). In **Voice**, selecting Hindi/Hinglish accurately displays `"Model Not Provisioned"` + installation instructions rather than silently falling back to English.
4. **Live Executable Output Location When Running Under Lock:**  
   Because the user's running `SON.Desktop.exe` (`PID 2080`) and `son-backend.exe` (`PID 16024`) were preserved undisturbed, Release binaries were built cleanly to `%TEMP%\son-v46-dotnet\Release\net8.0-windows\` without overwriting locked executables in default build paths.
5. **Headless Test Host UIA Hierarchy vs. Shown Desktop HWND:**  
   Under headless xUnit STA test runners, `WindowAutomationPeer.GetChildren()` does not enumerate HWND children until `Window.Show()` attaches a live Win32 handle; therefore, STA visual verification measured and arranged all 14 real UserControl visual trees directly (`VisualTreeHelper.GetChildrenCount > 0`) alongside `WindowAutomationPeer` creation and full layout validation across 5 resolutions.
