param(
    [string]$BackendExe = "C:\AI\SON\target\debug\son-backend.exe",
    [string]$DesktopExe = "C:\AI\SON\SON.Desktop\bin\Debug\net8.0-windows\SON.Desktop.exe",
    [string]$OutDir = "C:\AI\SON\docs\evidence\v84_computer_use"
)

$ErrorActionPreference = "Stop"
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null

Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
Add-Type -AssemblyName System.Drawing
Add-Type @"
using System;
using System.Runtime.InteropServices;
public static class Win32Snap {
    [StructLayout(LayoutKind.Sequential)]
    public struct RECT { public int Left; public int Top; public int Right; public int Bottom; }
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hWnd, out RECT lpRect);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr hWnd, int nCmdShow);
}
"@

function Capture-Window([IntPtr]$hwnd, [string]$path) {
    [Win32Snap]::ShowWindow($hwnd, 9) | Out-Null
    [Win32Snap]::SetForegroundWindow($hwnd) | Out-Null
    Start-Sleep -Milliseconds 450
    $r = New-Object Win32Snap+RECT
    [Win32Snap]::GetWindowRect($hwnd, [ref]$r) | Out-Null
    $w = [Math]::Max(1, $r.Right - $r.Left)
    $h = [Math]::Max(1, $r.Bottom - $r.Top)
    $bmp = New-Object System.Drawing.Bitmap $w, $h
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.CopyFromScreen($r.Left, $r.Top, 0, 0, $bmp.Size)
    $bmp.Save($path, [System.Drawing.Imaging.ImageFormat]::Png)
    $g.Dispose()
    $bmp.Dispose()
}

function Find-ById([System.Windows.Automation.AutomationElement]$root, [string]$id, [int]$sec = 10) {
    $cond = New-Object System.Windows.Automation.PropertyCondition(
        [System.Windows.Automation.AutomationElement]::AutomationIdProperty, $id)
    $deadline = (Get-Date).AddSeconds($sec)
    while ((Get-Date) -lt $deadline) {
        $el = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $cond)
        if ($null -ne $el) { return $el }
        Start-Sleep -Milliseconds 150
    }
    return $null
}

function Find-ByName([System.Windows.Automation.AutomationElement]$root, [string]$name, [int]$sec = 10) {
    $cond = New-Object System.Windows.Automation.PropertyCondition(
        [System.Windows.Automation.AutomationElement]::NameProperty, $name)
    $deadline = (Get-Date).AddSeconds($sec)
    while ((Get-Date) -lt $deadline) {
        $el = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $cond)
        if ($null -ne $el) { return $el }
        Start-Sleep -Milliseconds 150
    }
    return $null
}

function Invoke-Btn($el) {
    $pat = $el.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern)
    $pat.Invoke()
}

$tmp = Join-Path $env:TEMP ("son_v84_ui_" + [guid]::NewGuid().ToString("N").Substring(0,8))
New-Item -ItemType Directory -Force -Path (Join-Path $tmp "config") | Out-Null
$tok = "tok_" + [guid]::NewGuid().ToString("N")
$pipeShort = "son_v84_ui_" + [guid]::NewGuid().ToString("N").Substring(0,10)
$pipeFull = "\\.\pipe\$pipeShort"
$tomlPipe = $pipeFull.Replace("\", "\\")
Set-Content -Path (Join-Path $tmp "config\son.toml") -Encoding UTF8 -Value @"
[runtime]
ipc_pipe_name = "$tomlPipe"
ws_host = "127.0.0.1"
ws_port = 18797
[models]
ollama_host = "http://localhost:11434"
main_model = "qwen3.5:4b"
coding_model = "mimo-v2.6:latest"
planner_model = "Qwen3:8b"
vision_model = "qwen3-vl:8b"
embed_model = "nomic-embed-text:latest"
"@
Set-Content -Path (Join-Path $tmp "config\.ipc_session_token") -Encoding UTF8 -NoNewline -Value $tok

$beProc = $null
$uiProc = $null
$report = [ordered]@{
    backend = $BackendExe
    desktop = $DesktopExe
    pipe = $pipeShort
    checks = [ordered]@{}
}

try {
    $bePsi = New-Object System.Diagnostics.ProcessStartInfo
    $bePsi.FileName = $BackendExe
    $bePsi.Arguments = "--root-dir `"$tmp`""
    $bePsi.UseShellExecute = $false
    $bePsi.CreateNoWindow = $true
    $bePsi.Environment["SON_ROOT_DIR"] = $tmp
    $bePsi.Environment["SON_IPC_TOKEN"] = $tok
    $bePsi.Environment["OLLAMA_HOST"] = "http://localhost:11434"
    $beProc = [System.Diagnostics.Process]::Start($bePsi)
    Start-Sleep -Seconds 2

    $uiPsi = New-Object System.Diagnostics.ProcessStartInfo
    $uiPsi.FileName = $DesktopExe
    $uiPsi.UseShellExecute = $false
    $uiPsi.Environment["SON_IPC_PIPE"] = $pipeShort
    $uiPsi.Environment["SON_IPC_TOKEN"] = $tok
    $uiPsi.Environment["SON_ROOT_DIR"] = $tmp
    $uiProc = [System.Diagnostics.Process]::Start($uiPsi)

    $hwnd = [IntPtr]::Zero
    for ($i = 0; $i -lt 50; $i++) {
        $uiProc.Refresh()
        if ($uiProc.MainWindowHandle -ne [IntPtr]::Zero) { $hwnd = $uiProc.MainWindowHandle; break }
        Start-Sleep -Milliseconds 250
    }
    if ($hwnd -eq [IntPtr]::Zero) { throw "WPF MainWindowHandle did not appear." }
    Start-Sleep -Seconds 2
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($hwnd)

    # Navigate to Live Session
    $navLive = Find-ByName $root "Live Session" 10
    if ($null -eq $navLive) { $navLive = Find-ById $root "NavLiveComputer" 5 }
    if ($null -ne $navLive) { Invoke-Btn $navLive }
    Start-Sleep -Milliseconds 900

    # Click Start on Live Session
    $startBtn = Find-ById $root "LiveStartBtn" 8
    if ($null -ne $startBtn) { Invoke-Btn $startBtn; Start-Sleep -Milliseconds 1200 }

    # Verify V8.4 Multi-App controls exist in the real WPF visual tree
    $planBtn = Find-ById $root "MultiAppPlanBtn" 8
    $cancelBtn = Find-ById $root "MultiAppCancelBtn" 5
    $combo = Find-ById $root "MultiAppKindCombo" 5
    $activeAppTxt = Find-ById $root "MultiAppActiveAppText" 5
    $statusTxt = Find-ById $root "MultiAppStatusText" 5

    $report.checks.multi_app_plan_btn_found = ($null -ne $planBtn)
    $report.checks.multi_app_cancel_btn_found = ($null -ne $cancelBtn)
    $report.checks.multi_app_combo_found = ($null -ne $combo)
    $report.checks.multi_app_active_app_value = $(if ($activeAppTxt) { $activeAppTxt.Current.Name } else { "" })
    $report.checks.multi_app_status_value = $(if ($statusTxt) { $statusTxt.Current.Name } else { "" })

    # Scroll slightly down inside Live Session so Multi-App Computer Use card is clearly visible
    if ($null -ne $planBtn) {
        try {
            $sip = $planBtn.GetCurrentPattern([System.Windows.Automation.ScrollItemPattern]::Pattern)
            $sip.ScrollIntoView()
        } catch {}
    }
    Start-Sleep -Milliseconds 600
    Capture-Window $hwnd (Join-Path $OutDir "v84_live_multi_app_dark.png")
    $report.checks.dark_screenshot_saved = Test-Path (Join-Path $OutDir "v84_live_multi_app_dark.png")

    # Toggle theme to Porcelain Light via Settings -> "Select Application Theme" ComboBox
    $navSettings = Find-ByName $root "Settings" 5
    if ($null -ne $navSettings) {
        Invoke-Btn $navSettings
        Start-Sleep -Milliseconds 800
        $themeCombo = Find-ByName $root "Select Application Theme" 6
        if ($null -ne $themeCombo) {
            try { $themeCombo.GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern).Expand() } catch {}
            Start-Sleep -Milliseconds 350
            $lightOpt = Find-ByName $root "Porcelain Light" 5
            if ($null -ne $lightOpt) {
                try { $lightOpt.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select() } catch { try { Invoke-Btn $lightOpt } catch {} }
                Start-Sleep -Milliseconds 500
            }
            try { $themeCombo.GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern).Collapse() } catch {}
        }
        $navLive2 = Find-ByName $root "Live Session" 5
        if ($null -ne $navLive2) { Invoke-Btn $navLive2; Start-Sleep -Milliseconds 800 }
        $planBtn2 = Find-ById $root "MultiAppPlanBtn" 5
        if ($null -ne $planBtn2) {
            try {
                $sip2 = $planBtn2.GetCurrentPattern([System.Windows.Automation.ScrollItemPattern]::Pattern)
                $sip2.ScrollIntoView()
            } catch {}
        }
        Start-Sleep -Milliseconds 600
        Capture-Window $hwnd (Join-Path $OutDir "v84_live_multi_app_light.png")
        $report.checks.light_screenshot_saved = Test-Path (Join-Path $OutDir "v84_live_multi_app_light.png")

        # Restore Obsidian Dark so user preference stays clean
        $navSettings2 = Find-ByName $root "Settings" 5
        if ($null -ne $navSettings2) {
            Invoke-Btn $navSettings2
            Start-Sleep -Milliseconds 600
            $themeCombo2 = Find-ByName $root "Select Application Theme" 6
            if ($null -ne $themeCombo2) {
                try { $themeCombo2.GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern).Expand() } catch {}
                Start-Sleep -Milliseconds 300
                $darkOpt = Find-ByName $root "Obsidian Dark" 5
                if ($null -ne $darkOpt) {
                    try { $darkOpt.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select() } catch { try { Invoke-Btn $darkOpt } catch {} }
                }
                try { $themeCombo2.GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern).Collapse() } catch {}
            }
        }
    }
    $report.ok = $true
} catch {
    $report.ok = $false
    $report.error = $_.Exception.Message
} finally {
    if ($null -ne $uiProc -and -not $uiProc.HasExited) {
        $uiProc.CloseMainWindow() | Out-Null
        if (-not $uiProc.WaitForExit(3000)) { $uiProc.Kill() }
    }
    if ($null -ne $beProc -and -not $beProc.HasExited) {
        $beProc.Kill()
        $beProc.WaitForExit(3000) | Out-Null
    }
    if (Test-Path $tmp) { Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue }
    $report | ConvertTo-Json -Depth 6 | Set-Content -Path (Join-Path $OutDir "v84_wpf_uia_report.json") -Encoding UTF8
    $report | ConvertTo-Json -Depth 6
}
