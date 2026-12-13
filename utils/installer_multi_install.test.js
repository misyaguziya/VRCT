import assert from "node:assert/strict";
import { execFile, spawn, spawnSync } from "node:child_process";
import { randomUUID } from "node:crypto";
import { once } from "node:events";
import { existsSync } from "node:fs";
import { copyFile, link, mkdir, mkdtemp, readFile, readdir, realpath, rm, symlink, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";

const execute = promisify(execFile);
const nsis = fileURLToPath(new URL("../src-tauri/nsis/", import.meta.url));

test("two independent placements can update, repair and uninstall through NSIS", { skip: process.platform !== "win32" }, async t => {
    const tauri = path.join(process.env.LOCALAPPDATA, "tauri");
    const compiler = process.env.MAKENSIS ?? path.join(tauri, "NSIS-3.13", "makensis.exe");
    const plugins = path.join(tauri, "NSIS-plugins", "nsis_tauri_utils-0.6.1", "Plugins", "x86-unicode");
    if (!existsSync(compiler) || !existsSync(path.join(plugins, "nsis_tauri_utils.dll"))) {
        return t.skip("Tauri NSIS compiler and plugins required");
    }
    const dir = await realpath(await mkdtemp(path.join(tmpdir(), "installer two placements ")));
    t.after(() => rm(dir, { recursive: true, force: true }));
    const id = "PFVRCTTest-" + randomUUID();
    const menu = path.join(dir, "Start Menu");
    const desktop = path.join(dir, "Desktop");
    const a = path.join(dir, "registered");
    const b = path.join(dir, "portable");
    const alias = path.join(dir, "junction");
    const payload = path.join(dir, "payload");
    for (const folder of [a, b, menu, desktop, path.join(payload, "_internal")]) await mkdir(folder, { recursive: true });
    await symlink(b, alias, "junction");

    // The only writable registry keys in this fixture use its fresh product
    // name. Assert both are absent before compiling or executing any setup.
    const manufacturer = "HKCU\\Software\\" + id;
    const arp = "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\" + id;
    function reg(args) {
        const result = spawnSync("reg.exe", [...args, "/reg:64"], { encoding: "utf8", windowsHide: true });
        assert.ifError(result.error);
        return result;
    }
    for (const key of [manufacturer, arp]) {
        assert.equal(reg(["query", key]).status, 1);
        t.after(() => {
            reg(["delete", key, "/f"]);
            assert.equal(reg(["query", key]).status, 1);
        });
    }
    const setup = path.join(dir, "setup.exe");
    const main = id + ".exe";
    const archive = path.join(dir, "payload.zip");
    const dummy = path.join(process.env.SystemRoot, "System32", "ping.exe");
    await copyFile(dummy, path.join(payload, main));
    await writeFile(path.join(payload, "VRCT-sidecar.exe"), "fixture sidecar");
    const bundledDll = path.join(dir, "fixture.dll");
    await writeFile(bundledDll, "new CRT");

    const template = (await readFile(path.join(nsis, "template.nsi"), "utf8")).replace(/\r\n/g, "\n");
    const fields = { manufacturer: id, product_name: id, bundle_id: id, main_binary_name: id, arch: "x64",
        version: "1.0.0", version_with_build: "1.0.0.0", install_mode: "currentUser", allow_downgrades: "true",
        out_file: setup, additional_plugins_path: plugins, estimated_size: "1", compression: "zlib" };
    let source = template.replaceAll("..\\..\\..\\..\\nsis\\", nsis)
        .replace(/\{\{#each languages\}\}[\s\S]*?\{\{\/each\}\}/g, ["English", "Japanese", "Korean", "TradChinese", "SimpChinese"]
            .map(lang => '!insertmacro MUI_LANGUAGE "' + lang + '"').join("\n"))
        .replace(/\{\{#each language_files\}\}[\s\S]*?\{\{\/each\}\}/g, "")
        .replace(/\{\{#(?:each resources|unless this\.\[0\])\}\}|\{\{\/unless\}\}|\{\{\/each\}\}/g, "")
        .replaceAll("{{@key}}", bundledDll).replaceAll("{{this.[1]}}", "fixture.dll")
        .replaceAll("{{#each binaries}}", "").replaceAll("{{this}}", "VRCT-sidecar.exe")
        .replace(/\{\{(\w+)\}\}/g, (_, name) => fields[name] ?? "")
        .replaceAll("$SMPROGRAMS", menu).replaceAll("$DESKTOP", desktop);
    assert.doesNotMatch(source, /com\.vrct\.app|\{\{|\$(?:SMPROGRAMS|DESKTOP)\b/);
    const script = path.join(dir, "setup.nsi");
    const options = { cwd: dir, windowsHide: true, timeout: 120000 };
    async function compile() {
        await writeFile(script, source);
        await execute(compiler, ["/INPUTCHARSET", "UTF8", "/V1", script], options);
    }
    // Compile the complete production transfer path too. The executable
    // exercised below reads a local ZIP instead of contacting a release host.
    await compile();
    source = source.replace(/  StrCpy \$cmder_dl "https:[\s\S]*?    Delete "\$package_hash_path"\r?\n\r?\n    Call CheckInstallProcesses/,
        '  StrCpy $dl_retries 0\n  install_attempt:\n    CopyFiles /SILENT "' + archive +
        '" "$PLUGINSDIR\\$file_name"\n    Call CheckInstallProcesses');
    assert.doesNotMatch(source, /NScurl::http/);
    source = source.replace("  Call WriteInstallerLanguage", '  ${GetOptions} $CMDLINE "/TESTMENU=" $AppStartMenuFolder\n  Call WriteInstallerLanguage');
    await compile();
    async function pack(version, includeSidecar = true) {
        await writeFile(path.join(payload, "_internal", "version"), version);
        const members = [main, "_internal", ...(includeSidecar ? ["VRCT-sidecar.exe"] : [])];
        await execute("tar.exe", ["-acf", archive, ...members], { ...options, cwd: payload });
    }
    const version = target => readFile(path.join(target, "_internal", "version"), "utf8");
    const desktopLink = path.join(desktop, id + ".lnk");
    const menuLink = path.join(menu, "custom", id + ".lnk");
    const args = { ...options, windowsVerbatimArguments: true };
    async function install(target, flags = [], exe = setup) {
        try {
            await execute(exe, ["/S", ...flags, ...(target ? ["/D=" + target] : [])], args);
        } catch (error) {
            error.message += "\nInstalled files: " + (await readdir(target ?? b)).join(", ");
            throw error;
        }
    }
    async function uninstall(target) {
        // Launch from outside the target, as the standard NSIS self-copy does.
        const child = path.join(dir, randomUUID() + ".exe");
        await copyFile(path.join(target, "uninstall.exe"), child);
        await execute(child, ["/S", "_?=" + target], args);
    }
    async function runBoth(first, second) {
        for (const result of await Promise.allSettled([first, second])) {
            if (result.status === "rejected") throw result.reason;
        }
    }
    const registration = () => reg(["query", arp, "/v", "InstallLocation"]).stdout;
    await pack("v1");
    await install(a, ["/TESTMENU=custom", "/UILANG=ja"]);
    assert.ok(registration().includes(a));
    const links = [await readFile(menuLink), await readFile(desktopLink)];
    const inApp = path.join(b, "setup.exe");
    await copyFile(setup, inApp);
    await copyFile(dummy, path.join(b, main));
    const updateFlags = ["/EDITION=cpu", "/CHANNEL=stable", "/UILANG=ko"];
    const active = spawn(path.join(a, main), ["-t", "127.0.0.1"], { windowsHide: true, stdio: "ignore" });
    const exited = once(active, "exit");
    await once(active, "spawn");
    try {
        await install(null, updateFlags, inApp);
        assert.equal(await version(b), "v1");
        await rm(path.join(b, "_internal", "version"));
        await install(alias, ["/P"]);
        assert.equal(await version(b), "v1");
        assert.equal(await version(a), "v1");
        assert.ok(registration().includes(a));
        assert.deepEqual(await readFile(desktopLink), links[1]);
        assert.deepEqual(await readFile(menuLink), links[0]);
        await uninstall(b);
        assert.equal(existsSync(path.join(b, main)), false);
        assert.equal(active.exitCode, null);
        assert.ok(registration().includes(a));
        assert.deepEqual(await readFile(menuLink), links[0]);
    } finally {
        active.kill();
        await exited;
    }
    // A late failure in recursive removal must keep the uninstaller and ARP
    // entry usable, even if the desktop executable has already been removed.
    const lockedFile = path.join(a, "_internal", "version");
    const lock = spawn("powershell.exe", ["-NoProfile", "-NonInteractive", "-Command",
        "$f = [IO.File]::Open($env:FIXTURE_LOCK, 'Open', 'Read', 'ReadWrite'); " +
        "try { [Console]::WriteLine('ready'); [Console]::ReadLine() | Out-Null } finally { $f.Dispose() }"],
    { windowsHide: true, env: { ...process.env, FIXTURE_LOCK: lockedFile }, stdio: ["pipe", "pipe", "inherit"] });
    const released = once(lock, "exit");
    try {
        await Promise.race([once(lock.stdout, "data"), released.then(() => { throw new Error("Failed to lock fixture"); })]);
        await assert.rejects(uninstall(a));
        assert.ok(registration().includes(a));
        assert.ok(existsSync(path.join(a, "uninstall.exe")));
    } finally {
        lock.stdin.end("\n");
        await released;
    }
    await install(a);
    await install(b, ["/NS"]);
    const linkedDll = path.join(b, "fixture.dll");
    await rm(linkedDll);
    await link(path.join(a, "fixture.dll"), linkedDll);
    await writeFile(linkedDll, "old shared CRT");
    const otherUninstaller = path.join(dir, "other-uninstaller.exe");
    await writeFile(otherUninstaller, "neighbor uninstaller");
    await rm(path.join(b, "uninstall.exe"));
    await link(otherUninstaller, path.join(b, "uninstall.exe"));
    await pack("incomplete", false);
    await assert.rejects(install(a));
    assert.equal(await version(a), "v1");
    await pack("v2");
    await install(alias);
    assert.equal(await readFile(otherUninstaller, "utf8"), "neighbor uninstaller");
    assert.equal(await readFile(path.join(a, "fixture.dll"), "utf8"), "old shared CRT");
    assert.equal(await version(a), "v1");
    const neighbor = spawn(path.join(payload, main), ["-t", "127.0.0.1"], { windowsHide: true, stdio: "ignore" });
    const stopped = once(neighbor, "exit");
    await once(neighbor, "spawn");
    try {
        await runBoth(install(a), install(alias));
        assert.equal(await version(a), "v2");
        assert.equal(await version(b), "v2");
        assert.ok(registration().includes(a));
        assert.deepEqual(await readFile(menuLink), links[0]);
        assert.deepEqual(await readFile(desktopLink), links[1]);
        await runBoth(uninstall(a), install(alias));
        assert.equal(existsSync(path.join(a, main)), false);
        assert.equal(existsSync(menuLink), false);
        const owner = reg(["query", arp, "/v", "InstallLocation"]);
        if (owner.status === 0) assert.ok(owner.stdout.includes(b));
        await install(a);
        await runBoth(uninstall(a), uninstall(b));
        assert.equal(reg(["query", arp]).status, 1);
        assert.equal(existsSync(desktopLink), false);
        for (const target of [a, b]) assert.equal(existsSync(path.join(target, main)), false);
        assert.equal(neighbor.exitCode, null);
    } finally {
        neighbor.kill();
        await stopped;
    }
});

test("a partially published package rolls back to its previous files on retry", { skip: process.platform !== "win32" }, async t => {
    const dir = await mkdtemp(path.join(tmpdir(), "VRCT package recovery "));
    t.after(() => rm(dir, { recursive: true, force: true }));
    const work = path.join(dir, ".vrct-update");
    const saved = path.join(work, "old");
    const desktop = "previous.exe";
    async function transact(action) {
        await execute("powershell.exe", ["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File",
            path.join(nsis, "package-transaction.ps1"), "-Action", action, "-Root", dir, "-MainBinary", desktop],
        { windowsHide: true });
    }
    await transact("Prepare");
    await writeFile(path.join(work, "pending"), "1|" + desktop + "\n1|_internal\n0|fixture.dll\n1|VRCT-sidecar.exe");
    await writeFile(path.join(saved, desktop), "old desktop");
    await writeFile(path.join(dir, desktop), "new desktop");
    await mkdir(path.join(saved, "_internal"));
    await writeFile(path.join(saved, "_internal", "version"), "old runtime");
    await writeFile(path.join(dir, "fixture.dll"), "new DLL");
    await writeFile(path.join(dir, "VRCT-sidecar.exe"), "untouched sidecar");
    await transact("Recover");
    await transact("Recover");
    assert.equal(await readFile(path.join(dir, desktop), "utf8"), "old desktop");
    assert.equal(await readFile(path.join(dir, "_internal", "version"), "utf8"), "old runtime");
    assert.equal(await readFile(path.join(dir, "VRCT-sidecar.exe"), "utf8"), "untouched sidecar");
    assert.equal(existsSync(path.join(dir, "fixture.dll")), false);
    assert.equal(existsSync(work), false);
});
