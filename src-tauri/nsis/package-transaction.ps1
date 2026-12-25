# The release ZIP contains the desktop, the CRTs and _internal. Build that
# tree and the uninstaller on the destination volume before swapping. Earlier
# releases and development builds can also contain VRCT-sidecar.exe.
param(
    [Parameter(Mandatory)][ValidateSet('Prepare', 'Commit', 'Recover', 'FinishUninstall')][string] $Action,
    [Parameter(Mandatory)][string] $Root,
    [Parameter(Mandatory)][string] $MainBinary,
    [switch] $RemovePrevious
)
$ErrorActionPreference = 'Stop'
if ($Action -eq 'FinishUninstall') {
    # A parent installation must still recognize this root when its settings,
    # models or other user files survive uninstall. Fail closed on read errors.
    foreach ($entry in [IO.DirectoryInfo]::new($Root).EnumerateFileSystemInfos()) {
        if ($entry.Name -cnotin 'vrct-maintenance.ini', 'uninstall.exe') { return }
    }
    [IO.File]::Delete((Join-Path $Root 'vrct-maintenance.ini'))
    return
}
$work = Join-Path $Root '.vrct-update'
$stage = Join-Path $work 'new'
$backup = Join-Path $work 'old'
$owner = Join-Path $work 'VRCT-package-transaction-v1'
$pending = Join-Path $work 'pending'

$obsolete = @('update.exe', 'installer_language.txt')

function Assert-PackageName([string] $name) {
    if ($name -notin @($MainBinary, 'VRCT-sidecar.exe', '_internal', 'uninstall.exe') -and
        $name -notmatch '^[\w.-]+\.dll$') { throw "Unexpected package entry: $name" }
}

function Move-Entry([string] $from, [string] $to) {
    # Directory.Move also renames files, without copying across volumes or
    # overwriting another entry. Paths are literal (may contain brackets).
    [IO.Directory]::Move($from, $to)
}

function Restore-Package {
    if (![IO.File]::Exists($pending)) { return }
    foreach ($line in [IO.File]::ReadAllLines($pending)) {
        $present, $name = $line.Split('|', 2)
        if ($name -notin $obsolete) { Assert-PackageName $name }
        $saved = Join-Path $backup $name
        $live = Join-Path $Root $name
        if (Test-Path -LiteralPath $saved) {
            if (Test-Path -LiteralPath $live) { Remove-Item -LiteralPath $live -Recurse }
            Move-Entry $saved $live
        } elseif ($present -eq '0' -and (Test-Path -LiteralPath $live)) {
            Remove-Item -LiteralPath $live -Recurse
        }
    }
    [IO.File]::Delete($pending)
}

function Clear-Workspace {
    # Remove the ownership marker last, including when cleanup is interrupted.
    foreach ($entry in [IO.DirectoryInfo]::new($work).EnumerateFileSystemInfos()) {
        if ($entry.Name -ne [IO.Path]::GetFileName($owner)) {
            Remove-Item -LiteralPath $entry.FullName -Recurse
        }
    }
    [IO.File]::Delete($owner)
    [IO.Directory]::Delete($work)
}

# target-process.ps1 checks the workspace for reparse points before this
# script is called, including before recovery on the next installer run.
if (Test-Path -LiteralPath $work) {
    if (![IO.File]::Exists($owner)) {
        if (@([IO.Directory]::GetFileSystemEntries($work)).Count) { throw "Unrecognized workspace: $work" }
        [IO.Directory]::Delete($work)
    } elseif ($Action -ne 'Commit') {
        Restore-Package
        Clear-Workspace
    }
}
if ($Action -eq 'Recover') { return }
if ($Action -eq 'Prepare') {
    $null = [IO.Directory]::CreateDirectory($work)
    [IO.File]::WriteAllText($owner, '')
    $null = [IO.Directory]::CreateDirectory($stage)
    $null = [IO.Directory]::CreateDirectory($backup)
    return
}

foreach ($file in $MainBinary, 'uninstall.exe') {
    if (![IO.File]::Exists((Join-Path $stage $file))) { throw "Incomplete package: $file" }
}
if (![IO.Directory]::Exists((Join-Path $stage '_internal'))) { throw 'Missing package runtime' }
$entries = [IO.Directory]::GetFileSystemEntries($stage)
$names = @(foreach ($entry in $entries) {
    $name = [IO.Path]::GetFileName($entry)
    Assert-PackageName $name
    $name
})
# Nothing starts a sidecar the new package lacks. It leaves with the package it
# belongs to, and comes back with it if this one cannot be published.
if ('VRCT-sidecar.exe' -notin $names) { $names += 'VRCT-sidecar.exe' }
if ($RemovePrevious) { $names += $obsolete }
$manifest = foreach ($name in $names) {
    $live = Join-Path $Root $name
    $exists = Test-Path -LiteralPath $live
    if ($exists -and $name -ne '_internal') {
        $attributes = [IO.File]::GetAttributes($live)
        if ($attributes -band ([IO.FileAttributes]::Directory -bor [IO.FileAttributes]::ReparsePoint)) {
            throw "Expected a local package file: $live"
        }
    }
    "$([int]$exists)|$name"
}
# Publish a complete rollback manifest before the first rename. Recovery is
# repeatable even if interrupted after restoring only some of the entries.
$draft = Join-Path $work 'manifest.tmp'
[IO.File]::WriteAllLines($draft, [string[]]$manifest)
[IO.File]::Move($draft, $pending)
try {
    foreach ($name in $names) {
        $live = Join-Path $Root $name
        if (Test-Path -LiteralPath $live) { Move-Entry $live (Join-Path $backup $name) }
        $staged = Join-Path $stage $name
        if (Test-Path -LiteralPath $staged) { Move-Entry $staged $live }
    }
    [IO.File]::Delete($pending)
} catch {
    Restore-Package
    throw
}
Clear-Workspace
