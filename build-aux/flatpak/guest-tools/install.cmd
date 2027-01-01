@echo off
rem Hostel's guest tools for Windows: WinFsp (shared folder) and the virtio-win
rem drivers and services. Both installers are unchanged.
title Hostel Tools
rem Ask for administrator rights once instead of for every step
net session >nul 2>&1
if errorlevel 1 (
    powershell -NoProfile -Command "Start-Process -Verb RunAs -FilePath '%~f0'"
    exit /b
)
echo Installing WinFsp (shared folder) ...
start "" /wait msiexec /i "%~dp0winfsp.msi" /passive /norestart
rem virtio-win leaves the service of the shared folder switched off. Windows
rem does this at the next sign-in if the installer restarts the computer.
set once=HKLM\Software\Microsoft\Windows\CurrentVersion\RunOnce
reg add %once% /v HostelTools /f /d "cmd /c sc config VirtioFsSvc start= auto & sc start VirtioFsSvc" >nul
echo Installing the virtio-win guest tools ...
start "" /wait "%~dp0virtio-win-guest-tools.exe"
sc config VirtioFsSvc start= auto >nul && reg delete %once% /v HostelTools /f >nul
sc start VirtioFsSvc >nul
