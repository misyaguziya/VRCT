import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { once } from "node:events";
import { copyFile, mkdir, mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const script = fileURLToPath(new URL("../src-tauri/nsis/target-process.ps1", import.meta.url));

test("dev and installer distinguish colocated copies by executable path", {
    skip: process.platform !== "win32",
}, async () => {
    const root = await mkdtemp(path.join(tmpdir(), "VRCT process scope "));
    const children = [];
    async function start(relativePath) {
        const exe = path.join(root, relativePath);
        await mkdir(path.dirname(exe), { recursive: true });
        await copyFile(path.join(process.env.SystemRoot, "System32", "ping.exe"), exe);
        const child = spawn(exe, ["-t", "127.0.0.1"], { windowsHide: true, stdio: "ignore" });
        const exited = once(child, "exit");
        children.push({ child, exited });
        await once(child, "spawn");
        return { child, exited, exe };
    }
    function run(...args) {
        const result = spawnSync("powershell.exe", [
            "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File", script, ...args,
        ], { windowsHide: true, encoding: "utf8", timeout: 30000 });
        assert.ifError(result.error);
        return result;
    }

    try {
        const ours = await start("worktree/src-tauri/target/debug/VRCT-sidecar.exe");
        const release = await start("worktree/src-tauri/target/release/VRCT-sidecar.exe");
        const staged = await start("worktree/native/target/sidecar-stage/VRCT-sidecar.exe");
        const nested = await start("worktree/other/src-tauri/target/debug/VRCT-sidecar.exe");
        const sibling = await start("worktree-2/src-tauri/target/debug/VRCT-sidecar.exe");
        const installedSidecar = await start("installed/VRCT-sidecar.exe");
        const worktree = path.join(root, "worktree");
        const wrapper = path.join(worktree, "utils", "kill_sidecar.js");
        await mkdir(path.dirname(wrapper), { recursive: true });
        await mkdir(path.join(worktree, "src-tauri", "nsis"), { recursive: true });
        await writeFile(path.join(worktree, "package.json"), JSON.stringify({ type: "module" }));
        await copyFile(new URL("./kill_sidecar.js", import.meta.url), wrapper);
        await copyFile(script, path.join(worktree, "src-tauri", "nsis", "target-process.ps1"));
        const dev = spawnSync(process.execPath, [wrapper], {
            cwd: root, encoding: "utf8", windowsHide: true, timeout: 30000,
        });
        assert.ifError(dev.error);
        assert.equal(dev.status, 0, dev.stderr);
        for (const target of [ours, release, staged]) {
            assert.equal(run("-Mode", "Check", "-ExecutablePath", target.exe).status, 0);
            await target.exited;
        }
        for (const other of [nested, sibling, installedSidecar]) {
            assert.equal(run("-Mode", "Check", "-ExecutablePath", other.exe).status, 2);
        }

        const app = await start("installed/VRCT-fixture.exe");
        const otherApp = await start("portable/VRCT-fixture.exe");
        assert.equal(run("-Mode", "Check", "-ExecutablePath", app.exe).status, 2);
        // A process with no main window stays alive and blocks replacement.
        const blocked = run("-Mode", "Close", "-ExecutablePath", app.exe);
        assert.equal(blocked.status, 1, blocked.stderr);
        assert.equal(run("-Mode", "Check", "-ExecutablePath", app.exe).status, 2);
        app.child.kill();
        await app.exited;
        const close = run("-Mode", "Close", "-ExecutablePath", app.exe);
        assert.equal(close.status, 0, close.stderr);
        assert.equal(otherApp.child.exitCode, null);
        assert.equal(run("-Mode", "Check", "-ExecutablePath", otherApp.exe).status, 2);
        assert.equal(run("-Mode", "Check", "-ExecutablePath", app.exe, "-SidecarPath", installedSidecar.exe).status, 1);
        assert.equal(run("-Mode", "Check", "-ExecutablePath", installedSidecar.exe).status, 2);
    } finally {
        for (const { child } of children) {
            if (child.exitCode === null && child.signalCode === null) child.kill();
        }
        await Promise.allSettled(children.map(({ exited }) => exited));
        await rm(root, { recursive: true, force: true });
    }
});
