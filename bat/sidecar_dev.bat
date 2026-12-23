@echo off
setlocal
cargo build --release --manifest-path utils\dev_sidecar\Cargo.toml
if errorlevel 1 exit /b 1
if not exist src-tauri\bin mkdir src-tauri\bin
copy /Y utils\dev_sidecar\target\release\VRCT-sidecar-x86_64-pc-windows-msvc.exe src-tauri\bin\VRCT-sidecar-x86_64-pc-windows-msvc.exe
if errorlevel 1 exit /b 1
REM tauri dev does not always re-copy the externalBin from src-tauri\bin\ into
REM its cached build output (src-tauri\target\debug\VRCT-sidecar.exe /
REM target\release\VRCT-sidecar.exe) when the Rust side has no source changes.
REM If a production build (npm run build etc., which drops the real backend
REM into src-tauri\bin\) ever ran before, that exe can stay cached in
REM target\debug, making dev-fast run a stale backend instead of the staged
REM one. Force both cached copies back in sync here.
if exist src-tauri\target\debug\VRCT-sidecar.exe (
    copy /Y utils\dev_sidecar\target\release\VRCT-sidecar-x86_64-pc-windows-msvc.exe src-tauri\target\debug\VRCT-sidecar.exe
    if errorlevel 1 exit /b 1
)
if exist src-tauri\target\release\VRCT-sidecar.exe (
    copy /Y utils\dev_sidecar\target\release\VRCT-sidecar-x86_64-pc-windows-msvc.exe src-tauri\target\release\VRCT-sidecar.exe
    if errorlevel 1 exit /b 1
)
REM tauri.conf.json's resources entry expects the production _internal
REM (bin\_internal). Remove any production payload first so dev-fast cannot
REM leave a stale one behind, and create a marked placeholder: the dev sidecar
REM launches the backend staged in native\target\sidecar-stage, which has its
REM own _internal.
if exist src-tauri\bin\_internal (
    rmdir /S /Q src-tauri\bin\_internal
    if exist src-tauri\bin\_internal (
        echo ERROR: could not remove src-tauri\bin\_internal
        exit /b 1
    )
)
mkdir src-tauri\bin\_internal
if errorlevel 1 exit /b 1
echo VRCT dev-fast placeholder; production builds must run build.bat, build_cuda.bat or build_amd.bat.> src-tauri\bin\_internal\.vrct-dev-placeholder
if errorlevel 1 exit /b 1
REM The combined app runs the backend itself: give it the _internal staged in
REM native\target\sidecar-stage. The sidecar build (VRCT_SIDECAR=1) reads that one
REM through the wrapper and keeps the empty placeholder.
if "%VRCT_SIDECAR%"=="1" goto done
if not exist native\target\sidecar-stage\_internal (
    echo ERROR: native\target\sidecar-stage\_internal is missing. Stage the backend first ^(docs\readme_build.md^)
    exit /b 1
)
robocopy native\target\sidecar-stage\_internal src-tauri\bin\_internal /E /NFL /NDL /NJH /NJS /NP
if errorlevel 8 exit /b 1
:done
echo dev sidecar wrapper installed at src-tauri\bin\VRCT-sidecar-x86_64-pc-windows-msvc.exe
endlocal
REM robocopy leaves 1-7 when it copied something
exit /b 0
