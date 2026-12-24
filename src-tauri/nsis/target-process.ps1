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
    [Parameter(ParameterSetName = 'Install')]
    [switch] $PreserveDictionary,
    [Parameter(ParameterSetName = 'Install')]
    [switch] $RemoveAppData,
    [Parameter(Mandatory, ParameterSetName = 'Dev')]
    [string] $Worktree
)

$ErrorActionPreference = 'Stop'

# A junction below the selected directory can put an explicit Delete, File or
# CopyFile in another installation even when the two root directories differ.
function Assert-LocalEntry([string] $Path, [switch] $Tree) {
    try { $attributes = [IO.File]::GetAttributes($Path) }
    catch [IO.FileNotFoundException], [IO.DirectoryNotFoundException] { return }
    if ($attributes -band [IO.FileAttributes]::ReparsePoint) {
        throw "Refusing to modify a linked installation entry: $Path"
    }
    if (!$Tree -or !($attributes -band [IO.FileAttributes]::Directory)) { return }
    $pending = [Collections.Generic.Stack[IO.DirectoryInfo]]::new()
    $pending.Push([IO.DirectoryInfo]::new($Path))
    while ($pending.Count) {
        foreach ($entry in $pending.Pop().EnumerateFileSystemInfos()) {
            if ($entry.Attributes -band [IO.FileAttributes]::ReparsePoint) {
                throw "Refusing to modify a linked installation entry: $($entry.FullName)"
            }
            if ($entry -is [IO.DirectoryInfo]) {
                $pending.Push($entry)
            } elseif ($entry.Name -in "$name.exe", 'VRCT-sidecar.exe', 'vrct-maintenance.ini', 'VRCT-package-transaction-v1') {
                # Only our own staged/backed-up executables belong under
                # these two exact paths. An installation deeper inside does not.
                $parent = $entry.DirectoryName
                if ($entry.FullName -ceq $transactionMarker) { continue }
                if ($entry.Name -in "$name.exe", 'VRCT-sidecar.exe' -and
                    $parent -cin $transactionPackages -and [IO.File]::Exists($transactionMarker)) { continue }
                throw "The selected installation contains another VRCT placement: $parent"
            }
        }
    }
}

$dev = $PSCmdlet.ParameterSetName -eq 'Dev'
if ($dev) {
    $names = 'VRCT', 'VRCT-sidecar'
    # What tauri dev and tauri build run. The sidecars, tauri dev's cached
    # externalBin and dev-fast's real child, belong to a VRCT_SIDECAR=1 build
    # and outlive a VRCT.exe stopped here.
    $targets = foreach ($file in 'src-tauri/target/debug/VRCT.exe', 'src-tauri/target/release/VRCT.exe',
        'src-tauri/target/debug/VRCT-sidecar.exe', 'src-tauri/target/release/VRCT-sidecar.exe',
        'native/target/sidecar-stage/VRCT-sidecar.exe') {
        $path = $Worktree
        foreach ($part in $file.Split('/')) {
            $path = Join-Path $path $part
            Assert-LocalEntry $path
        }
        [IO.Path]::GetFullPath($path)
    }
} else {
    $targets = @([IO.Path]::GetFullPath($ExecutablePath))
    $names = $name = [IO.Path]::GetFileNameWithoutExtension($ExecutablePath)
    Assert-LocalEntry $targets[0]
    if ($SidecarPath) { Assert-LocalEntry $SidecarPath }
    $root = [IO.Path]::GetDirectoryName($targets[0])
    $transactionMarker = Join-Path $root '.vrct-update\VRCT-package-transaction-v1'
    $transactionPackages = @((Join-Path $root '.vrct-update\new'), (Join-Path $root '.vrct-update\old'))
    foreach ($tree in '_internal', '_internal.old', '.vrct-update') {
        Assert-LocalEntry (Join-Path $root $tree) -Tree
    }
    Assert-LocalEntry (Join-Path $root 'uninstall.exe')
    Assert-LocalEntry (Join-Path $root 'vrct-maintenance.ini')
    foreach ($dll in [IO.Directory]::EnumerateFiles($root, '*.dll')) { Assert-LocalEntry $dll }
    if ($RemoveAppData) {
        foreach ($tree in 'logs', 'weights', 'ime') {
            Assert-LocalEntry (Join-Path $root $tree) -Tree
        }
    }
    # An update may preserve the old dictionary under weights. Normal updates
    # that have no dictionary to migrate leave external model storage alone.
    if ($PreserveDictionary -and ![IO.File]::Exists((Join-Path $root 'weights\sudachi\legacy.dic'))) {
        foreach ($tree in '_internal', '_internal.old') {
            if ([IO.File]::Exists((Join-Path $root "$tree\sudachi\system.dic"))) {
                Assert-LocalEntry (Join-Path $root 'weights')
                Assert-LocalEntry (Join-Path $root 'weights\sudachi')
                break
            }
        }
    }
}
$session = [Diagnostics.Process]::GetCurrentProcess().SessionId
$candidates = @(foreach ($name in $names) { [Diagnostics.Process]::GetProcessesByName($name) })
if ($candidates.Length -gt 0) {
    if (!('Vrct.InstallerTarget' -as [type])) {
        Add-Type -Namespace Vrct -Name InstallerTarget -MemberDefinition @'
[DllImport("kernel32.dll", CharSet = CharSet.Unicode)]
private static extern Microsoft.Win32.SafeHandles.SafeFileHandle CreateFileW(
    string path, uint access, uint share, IntPtr security, uint creation, uint flags, IntPtr template);
[DllImport("kernel32.dll", CharSet = CharSet.Unicode)]
private static extern uint GetFinalPathNameByHandleW(Microsoft.Win32.SafeHandles.SafeFileHandle file,
    System.Text.StringBuilder path, int capacity, uint flags);

// Resolve the spelling on disk, including junctions and 8.3 names. Comparing
// the result ordinally keeps distinct entries in case-sensitive NTFS directories apart.
public static string FinalImagePath(string path) {
    // Open the directory entry itself so a file symlink into another installation
    // does not authorize closing that installation's process.
    const uint openReparsePoint = 0x00200000;
    using (var file = CreateFileW(path, 0, 7, IntPtr.Zero, 3, openReparsePoint, IntPtr.Zero)) {
        if (file.IsInvalid) return null;
        var result = new System.Text.StringBuilder(32768);
        uint length = GetFinalPathNameByHandleW(file, result, result.Capacity, 0);
        return length > 0 && length < result.Capacity ? result.ToString() : null;
    }
}

private delegate bool EnumWindowProc(IntPtr window, IntPtr data);
[DllImport("user32.dll")]
private static extern bool EnumWindows(EnumWindowProc callback, IntPtr data);
[DllImport("user32.dll")]
private static extern uint GetWindowThreadProcessId(IntPtr window, out uint pid);
[DllImport("user32.dll")]
private static extern IntPtr GetWindow(IntPtr window, uint command);
[DllImport("user32.dll", CharSet = CharSet.Unicode)]
private static extern int GetWindowTextW(IntPtr window, System.Text.StringBuilder title, int capacity);
[DllImport("user32.dll")]
private static extern bool IsWindowEnabled(IntPtr window);
[DllImport("user32.dll")]
private static extern bool PostMessageW(IntPtr window, uint message, IntPtr wParam, IntPtr lParam);

public static bool RequestDesktopClose(int pid) {
    // The main window title in tauri.conf.json is stable, also in older releases.
    // Closing the visible offscreen "VRCT VR Panel" leaves the host running.
    IntPtr main = IntPtr.Zero;
    var title = new System.Text.StringBuilder(64);
    bool complete = EnumWindows(delegate(IntPtr window, IntPtr data) {
        uint owner;
        GetWindowThreadProcessId(window, out owner);
        if (owner != pid || GetWindow(window, 4 /* GW_OWNER */) != IntPtr.Zero) return true;
        if (GetWindowTextW(window, title, title.Capacity) == 0 || title.ToString() != "VRCT") return true;
        if (main != IntPtr.Zero) return false; // Ambiguous, leave both windows alone.
        main = window;
        return true;
    }, IntPtr.Zero);
    uint currentOwner;
    return complete && main != IntPtr.Zero && GetWindowThreadProcessId(main, out currentOwner) != 0
        && currentOwner == pid && IsWindowEnabled(main) && PostMessageW(main, 0x0010 /* WM_CLOSE */, IntPtr.Zero, IntPtr.Zero);
}
'@
    }
    $targetPaths = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($target in $targets) {
        $resolved = [Vrct.InstallerTarget]::FinalImagePath($target)
        if ($resolved) { $null = $targetPaths.Add($resolved) }
    }
}

$stopped = 0
foreach ($candidate in $candidates) {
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
        if (!$targetPaths.Contains([Vrct.InstallerTarget]::FinalImagePath($imagePath))) { continue }

        if (!$dev -and $Mode -eq 'Check') { exit 2 }
        $timeout = 10000
        if (!$candidate.HasExited) {
            if ($dev) {
                try { $candidate.Kill() } catch { if (!$candidate.HasExited) { throw } }
            } else {
                # The process may still be creating its main window. Use the
                # same deadline for finding it and completing a graceful exit.
                $timer = [Diagnostics.Stopwatch]::StartNew()
                while (!$candidate.HasExited -and ![Vrct.InstallerTarget]::RequestDesktopClose($candidate.Id)) {
                    if ($timer.ElapsedMilliseconds -ge $timeout) { throw "Could not close the VRCT desktop window: $imagePath" }
                    $null = $candidate.WaitForExit(200)
                }
                $timeout = [Math]::Max(0, $timeout - [int]$timer.ElapsedMilliseconds)
            }
        }
        if (!$candidate.WaitForExit($timeout)) { throw "Still running: $imagePath" }
        if ($dev) {
            Write-Output "Stopped $($candidate.Id) $imagePath"
            $stopped++
        }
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
if ($dev -and $stopped -eq 0) { Write-Output "No VRCT to stop under $Worktree" }
if (!$dev) {
    # Legacy servers may outlive the sidecar. Test the files the installer
    # will replace or remove, even when neither root executable exists.
    $runtimeFiles = @(
        if ([IO.File]::Exists($targets[0])) { $targets[0] }
        $uninstaller = Join-Path $root 'uninstall.exe'
        if ([IO.File]::Exists($uninstaller)) { $uninstaller }
        [IO.Directory]::EnumerateFiles($root, '*.dll')
        if ($SidecarPath -and (Test-Path -LiteralPath $SidecarPath -PathType Leaf)) { $SidecarPath }
        foreach ($tree in '_internal', '_internal.old') {
            foreach ($engine in 'speech', 'llama', 'whisper', 'nllb') {
                $dir = Join-Path $root "$tree\$engine"
                if (Test-Path -LiteralPath $dir -PathType Container) {
                    Get-ChildItem -LiteralPath $dir -File -Force -Recurse |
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
                # A shared writer can still forbid deletion or rename.
                $rights = [Security.AccessControl.FileSystemRights]'WriteData, Delete'
                $file = [IO.FileStream]::new($target, 'Open', $rights, 'Read', 4096, 'None')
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
