import path from "path";
import { spawnSync } from "child_process";
import { fileURLToPath } from "url";

// Stop only VRCT-sidecar.exe processes that were started from this repository.
// taskkill /IM VRCT-sidecar.exe kills every copy on the PC, including other
// worktrees and the installed VRCT.
const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");

const script = [
    "$root = [System.IO.Path]::GetFullPath($env:VRCT_REPO_ROOT)",
    "$prefix = $root.TrimEnd('\\') + '\\'",
    "$stopped = 0",
    "Get-CimInstance Win32_Process -Filter \"Name='VRCT-sidecar.exe'\" | ForEach-Object {",
    "    $exePath = $_.ExecutablePath",
    "    if ($exePath -and $exePath.StartsWith($prefix, [System.StringComparison]::OrdinalIgnoreCase)) {",
    "        Write-Output ('stopping ' + $_.ProcessId + ' ' + $exePath)",
    "        Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue",
    "        $stopped++",
    "    }",
    "}",
    "if ($stopped -eq 0) { Write-Output ('no VRCT-sidecar.exe under ' + $root) }",
    "exit 0",
].join("\n");

const result = spawnSync(
    "powershell.exe",
    ["-NoProfile", "-NonInteractive", "-Command", script],
    { stdio: "inherit", env: { ...process.env, VRCT_REPO_ROOT: root } },
);

if (result.error) {
    console.error(result.error.message);
    process.exit(1);
}
process.exit(result.status ?? 1);
