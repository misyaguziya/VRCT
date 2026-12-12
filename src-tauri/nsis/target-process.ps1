# Shared by npm and the installer. Exit 2 means the selected installation is
# running. Other errors must stop the caller before it replaces any files.
[CmdletBinding(DefaultParameterSetName = 'Install')]
param(
    [Parameter(Mandatory, ParameterSetName = 'Install')]
    [ValidateSet('Check', 'Close')]
    [string] $Mode,
    [Parameter(Mandatory, ParameterSetName = 'Install')]
    [string] $ExecutablePath,
    [Parameter(ParameterSetName = 'Install')]
    [string] $SidecarPath,
    [Parameter(Mandatory, ParameterSetName = 'Dev')]
    [string] $Worktree
)

$ErrorActionPreference = 'Stop'
$dev = $PSCmdlet.ParameterSetName -eq 'Dev'
if ($dev) {
    $name = 'VRCT-sidecar'
    # tauri dev's cached externalBin and the real child used by dev-fast.
    $targets = foreach ($dir in 'src-tauri/target/debug', 'src-tauri/target/release', 'native/target/sidecar-stage') {
        [IO.Path]::GetFullPath((Join-Path $Worktree "$dir/$name.exe"))
    }
} else {
    $targets = @([IO.Path]::GetFullPath($ExecutablePath))
    $name = [IO.Path]::GetFileNameWithoutExtension($ExecutablePath)
}
$targetPaths = [Collections.Generic.HashSet[string]]::new([string[]]$targets, [StringComparer]::OrdinalIgnoreCase)
$session = [Diagnostics.Process]::GetCurrentProcess().SessionId

foreach ($candidate in [Diagnostics.Process]::GetProcessesByName($name)) {
    try {
        try {
            # Keep the handle open from identification through exit, so a PID
            # reused between enumeration and shutdown cannot select a new app.
            $null = $candidate.Handle
            if ($candidate.SessionId -ne $session) { continue }
            $imagePath = $candidate.MainModule.FileName
        } catch [ComponentModel.Win32Exception], [InvalidOperationException] {
            continue
        }
        if (!$targetPaths.Contains($imagePath)) { continue }

        if (!$dev -and $Mode -eq 'Check') { exit 2 }
        if (!$candidate.HasExited) {
            if ($dev) {
                try { $candidate.Kill() } catch { if (!$candidate.HasExited) { throw } }
            } else {
                $null = $candidate.CloseMainWindow()
            }
        }
        if (!$candidate.WaitForExit(10000)) { throw "Still running: $imagePath" }
    } finally {
        $candidate.Dispose()
    }
}

# An inaccessible process or a path alias can prevent us identifying the
# owner. A locked target must still block installation, without stopping it.
foreach ($target in $targets) {
    if ([IO.File]::Exists($target)) {
        $file = [IO.File]::Open($target, 'Open', 'Write', 'Read')
        $file.Dispose()
    }
}
if (!$dev) {
    # Legacy servers may outlive the sidecar. Test the files the installer
    # will replace or remove, even when neither root executable exists.
    $root = [IO.Path]::GetDirectoryName($targets[0])
    $runtimeFiles = @(
        if ($SidecarPath -and (Test-Path -LiteralPath $SidecarPath -PathType Leaf)) { $SidecarPath }
        foreach ($tree in '_internal', '_internal.old') {
            foreach ($engine in 'speech', 'llama') {
                $dir = Join-Path $root "$tree\$engine"
                if (Test-Path -LiteralPath $dir -PathType Container) {
                    Get-ChildItem -LiteralPath $dir -File -Force |
                        Where-Object { $_.Extension -in '.exe', '.dll' } |
                        ForEach-Object { $_.FullName }
                }
            }
        }
    )
    # Allow a normally exiting child a single bounded grace period. Never
    # terminate a standalone server or an executable from another install.
    $wait = [Diagnostics.Stopwatch]::StartNew()
    foreach ($target in $runtimeFiles) {
        while ($true) {
            try {
                $file = [IO.File]::Open($target, 'Open', 'Write', 'Read')
                $file.Dispose()
                break
            } catch [IO.FileNotFoundException], [IO.DirectoryNotFoundException] {
                break
            } catch [IO.IOException] {
                if ($wait.ElapsedMilliseconds -ge 5000) { throw }
                Start-Sleep -Milliseconds 200
            }
        }
    }
}
exit 0
