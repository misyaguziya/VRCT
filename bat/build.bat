@echo off
setlocal
pushd "%~dp0.." || exit /b 1
REM What the Rust backend in VRCT.exe reads: _internal (DLLs, data, models) into src-tauri\bin, where
REM tauri.conf.json takes it (resources bin/_internal). With VRCT_SIDECAR=1 also the backend as an exe,
REM VRCT-sidecar.exe (externalBin bin/VRCT-sidecar in sidecar.conf.json).
REM The DLLs and the data come from native\third_party.toml (fetch-native checks their SHA-256).
if exist src-tauri\bin\_internal\.vrct-dev-placeholder (
    echo Removing the dev-fast placeholder before the production build...
    rmdir /S /Q src-tauri\bin\_internal
    if exist src-tauri\bin\_internal\.vrct-dev-placeholder (
        echo ERROR: could not remove the dev-fast placeholder
        goto failed
    )
)
REM stage-sidecar bundles the Sudachi definitions and notices; the display options fetch the dictionary.
set "VSWHERE=%ProgramFiles(x86)%\Microsoft Visual Studio\Installer\vswhere.exe"
if not exist "%VSWHERE%" goto no_msvc
set "VRCT_VS_DIR="
for /f "usebackq delims=" %%I in (`"%VSWHERE%" -latest -version [17.0^,18.0^) -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath`) do set "VRCT_VS_DIR=%%I"
if not defined VRCT_VS_DIR goto no_msvc
set "PATH=%ProgramFiles(x86)%\Microsoft Visual Studio\Installer;%PATH%"
call "%VRCT_VS_DIR%\Common7\Tools\VsDevCmd.bat" -arch=x64 -host_arch=x64 -vcvars_ver=14.44 -winsdk=10.0.26100.0
if errorlevel 1 goto failed
cd native
if errorlevel 1 goto failed
cargo xtask fetch-native --desktop
if errorlevel 1 goto failed
set "VRCT_STAGE_EXE=--no-exe"
if "%VRCT_SIDECAR%"=="1" (
    set "VRCT_STAGE_EXE=--exe-name VRCT-sidecar-x86_64-pc-windows-msvc.exe"
    cargo build --release -p vrct-backend --no-default-features --bin VRCT-sidecar
    if errorlevel 1 goto failed
)
cargo xtask stage-sidecar --release --out ..\src-tauri\bin %VRCT_STAGE_EXE%
if errorlevel 1 goto failed
popd
endlocal
exit /b 0
:no_msvc
echo ERROR: Visual Studio 2022 with x64 MSVC 14.44 and Windows SDK 10.0.26100.0 is required.
:failed
popd
exit /b 1
