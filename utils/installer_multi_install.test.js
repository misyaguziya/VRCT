import assert from "node:assert/strict";
import { execFile, spawn, spawnSync } from "node:child_process";
import { randomUUID } from "node:crypto";
import { once } from "node:events";
import { existsSync } from "node:fs";
import { copyFile, link, mkdir, mkdtemp, readFile, readdir, realpath, rename, rm, symlink, writeFile } from "node:fs/promises";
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
    const roaming = path.join(dir, "Roaming");
    const local = path.join(dir, "Local");
    const a = path.join(dir, "registered");
    const b = path.join(dir, "portable");
    const alias = path.join(dir, "junction");
    const payload = path.join(dir, "payload");
    for (const folder of [a, b, menu, desktop, roaming, local, path.join(payload, "_internal")]) await mkdir(folder, { recursive: true });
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
        .replace(/\{\{#each (?:language_files|binaries)\}\}[\s\S]*?\{\{\/each\}\}/g, "")
        .replace(/\{\{#(?:each resources|unless this\.\[0\])\}\}|\{\{\/unless\}\}|\{\{\/each\}\}/g, "")
        .replaceAll("{{@key}}", bundledDll).replaceAll("{{this.[1]}}", "fixture.dll")
        .replace(/\{\{(\w+)\}\}/g, (_, name) => fields[name] ?? "")
        .replaceAll("$SMPROGRAMS", menu).replaceAll("$DESKTOP", desktop)
        .replaceAll("$LOCALAPPDATA", local).replaceAll("$APPDATA", roaming);
    assert.doesNotMatch(source, /com\.vrct\.app|\{\{|\$(?:SMPROGRAMS|DESKTOP)\b/);
    // A per-copy uninstall may unpin its own link. Clearing the shared
    // AppID's destinations would also clear every other copy's Jump List.
    assert.doesNotMatch(template, /ICustomDestinationList::DeleteList|IApplicationDestinations::RemoveAllDestinations/i);
    const script = path.join(dir, "setup.nsi");
    const options = { cwd: dir, windowsHide: true, timeout: 120000 };
    async function compile() {
        await writeFile(script, source);
        await execute(compiler, ["/INPUTCHARSET", "UTF8", "/V1", script], options);
    }
    // Compile the complete production transfer path too. The executable
    // exercised below reads a local ZIP instead of contacting a release host.
    await compile();
    source = source.replace(/  StrCpy \$cmder_dl "https:[\s\S]*?    Delete "\$package_hash_path"\n\n(?=    ; Claim staging)/,
        '  StrCpy $dl_retries 0\n  install_attempt:\n    CopyFiles /SILENT "' + archive + '" "$PLUGINSDIR\\$file_name"\n');
    assert.doesNotMatch(source, /NScurl::http/);
    source = source.replace("  Call WriteInstallerLanguage", [
        '  ${GetOptions} $CMDLINE "/TESTMENU=" $0', '  ${IfNot} ${Errors}', '    StrCpy $AppStartMenuFolder $0',
        '  ${EndIf}', '  Call WriteInstallerLanguage',
    ].join("\n"));
    for (const [checkpoint, flag] of [['  WriteRegStr SHCTX "${MANUPRODUCTKEY}" "" $INSTDIR', "/TESTCLAIM"],
        ['  WriteRegStr SHCTX "${UNINSTKEY}" "DisplayName"', "/TESTINTERRUPT"]]) {
        source = source.replace(checkpoint, ['  ${GetOptions} $CMDLINE "' + flag + '" $0', '  ${IfNot} ${Errors}',
            '    SetErrorLevel 42', '    Quit', '  ${EndIf}', '  ClearErrors', checkpoint].join("\n"));
    }
    source = source.replace("Function un.onInit\n", ['Function un.onInit', '  ${GetOptions} $CMDLINE "/DELETELOCAL" $0',
        '  ${IfNot} ${Errors}', '    StrCpy $DeleteAppDataCheckboxState 1', '  ${EndIf}', ''].join("\n"));
    source = source.replace("Section Uninstall\n", ["Section Uninstall", '  ${GetOptions} $CMDLINE "/PROMPTTEST" $0',
        '  ${IfNot} ${Errors}', '    StrCpy $PassiveMode 0', '  ${EndIf}', ""].join("\n"));
    // Allow a real Cancel response to exit the fixture and clean its plugins
    // without asking a user to dismiss the subsequent failure page.
    source = source.replace('IDOK +2\n      Abort "$(appRunning)"', ["IDOK fixture_close_allowed",
        '      ${GetOptions} $CMDLINE "/PROMPTTEST" $0', '      ${IfNot} ${Errors}', '        SetErrorLevel 0',
        '        Quit', '      ${EndIf}', '      Abort "$(appRunning)"', '      fixture_close_allowed:'].join("\n"));
    source = source.replace("  Call un.LockRegistration", ['  ${GetOptions} $CMDLINE "/RESTARTTEST" $0',
        '  ${IfNot} ${Errors}', '    FileOpen $0 "$EXEDIR\\before-lock" w', "    FileClose $0",
        '    ${DoUntil} ${FileExists} "$EXEDIR\\take-lock"', "      Sleep 50", '    ${Loop}', '  ${EndIf}',
        "  Call un.LockRegistration"].join("\n"));
    // /P skips the unrelated welcome/edition pages. Exercise the actual
    // StartMenu plugin, radio buttons and leave callback on a private desktop.
    source = source.replace("Function InitStartMenuFolder\n", [
        "Function InitStartMenuFolder", '  ${GetOptions} $CMDLINE "/WIZARD" $0',
        '  ${IfNot} ${Errors}', "    StrCpy $PassiveMode 0", '  ${EndIf}', "",
    ].join("\n")).replace("!insertmacro MUI_PAGE_STARTMENU Application",
        "!define MUI_PAGE_CUSTOMFUNCTION_SHOW FixtureMenuShown\n!insertmacro MUI_PAGE_STARTMENU Application")
        .replace('  ${NSD_SetFocus} $R2\n  nsDialogs::Show', [
            '  ${NSD_SetFocus} $R2', "  System::Call 'user32::PostMessageW(p $HWNDPARENT, i ${WM_COMMAND}, p 1, p 0)'", '  nsDialogs::Show',
        ].join("\n"));
    source += [
        "\nFunction FixtureMenuShown", '  ${NSD_GetText} $mui.StartMenuPage.Location $0',
        '  FileOpen $1 "$EXEDIR\\shown-menu.txt" w', '  FileWriteUTF16LE $1 "$0"', "  FileClose $1",
        "  System::Call 'user32::PostMessageW(p $HWNDPARENT, i ${WM_COMMAND}, p 1, p 0)'", "FunctionEnd",
        "Function FixtureWizardDownload", '  ${GetOptions} $CMDLINE "/WIZARD" $0',
        '  ${IfThen} ${Errors} ${|} Return ${|}', "  StrCpy $PassiveMode 1", "  SetSilent silent",
        '  FileOpen $0 "$EXEDIR\\wizard-choice.txt" w', '  FileWrite $0 "$R5|$RemovePreviousPackage"', "  FileClose $0",
        '  ${DoWhile} ${FileExists} "$EXEDIR\\hold-download"', "    Sleep 50", "  ${Loop}", "FunctionEnd",
    ].join("\n");
    source = source.replace("Section Install\n", "Section Install\n  Call FixtureWizardDownload\n");
    // Nobody dismisses the result pages on the private desktop. Return
    // after real rollback or after the final shortcut has been published.
    function exitWizard(code) {
        return ['  ${GetOptions} $CMDLINE "/WIZARD" $0', '  ${IfNot} ${Errors}',
            "    SetErrorLevel " + code, "    Quit", '  ${EndIf}', ""].join("\n");
    }
    source = source.replace('    MessageBox MB_OK|MB_ICONSTOP "Could not download and unpack',
        exitWizard(2) + '    MessageBox MB_OK|MB_ICONSTOP "Could not download and unpack');
    source = source.replace('  ${IfThen} $PassiveMode == 1 ${|} SetAutoClose true ${|}\nSectionEnd',
        exitWizard(0) + '  ${IfThen} $PassiveMode == 1 ${|} SetAutoClose true ${|}\nSectionEnd');
    await compile();
    // A release: the desktop and _internal. Earlier ones also have the sidecar.
    async function pack(version, members = [main, "_internal"]) {
        await writeFile(path.join(payload, "_internal", "version"), version);
        await execute("tar.exe", ["-acf", archive, ...members], { ...options, cwd: payload });
    }
    const withSidecar = [main, "_internal", "VRCT-sidecar.exe"];
    const sidecar = target => path.join(target, "VRCT-sidecar.exe");
    const version = target => readFile(path.join(target, "_internal", "version"), "utf8");
    const desktopLink = path.join(desktop, id + ".lnk");
    const menuLink = path.join(menu, "custom", id + ".lnk");
    const args = { ...options, windowsVerbatimArguments: true };
    async function install(target, flags = [], exe = setup) {
        try {
            await execute(exe, ["/S", ...flags, ...(target ? ["/D=" + target] : [])], args);
        } catch (error) {
            if (existsSync(target ?? b)) error.message += "\nInstalled files: " + (await readdir(target ?? b)).join(", ");
            throw error;
        }
    }
    async function uninstall(target, flags = []) {
        // Launch from outside the target, as the standard NSIS self-copy does.
        const child = path.join(dir, randomUUID() + ".exe");
        await copyFile(path.join(target, "uninstall.exe"), child);
        await execute(child, ["/S", ...flags, "_?=" + target], args);
    }
    async function runBoth(first, second) {
        for (const result of await Promise.allSettled([first, second])) {
            if (result.status === "rejected") throw result.reason;
        }
    }
    function wizard(exe, target, flags = []) {
        return execute("powershell.exe", ["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File",
            path.join(import.meta.dirname, "fixtures", "nsis-wizard.ps1"), exe, target, ...flags], options);
    }
    async function waitForFile(file, process) {
        const deadline = Date.now() + 30000;
        while (!existsSync(file)) {
            assert.ok(Date.now() < deadline, "Timed out waiting for " + file);
            await Promise.race([new Promise(resolve => setTimeout(resolve, 50)),
                process.then(() => { throw new Error("Fixture ended before creating " + file); })]);
        }
    }
    const registration = () => reg(["query", arp, "/v", "InstallLocation"]).stdout;
    await pack("v1");
    await install(a, ["/TESTMENU=custom", "/UILANG=ja"]);
    assert.ok(registration().includes(a));
    const links = [await readFile(menuLink), await readFile(desktopLink)];
    await t.test("nested targets are rejected before creation and existing portable children survive parent maintenance", async () => {
        const viaRuntime = path.join(dir, "runtime junction");
        await symlink(path.join(a, "_internal"), viaRuntime, "junction");
        for (const root of [viaRuntime, ...["_internal.old", ".vrct-update", "weights", "logs", "ime"].map(name => path.join(a, name))]) {
            const target = path.join(root, "never-created", "child");
            await assert.rejects(install(target), { code: 2 });
            assert.equal(existsSync(path.dirname(target)), false);
        }
        // The parent's own staged binaries look like a portable copy.
        const work = path.join(a, ".vrct-update");
        const staged = path.join(work, "new");
        await mkdir(staged, { recursive: true });
        try {
            await writeFile(path.join(work, "VRCT-package-transaction-v1"), "");
            await copyFile(dummy, path.join(staged, main));
            await assert.rejects(install(staged), { code: 2 });
            assert.deepEqual(await readdir(staged), [main]);
        } finally {
            await rm(work, { recursive: true });
        }
        const child = path.join(a, "_internal", "existing portable");
        await mkdir(child);
        await copyFile(dummy, path.join(child, main));
        await writeFile(path.join(child, "config.json"), "portable settings");
        try {
            await assert.rejects(install(a), { code: 2 });
            await assert.rejects(uninstall(a), { code: 2 });
            assert.equal(await readFile(path.join(child, "config.json"), "utf8"), "portable settings");
            assert.ok(existsSync(path.join(child, main)));
            assert.ok(existsSync(path.join(a, main)));
            assert.ok(registration().includes(a));
            assert.deepEqual(await readFile(menuLink), links[0]);
        } finally {
            await rm(child, { recursive: true });
            await rm(viaRuntime);
        }
        const dataChild = path.join(a, "weights", "existing portable");
        await mkdir(dataChild, { recursive: true });
        try {
            await copyFile(dummy, path.join(dataChild, main));
            await assert.rejects(uninstall(a, ["/DELETELOCAL"]), { code: 2 });
            assert.ok(existsSync(path.join(dataChild, main)));
            assert.ok(existsSync(path.join(a, main)));
        } finally {
            await rm(dataChild, { recursive: true });
        }
    });
    await t.test("a nested copy can update and repair, and parent repair preserves its uninstalled settings and models", async () => {
        const child = path.join(a, "_internal", "existing child");
        const config = path.join(child, "config.json");
        const model = path.join(child, "weights", "model");
        await mkdir(path.dirname(model), { recursive: true });
        await copyFile(dummy, path.join(child, main));
        await writeFile(config, "child settings");
        await writeFile(model, "child model");
        await pack("child update");
        await install(child, ["/NS"]);
        assert.equal(await version(child), "child update");
        await rm(path.join(child, "_internal", "version"));
        const childAlias = path.join(dir, "child junction");
        await symlink(child, childAlias, "junction");
        try {
            await install(childAlias, ["/P", "/NS"]);
        } finally {
            await rm(childAlias);
        }
        assert.equal(await version(child), "child update");
        assert.equal(await version(a), "v1");
        assert.ok(registration().includes(a));
        assert.deepEqual(await readFile(menuLink), links[0]);
        // Legacy standalone uninstallers can be present without a local INI.
        await rm(path.join(child, "vrct-maintenance.ini"));
        await uninstall(child);
        assert.equal(existsSync(path.join(child, main)), false);
        assert.equal(existsSync(path.join(child, "uninstall.exe")), false);
        await pack("v1");
        await assert.rejects(install(a), { code: 2 });
        await assert.rejects(uninstall(a), { code: 2 });
        assert.equal(await readFile(config, "utf8"), "child settings");
        assert.equal(await readFile(model, "utf8"), "child model");
        await install(child, ["/NS"]);
        await uninstall(child, ["/DELETELOCAL"]);
        assert.equal(existsSync(child), false);
        await install(a);
        assert.equal(await version(a), "v1");
    });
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
        await t.test("B completes Delete AppData and preserves shared profiles while A displays its close confirmation", async () => {
            for (const profile of [roaming, local]) {
                await mkdir(path.join(profile, id));
                await writeFile(path.join(profile, id, "profile"), "shared");
            }
            await writeFile(path.join(b, "config.json"), "local");
            const uninstaller = path.join(dir, "prompt-uninstaller.exe");
            await copyFile(path.join(a, "uninstall.exe"), uninstaller);
            const prompt = wizard(uninstaller, a, ["-HoldUninstallPrompt"]);
            try {
                await waitForFile(path.join(dir, "prompt-open"), prompt);
                await Promise.race([uninstall(b, ["/DELETELOCAL"]),
                    prompt.then(() => { throw new Error("A's confirmation closed before B finished"); })]);
            } finally {
                await writeFile(path.join(dir, "release-prompt"), "");
                await prompt;
            }
            assert.equal(existsSync(path.join(b, "config.json")), false);
            for (const profile of [roaming, local]) assert.equal(await readFile(path.join(profile, id, "profile"), "utf8"), "shared");
        });
        assert.equal(existsSync(path.join(b, main)), false);
        assert.equal(active.exitCode, null);
        assert.ok(registration().includes(a));
        assert.deepEqual(await readFile(menuLink), links[0]);
    } finally {
        active.kill();
        await exited;
    }
    await t.test("a process started after the first check blocks uninstall under the mutex", async () => {
        const removal = uninstall(a, ["/RESTARTTEST"]).then(() => 0, error => error.code);
        let app, exit;
        try {
            await waitForFile(path.join(dir, "before-lock"), removal);
            app = spawn(path.join(a, main), ["-t", "127.0.0.1"], { windowsHide: true, stdio: "ignore" });
            exit = once(app, "exit");
            await once(app, "spawn");
            await writeFile(path.join(dir, "take-lock"), "");
            assert.equal(await removal, 2);
            assert.equal(app.exitCode, null);
            assert.equal(await version(a), "v1");
            assert.ok(registration().includes(a));
        } finally {
            await writeFile(path.join(dir, "take-lock"), "");
            if (app) { app.kill(); await exit; }
            await removal;
        }
    });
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
    await t.test("the interactive clean update holds its registration and shortcuts through download and failed extraction", async () => {
        const choice = path.join(dir, "wizard-choice.txt");
        const hold = path.join(dir, "hold-download");
        const shownMenu = path.join(dir, "shown-menu.txt");
        const oldUpdater = path.join(a, "update.exe");
        assert.equal(reg(["add", arp, "/v", "DisplayVersion", "/d", "0.9.0", "/f"]).status, 0);
        await writeFile(oldUpdater, "old updater");
        await writeFile(hold, "");
        const update = wizard(setup, a).then(() => 0, error => {
            if (typeof error.code !== "number" || error.stderr) throw error;
            return error.code;
        });
        try {
            await waitForFile(choice, update);
            assert.equal(await readFile(choice, "utf8"), "1|1");
            await install(b);
            assert.ok(registration().includes(a));
            assert.deepEqual(await readFile(menuLink), links[0]);
            assert.deepEqual(await readFile(desktopLink), links[1]);
            await pack("incomplete", ["_internal"]);
        } finally {
            await rm(hold, { force: true });
            await update;
        }
        assert.equal(await update, 2);
        assert.equal(await version(a), "v1");
        await execute(path.join(a, main), ["-n", "1", "127.0.0.1"], options);
        assert.equal(await readFile(oldUpdater, "utf8"), "old updater");
        assert.ok(existsSync(path.join(a, "uninstall.exe")));
        await pack("v1");
        await wizard(setup, a);
        assert.equal(existsSync(oldUpdater), false);
        assert.ok(registration().includes(a));
        assert.deepEqual(await readFile(menuLink), links[0]);
        assert.deepEqual(await readFile(desktopLink), links[1]);
        // Same-version repair: leave the real Start Menu control untouched.
        await wizard(setup, a);
        assert.equal(await readFile(choice, "utf8"), "2|0");
        assert.equal(await readFile(shownMenu, "utf16le"), "custom");
        assert.deepEqual(await readFile(menuLink), links[0]);
    });
    await t.test("an update removes the sidecar of an earlier release, a failed one keeps it, and going back returns it", async () => {
        const old = path.join(dir, "earlier release");
        await mkdir(path.join(old, "_internal"), { recursive: true });
        // Releases before 4.0.0 have no vrct-maintenance.ini or uninstall.exe of this kind.
        await copyFile(dummy, path.join(old, main));
        await copyFile(dummy, sidecar(old));
        for (const [file, text] of [["_internal/old.dll", "old runtime"], ["update.exe", "old updater"],
            ["installer_language.txt", "ja"], ["config.json", "settings"]]) await writeFile(path.join(old, file), text);
        const setupInOld = path.join(old, "VRCT_setup.exe");
        await copyFile(setup, setupInOld);
        await pack("incomplete", ["_internal"]);
        await assert.rejects(install(null, updateFlags, setupInOld));
        assert.ok(existsSync(sidecar(old)));
        assert.equal(await readFile(path.join(old, "_internal", "old.dll"), "utf8"), "old runtime");
        await pack("v2");
        // Its sidecar can outlive the desktop. The update waits, then stops without changing anything.
        const left = spawn(sidecar(old), ["-t", "127.0.0.1"], { windowsHide: true, stdio: "ignore" });
        const ended = once(left, "exit");
        await once(left, "spawn");
        try {
            await assert.rejects(install(null, updateFlags, setupInOld));
            assert.equal(left.exitCode, null);
            assert.equal(await readFile(path.join(old, "_internal", "old.dll"), "utf8"), "old runtime");
        } finally {
            left.kill();
            await ended;
        }
        await install(null, updateFlags, setupInOld);
        assert.equal(await version(old), "v2");
        assert.equal(existsSync(sidecar(old)), false);
        assert.equal(existsSync(path.join(old, "_internal", "old.dll")), false);
        assert.equal(await readFile(path.join(old, "config.json"), "utf8"), "settings");
        await pack("v1", withSidecar);
        await install(old, ["/NS"]);
        assert.equal(await version(old), "v1");
        assert.equal(await readFile(sidecar(old), "utf8"), "fixture sidecar");
        await pack("v2");
        await install(old, ["/NS"]);
        assert.equal(existsSync(sidecar(old)), false);
        // The new ZIP unpacked by hand over an earlier release leaves its sidecar.
        await writeFile(sidecar(old), "left behind");
        await uninstall(old, ["/DELETELOCAL"]);
        assert.deepEqual((await readdir(old)).sort(), ["VRCT_setup.exe", "vrct-maintenance.ini"]);
        assert.ok(registration().includes(a));
        await pack("v1");
    });
    await t.test("Delete AppData also removes config.json.tmp and the settings kept as config.old-1 to 10.json, nothing else does", async () => {
        const target = path.join(dir, "kept settings");
        const setupInTarget = path.join(target, "VRCT_setup.exe");
        await install(target, ["/NS"]);
        await copyFile(setup, setupInTarget);
        const kept = ["config.json", "config.json.tmp", ...Array.from({ length: 10 }, (_, i) => "config.old-" + (i + 1) + ".json")];
        // Names a user can have given, and a config.json that was a folder when it was kept
        const own = ["config.old-mine.json", "config.old-0.json", "config.old-01.json", "config.old-11.json", "config.old-1.json.bak", "config.old.json"];
        const folder = "config.old-2.json";
        const files = [...kept.filter(name => name !== folder), ...own, path.join(folder, "mine.txt")];
        const write = async () => {
            await mkdir(path.join(target, folder), { recursive: true });
            for (const file of files) await writeFile(path.join(target, file), "dummy " + file);
        };
        const same = async (names, after) => {
            for (const file of names) assert.equal(await readFile(path.join(target, file), "utf8"), "dummy " + file, file + " after " + after);
        };
        await write();
        await pack("v2");
        await install(null, updateFlags, setupInTarget);
        assert.equal(await version(target), "v2");
        await same(files, "an update");
        await rm(path.join(target, "_internal", "version")); // back only if the package goes in again
        await install(target, ["/P", "/NS"]);
        assert.equal(await version(target), "v2");
        await same(files, "an install over it");
        await pack("v1", withSidecar);
        await install(target, ["/NS"]);
        assert.equal(await version(target), "v1");
        assert.ok(existsSync(sidecar(target)));
        await same(files, "going back");
        await uninstall(target);
        assert.equal(existsSync(path.join(target, main)), false);
        await same(files, "an uninstall that keeps the data");

        await pack("v1");
        await install(target, ["/NS"]);
        // One in use stops the uninstall, which can be run again
        const held = path.join(target, "config.old-3.json");
        await copyFile(dummy, held);
        const holder = spawn(held, ["-t", "127.0.0.1"], { windowsHide: true, stdio: "ignore" });
        const released = once(holder, "exit");
        await once(holder, "spawn");
        try {
            await assert.rejects(uninstall(target, ["/DELETELOCAL"]), { code: 2 });
            assert.ok(existsSync(path.join(target, "uninstall.exe")));
        } finally {
            holder.kill();
            await released;
        }
        await uninstall(target, ["/DELETELOCAL"]);
        assert.deepEqual((await readdir(target)).sort(), [...own, folder, "VRCT_setup.exe", "vrct-maintenance.ini"].sort());
        await same([...own, path.join(folder, "mine.txt")], "Delete AppData");

        // A folder stays, as one named config.json does, and does not stop the uninstall
        await install(target, ["/NS"]);
        await mkdir(path.join(target, "config.json"));
        await writeFile(path.join(target, "config.json", "mine.txt"), "dummy");
        await uninstall(target, ["/DELETELOCAL"]);
        assert.equal(existsSync(path.join(target, "uninstall.exe")), false);
        assert.equal(await readFile(path.join(target, "config.json", "mine.txt"), "utf8"), "dummy");
        assert.ok(registration().includes(a));
    });
    const linkedDll = path.join(b, "fixture.dll");
    await rm(linkedDll);
    await link(path.join(a, "fixture.dll"), linkedDll);
    await writeFile(linkedDll, "old shared CRT");
    const otherUninstaller = path.join(dir, "other-uninstaller.exe");
    await writeFile(otherUninstaller, "neighbor uninstaller");
    await rm(path.join(b, "uninstall.exe"));
    await link(otherUninstaller, path.join(b, "uninstall.exe"));
    await pack("incomplete", ["_internal"]);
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
        // Earlier uninstallers erased the shared profiles specifically when
        // the registered owner selected Delete AppData.
        await writeFile(path.join(a, "config.json"), "registered settings");
        await runBoth(uninstall(a, ["/DELETELOCAL"]), install(alias));
        assert.equal(existsSync(path.join(a, "config.json")), false);
        for (const profile of [roaming, local]) assert.equal(await readFile(path.join(profile, id, "profile"), "utf8"), "shared");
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
    const product = manufacturer + "\\" + id;
    function value(key, name) {
        const result = reg(["query", key, ...(name ? ["/v", name] : ["/ve"])]);
        assert.equal(result.status, 0, result.stderr);
        return result.stdout.match(/REG_SZ\s+([^\r\n]+)/)[1].trim();
    }
    await t.test("first installs racing for an empty registration publish one consistent owner", async () => {
        const c = path.join(dir, "fresh C");
        const d = path.join(dir, "fresh D");
        assert.equal(reg(["query", arp]).status, 1);
        await runBoth(install(c), install(d));
        const owner = value(product, "");
        assert.ok([c, d].includes(owner));
        assert.equal(value(arp, "InstallLocation"), '"' + owner + '"');
        assert.equal(value(arp, "UninstallString"), '"' + path.join(owner, "uninstall.exe") + '"');
        for (const target of [c, d]) {
            assert.equal(await version(target), "v2");
            await execute(path.join(target, main), ["-n", "1", "127.0.0.1"], options);
        }
        await runBoth(uninstall(c), uninstall(d));
    });
    await t.test("an interrupted first registration reserves its owner and can be repaired or removed", async () => {
        await assert.rejects(install(a, ["/TESTCLAIM"]), { code: 42 });
        assert.equal(value(product, "PendingRegistration"), a);
        assert.equal(reg(["query", arp]).status, 1);
        await install(b);
        assert.equal(reg(["query", arp]).status, 1);
        await uninstall(a);
        assert.equal(reg(["query", product, "/v", "PendingRegistration"]).status, 1);
        await assert.rejects(install(a, ["/TESTINTERRUPT"]), { code: 42 });
        assert.equal(value(product, "PendingRegistration"), a);
        assert.equal(reg(["query", arp, "/v", "UninstallString"]).status, 1);
        await install(b);
        assert.equal(value(product, ""), a);
        assert.equal(reg(["query", arp, "/v", "UninstallString"]).status, 1);
        await install(a);
        assert.equal(value(arp, "UninstallString"), '"' + path.join(a, "uninstall.exe") + '"');
        assert.equal(reg(["query", product, "/v", "PendingRegistration"]).status, 1);
        // The previous build wrote MainBinaryName before UninstallString and
        // had no journal. Recognize that partial registration as A's too.
        assert.equal(reg(["delete", arp, "/v", "UninstallString", "/f"]).status, 0);
        await uninstall(a);
        assert.equal(reg(["query", arp]).status, 1);
        await assert.rejects(install(b, ["/TESTINTERRUPT"]), { code: 42 });
        await uninstall(b);
        assert.equal(reg(["query", arp]).status, 1);
        assert.equal(reg(["query", product, "/v", "PendingRegistration"]).status, 1);
    });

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

test("a failed or interrupted update returns the earlier release with its sidecar", { skip: process.platform !== "win32" }, async t => {
    const dir = await mkdtemp(path.join(tmpdir(), "VRCT sidecar recovery "));
    t.after(() => rm(dir, { recursive: true, force: true }));
    const work = path.join(dir, ".vrct-update");
    const before = { "VRCT-sidecar.exe": "old sidecar", "previous.exe": "old desktop", "update.exe": "old updater", "_internal/version": "old" };
    // Hold update.exe, the last entry to move, so that the swap fails after the sidecar has left.
    const transact = (action, held = "") => execute("powershell.exe", ["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command",
        "$ErrorActionPreference = 'Stop'\nif ($env:HELD) { $lock = [IO.File]::OpenRead($env:HELD) }\n" +
        "try { & $env:SCRIPT -Action $env:ACTION -Root $env:ROOT -MainBinary previous.exe -RemovePrevious } finally { if ($lock) { $lock.Dispose() } }"],
    { windowsHide: true, env: { ...process.env, HELD: held, SCRIPT: path.join(nsis, "package-transaction.ps1"), ACTION: action, ROOT: dir } });
    async function write(root, files) {
        await mkdir(path.join(root, "_internal"), { recursive: true });
        for (const [file, text] of Object.entries(files)) await writeFile(path.join(root, file), text);
    }
    async function isBefore() {
        for (const [file, text] of Object.entries(before)) assert.equal(await readFile(path.join(dir, file), "utf8"), text);
    }
    await write(dir, before);
    const next = { "previous.exe": "new desktop", "uninstall.exe": "new uninstaller", "msvcp140.dll": "new CRT", "_internal/version": "new" };
    await transact("Prepare");
    await write(path.join(work, "new"), next);
    await assert.rejects(transact("Commit", path.join(dir, "update.exe")));
    await isBefore();
    assert.equal(existsSync(path.join(dir, "uninstall.exe")), false);
    // The setup was killed after the sidecar had left.
    await transact("Prepare");
    await writeFile(path.join(work, "pending"), "1|VRCT-sidecar.exe\n0|msvcp140.dll");
    await rename(path.join(dir, "VRCT-sidecar.exe"), path.join(work, "old", "VRCT-sidecar.exe"));
    await writeFile(path.join(dir, "msvcp140.dll"), "new CRT");
    await transact("Recover");
    await isBefore();
    assert.equal(existsSync(path.join(dir, "msvcp140.dll")), false);
    await transact("Prepare");
    await write(path.join(work, "new"), next);
    await transact("Commit");
    assert.deepEqual((await readdir(dir)).sort(), ["_internal", "msvcp140.dll", "previous.exe", "uninstall.exe"]);
    assert.equal(await readFile(path.join(dir, "_internal", "version"), "utf8"), "new");
});
