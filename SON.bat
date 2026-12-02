
@echo off
title SON V3 - Native Rust + WPF Personal AI Assistant
cd /d "C:\AI\SON"

echo =================================================================
echo        STARTING SON V3 (Native Rust Backend + .NET 8 WPF)
echo =================================================================
echo.

if exist "SON.Desktop\bin\Release\net8.0-windows\SON.Desktop.exe" (
    start "" "SON.Desktop\bin\Release\net8.0-windows\SON.Desktop.exe"
) else if exist "SON.Desktop\bin\Debug\net8.0-windows\SON.Desktop.exe" (
    start "" "SON.Desktop\bin\Debug\net8.0-windows\SON.Desktop.exe"
) else (
    echo Building and starting SON Desktop via dotnet...
    dotnet run -c Release --project "SON.Desktop\SON.Desktop.csproj"
)
