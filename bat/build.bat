@echo off
setlocal
pushd "%~dp0.." || exit /b 1
REM The Rust backend: VRCT-sidecar.exe and _internal (DLLs, data, models) into
REM src-tauri\bin, where tauri.conf.json takes them (externalBin bin/VRCT-sidecar, resources bin/_internal).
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
powershell.exe -NoProfile -ExecutionPolicy Bypass -File ..\bat\build-inference.ps1 -Work third_party\.cache\source-build
if errorlevel 1 goto failed
cargo build --release -p vrct-backend --no-default-features --bin VRCT-sidecar
if errorlevel 1 goto failed
cargo xtask stage-sidecar --release --out ..\src-tauri\bin --exe-name VRCT-sidecar-x86_64-pc-windows-msvc.exe
if errorlevel 1 goto failed
popd
endlocal
exit /b 0
:no_msvc
echo ERROR: Visual Studio 2022 with x64 MSVC 14.44 and Windows SDK 10.0.26100.0 is required.
:failed
popd
exit /b 1
