import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { once } from "node:events";
import { existsSync } from "node:fs";
import { copyFile, mkdir, mkdtemp, readFile, rm, symlink, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";
import { test } from "node:test";
import { setTimeout as delay } from "node:timers/promises";
import { fileURLToPath } from "node:url";

const script = fileURLToPath(new URL("../src-tauri/nsis/target-process.ps1", import.meta.url));

function run(...args) {
    const result = spawnSync("powershell.exe", [
        "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File", script, ...args,
    ], { windowsHide: true, encoding: "utf8", timeout: 30000 });
    assert.ifError(result.error);
    return result;
}

test("a junction below the selected installation or worktree blocks maintenance", {
    skip: process.platform !== "win32",
}, async t => {
    const root = await mkdtemp(path.join(tmpdir(), "VRCT linked runtime "));
    t.after(() => rm(root, { recursive: true, force: true }));
    const selected = path.join(root, "selected");
    const other = path.join(root, "other");
    await mkdir(selected);
    await mkdir(other);
    const payload = path.join(other, "library.dll");
    await writeFile(payload, "other installation");
    await mkdir(path.join(selected, "_internal"));
    await symlink(other, path.join(selected, "_internal", "speech"), "junction");
    const host = path.join(selected, "fixture-host.exe");
    const check = run("-Mode", "Check", "-ExecutablePath", host);
    assert.equal(check.status, 1, check.stderr);
    assert.match(check.stderr, /linked installation entry/);
    await symlink(other, path.join(selected, "src-tauri"), "junction");
    const dev = run("-Worktree", selected);
    assert.equal(dev.status, 1, dev.stderr);
    assert.match(dev.stderr, /linked installation entry/);
    assert.equal(await readFile(payload, "utf8"), "other installation");
});

test("a locked backend DLL blocks only its own Unicode installation", {
    skip: process.platform !== "win32",
}, async t => {
    const root = await mkdtemp(path.join(tmpdir(), "VRCT runtime lock "));
    t.after(() => rm(root, { recursive: true, force: true }));
    const names = ["Caf\u00e9", "Cafe\u0301"];
    const relative = "_internal.old/llama/backends/fixture.dll";
    for (const name of names) {
        const dll = path.join(root, name, relative);
        await mkdir(path.dirname(dll), { recursive: true });
        await writeFile(dll, "fixture");
    }
    for (const [i, name] of names.entries()) {
        const result = spawnSync("powershell.exe", ["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass",
            "-Command", "$lock = [IO.File]::OpenRead($env:LOCKED_DLL)\n" +
                "try { & $env:TARGET_SCRIPT -Mode Check -ExecutablePath $env:FIXTURE_HOST } finally { $lock.Dispose() }\n" +
                "exit $LASTEXITCODE"], {
            windowsHide: true, encoding: "utf8", timeout: 30000,
            env: { ...process.env, LOCKED_DLL: path.join(root, names[0], relative), TARGET_SCRIPT: script,
                FIXTURE_HOST: path.join(root, name, "runtime-lock-fixture.exe") },
        });
        assert.ifError(result.error);
        assert.equal(result.status, i === 0 ? 1 : 0, result.stderr);
        if (i === 0) assert.match(result.stderr, /fixture\.dll/);
    }
});

test("a leftover inference server delays or blocks only its own installation and is never stopped", {
    skip: process.platform !== "win32",
}, async t => {
    const root = await mkdtemp(path.join(tmpdir(), "VRCT leftover server "));
    t.after(() => rm(root, { recursive: true, force: true }));
    const host = path.join(root, "selected", "leftover-server-fixture.exe");
    for (const relative of ["whisper/whisper-server.exe", "nllb/nllb-server.exe", "nllb/cpu/nllb-server.exe"]) {
        await t.test(relative, async () => {
            const servers = [];
            try {
                for (const folder of ["other", "selected"]) {
                    const exe = path.join(root, folder, "_internal", relative);
                    await mkdir(path.dirname(exe), { recursive: true });
                    await copyFile(path.join(process.env.SystemRoot, "System32", "ping.exe"), exe);
                    const child = spawn(exe, ["-t", "127.0.0.1"], { windowsHide: true, stdio: "ignore" });
                    servers.push({ exe, child, exited: once(child, "exit") });
                    await once(child, "spawn");
                }
                const [other, selected] = servers;
                const blocked = run("-Mode", "Close", "-ExecutablePath", host);
                assert.equal(blocked.status, 1, blocked.stderr);
                // PowerShell wraps long error lines, also inside a path.
                assert.ok(blocked.stderr.replace(/\r?\n/g, "").includes(path.basename(relative)), blocked.stderr);
                assert.equal(selected.child.exitCode, null);
                selected.child.kill();
                await selected.exited;
                // This one exits by itself after about two seconds, within the grace period.
                const waited = spawnSync("powershell.exe", ["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass",
                    "-Command", "$server = Start-Process $env:SERVER_EXE '-n 3 127.0.0.1' -WindowStyle Hidden -PassThru\n" +
                        "& $env:TARGET_SCRIPT -Mode Close -ExecutablePath $env:FIXTURE_HOST\n" +
                        "if ($LASTEXITCODE -eq 0 -and !$server.HasExited) { $server.WaitForExit(); exit 3 }\n" +
                        "exit $LASTEXITCODE"], {
                    windowsHide: true, encoding: "utf8", timeout: 30000,
                    env: { ...process.env, SERVER_EXE: selected.exe, TARGET_SCRIPT: script, FIXTURE_HOST: host },
                });
                assert.ifError(waited.error);
                assert.equal(waited.status, 0, waited.stderr);
                assert.equal(other.child.exitCode, null);
                assert.equal(other.child.signalCode, null);
            } finally {
                for (const { child } of servers) child.kill();
                await Promise.all(servers.map(({ exited }) => exited));
            }
        });
    }
});

test("dev and installer distinguish colocated copies by executable path", {
    skip: process.platform !== "win32",
}, async t => {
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
    try {
        const ours = [], others = [];
        for (const name of ["VRCT.exe", "VRCT-sidecar.exe"]) {
            for (const folder of ["debug", "release"]) ours.push(await start(`worktree/src-tauri/target/${folder}/${name}`));
            for (const root of ["worktree/other", "worktree-2"]) others.push(await start(`${root}/src-tauri/target/debug/${name}`));
            others.push(await start("installed/" + name));
        }
        ours.push(await start("worktree/native/target/sidecar-stage/VRCT-sidecar.exe"));
        const installedSidecar = others.at(-1);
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
        assert.ok(await Promise.race([Promise.all(ours.map(({ exited }) => exited)), delay(10_000, false)]), "one of ours still runs");
        // A stopped copy can be replaced, the others go on running.
        assert.equal(run("-Mode", "Check", "-ExecutablePath", ours[0].exe).status, 0);
        for (const { child } of others) assert.equal(child.exitCode ?? child.signalCode, null);
        for (const other of others.filter(({ exe }) => exe.endsWith("VRCT.exe"))) {
            assert.equal(run("-Mode", "Check", "-ExecutablePath", other.exe).status, 2);
        }

        const app = await start("installed/VRCT-fixture.exe");
        const otherApp = await start("portable/VRCT-fixture.exe");
        assert.equal(run("-Mode", "Check", "-ExecutablePath", app.exe).status, 2);
        const folded = path.join(root, "INSTALLED/vrct-fixture.EXE");
        if (existsSync(folded)) assert.equal(run("-Mode", "Check", "-ExecutablePath", folded).status, 2);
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
        await t.test("a file symlink cannot select the process of another installation", async t => {
            const linked = path.join(root, "VRCT-fixture.exe");
            try {
                await symlink(otherApp.exe, linked, "file");
            } catch (error) {
                if (error.code === "EPERM") return t.skip("account cannot create file symlinks");
                throw error;
            }
            // The file is locked, but the portable process is not ours to close.
            assert.equal(run("-Mode", "Check", "-ExecutablePath", linked).status, 1);
        });
        assert.equal(run("-Mode", "Check", "-ExecutablePath", app.exe, "-SidecarPath", installedSidecar.exe).status, 1);
        assert.equal(run("-Mode", "Check", "-ExecutablePath", installedSidecar.exe).status, 2);

        await t.test("case-sensitive NTFS siblings keep separate processes", async t => {
            const base = path.join(root, "case-sensitive");
            await mkdir(base);
            const enabled = spawnSync("fsutil.exe", ["file", "setCaseSensitiveInfo", base, "enable"], { windowsHide: true });
            if (enabled.status !== 0) return t.skip("volume or account does not support case-sensitive directories");
            const relative = "native/target/sidecar-stage/VRCT-sidecar.exe";
            const selected = await start("case-sensitive/Work/" + relative);
            const neighbor = await start("case-sensitive/work/" + relative);
            assert.equal(run("-Worktree", path.join(base, "Work")).status, 0);
            await selected.exited;
            assert.equal(run("-Mode", "Check", "-ExecutablePath", selected.exe).status, 0);
            assert.equal(run("-Mode", "Check", "-ExecutablePath", neighbor.exe).status, 2);
        });
    } finally {
        for (const { child } of children) {
            if (child.exitCode === null && child.signalCode === null) child.kill();
        }
        await Promise.allSettled(children.map(({ exited }) => exited));
        await rm(root, { recursive: true, force: true });
    }
});

test("the desktop receives WM_CLOSE while the VR panel is the visible window", {
    skip: process.platform !== "win32",
}, async t => {
    const root = await mkdtemp(path.join(tmpdir(), "VRCT window selection "));
    t.after(() => rm(root, { recursive: true, force: true }));
    const exe = path.join(root, "fixture-windows.exe");
    const src = path.join(root, "fixture-windows.cs");
    const result = path.join(root, "closed.txt");
    await writeFile(src, `
using System;
using System.Diagnostics;
using System.Drawing;
using System.IO;
using System.Runtime.InteropServices;
using System.Windows.Forms;
class Fixture {
    [DllImport("user32.dll")]
    static extern bool ShowWindow(IntPtr window, int command);
    [STAThread] static void Main(string[] args) {
        var desktop = new Form { Text = "VRCT" };
        var panel = new Form { Text = "VRCT VR Panel", StartPosition = FormStartPosition.Manual,
            Location = new Point(-30000, -30000) };
        // Both HWNDs exist; only the VR panel is visible to CloseMainWindow().
        var handle = desktop.Handle;
        desktop.FormClosing += (s, e) => { File.WriteAllText(args[0], "desktop"); Environment.Exit(0); };
        panel.FormClosing += (s, e) => { File.WriteAllText(args[0], "panel"); };
        panel.Show();
        // The test runner starts children hidden. Override the initial show
        // state after startup without bringing the offscreen form to the front.
        ShowWindow(panel.Handle, 8 /* SW_SHOWNA */);
        panel.BeginInvoke(new Action(() => Console.WriteLine(Process.GetCurrentProcess().MainWindowTitle)));
        Application.Run();
    }
}`);
    const compiler = path.join(process.env.SystemRoot, "Microsoft.NET/Framework64/v4.0.30319/csc.exe");
    const built = spawnSync(compiler, ["/nologo", "/out:" + exe, "/r:System.Windows.Forms.dll",
        "/r:System.Drawing.dll", src], { windowsHide: true, encoding: "utf8" });
    assert.ifError(built.error);
    assert.equal(built.status, 0, built.stdout + built.stderr);
    const child = spawn(exe, [result], { windowsHide: true, stdio: ["ignore", "pipe", "inherit"] });
    const exited = once(child, "exit");
    try {
        const [title] = await Promise.race([
            once(child.stdout, "data"),
            exited.then(() => { throw new Error("Window fixture exited before startup"); }),
        ]);
        assert.equal(title.toString().trim(), "VRCT VR Panel");
        const close = run("-Mode", "Close", "-ExecutablePath", exe);
        assert.equal(close.status, 0, close.stderr);
        await exited;
        assert.equal(await readFile(result, "utf8"), "desktop");
    } finally {
        if (child.exitCode === null && child.signalCode === null) child.kill();
        await exited;
    }
});
