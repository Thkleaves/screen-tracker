@echo off
REM 设置 Visual Studio 2022 环境并启动 Screen Tracker
call "C:\Program Files\Microsoft Visual Studio\18\Community\VC\Auxiliary\Build\vcvars64.bat"
target\x86_64-pc-windows-msvc\release\screen-tracker.exe start %*
