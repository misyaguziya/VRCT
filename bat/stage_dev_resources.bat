@echo off
setlocal
pushd "%~dp0.." || exit /b 1
if not exist native\target\resource-stage\_internal (
    echo ERROR: native\target\resource-stage\_internal is missing. Stage the resources first ^(docs\readme_build.md^)
    popd
    exit /b 1
)
robocopy native\target\resource-stage\_internal src-tauri\bin\_internal /MIR /NFL /NDL /NJH /NJS /NP
if errorlevel 8 (
    popd
    exit /b 1
)
popd
exit /b 0
