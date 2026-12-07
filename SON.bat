@echo off
REM ============================================================================
REM SON Desktop Launcher (`SON.bat`)
REM Entry point for end-users on Windows: anchors CWD to the repo root (%~dp0),
REM ensures a native `son-backend.exe` binary is built if missing, and starts
REM the .NET 8 WPF frontend (which auto-spawns and supervises `son-backend.exe`
REM over Named Pipe IPC).
REM ============================================================================
title SON Desktop V4.6 - Native Rust + .NET 8 WPF Personal AI Workspace
cd /d "%~dp0"

echo =================================================================
echo   STARTING SON V4.6 (Native Rust Backend + .NET 8 WPF Workspace)
echo =================================================================
echo.

REM Build the Release backend binary only when no pre-built binary exists yet.
if not exist "target\release\son-backend.exe" if not exist "SON.Desktop\bin\Release\net8.0-windows\son-backend.exe" if not exist "target\debug\son-backend.exe" (
    echo Building Native Rust backend binary...
    cargo build --release --bin son-backend
)

REM Prefer published self-contained build -> Release build -> Debug build -> dotnet run.
if exist "SON.Desktop\bin\Release\net8.0-windows\win-x64\publish\SON.Desktop.exe" (
    start "" "SON.Desktop\bin\Release\net8.0-windows\win-x64\publish\SON.Desktop.exe"
) else if exist "SON.Desktop\bin\Release\net8.0-windows\SON.Desktop.exe" (
    start "" "SON.Desktop\bin\Release\net8.0-windows\SON.Desktop.exe"
) else if exist "SON.Desktop\bin\Debug\net8.0-windows\SON.Desktop.exe" (
    start "" "SON.Desktop\bin\Debug\net8.0-windows\SON.Desktop.exe"
) else (
    echo Building and starting SON Desktop via dotnet...
    dotnet run -c Release --project "SON.Desktop\SON.Desktop.csproj"
)
