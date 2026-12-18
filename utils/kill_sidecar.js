import path from "node:path";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const script = path.join(root, "src-tauri", "nsis", "target-process.ps1");
const result = spawnSync("powershell.exe", [
    "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass",
    "-File", script, "-Worktree", root,
], { stdio: "inherit", windowsHide: true });

if (result.error) console.error(result.error.message);
process.exit(result.status ?? 1);
