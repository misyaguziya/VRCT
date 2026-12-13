import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { once } from "node:events";
import { existsSync } from "node:fs";
import { copyFile, mkdir, mkdtemp, readFile, realpath, rm, symlink, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const nsis = fileURLToPath(new URL("../src-tauri/nsis/", import.meta.url));

test("installer scopes maintenance and preflights the selected runtime", { skip: process.platform !== "win32" }, async t => {
    const bundled = path.join(process.env.LOCALAPPDATA, "tauri", "NSIS-3.13", "makensis.exe");
    const compiler = process.env.MAKENSIS ?? (existsSync(bundled) ? bundled : "makensis.exe");
    if (spawnSync(compiler, ["/VERSION"], { windowsHide: true }).error?.code === "ENOENT") {
        return t.skip("makensis is required");
    }
    const dir = await mkdtemp(path.join(tmpdir(), "VRCT maintenance "));
    t.after(() => rm(dir, { recursive: true, force: true }));
    const a = path.join(dir, "registered A");
    const b = path.join(dir, "portable B");
    for (const target of [a, b]) {
        await mkdir(target);
        await writeFile(path.join(target, "app.exe"), "fixture");
        await writeFile(path.join(target, "uninstall.exe"), "fixture");
    }
    const template = await readFile(path.join(nsis, "template.nsi"), "utf8");
    assert.match(template, /!insertmacro MUI_PAGE_DIRECTORY[\s\S]*?Page custom PageReinstall PageLeaveReinstall[\s\S]*?!insertmacro MUI_PAGE_INSTFILES/);
    assert.match(template, /Function PageReinstall\s+Call FindMaintenanceRegistration\s+\$\{IfThen\} \$R7 == "" \$\{\|\} Abort/);
    assert.match(template, /Section Uninstall\s+!insertmacro CheckIfAppIsRunning "" "un\."/);
    assert.match(template, /Call un\.MatchNsisRegistration\s+\$\{If\} \$MatchesInstallDirectory == 1[\s\S]*?DeleteRegKey SHCTX "\$\{UNINSTKEY\}"/);
    const guard = template.match(/^!macro RunTargetProcess mode[\s\S]*?^Function CheckInstallProcesses[\s\S]*?^FunctionEnd/m)[0]
        .replace("..\\..\\..\\..\\nsis\\target-process.ps1", path.join(nsis, "target-process.ps1"));
    const registryFunctions = template.match(/^!macro MaintenanceDirectoryFunctions[\s\S]*?^!insertmacro MaintenanceDirectoryFunctions "un\."/m)[0];
    const shortcutFunctions = template.match(/^!macro ShortcutTargetFunction[\s\S]*?^!insertmacro ShortcutTargetFunction "un\."/m)[0];
    const functions = [registryFunctions, shortcutFunctions, ...["RestorePreviousInstallLocation", "FindMaintenanceRegistration", "MatchMsiProduct",
        "PreserveDictionary", "PageLeaveReinstall", "InheritInstalledEdition", "RegisterInstallation", "WriteOwnedRegistration",
        "CreateOwnedShortcut", "un.RemoveOwnedShortcut", "un.onInit"].map(name =>
        template.match(new RegExp("^Function " + name + "\\r?\\n[\\s\\S]*?^FunctionEnd", "m"))[0])].map(source => {
        // Substitute only the registry storage. Each key gets its own INI section.
        return source.replace(/ReadRegStr (\$\w+) (?:SHCTX|HKLM|HKCU) /g, 'ReadINIStr $1 "${REGFILE}" ')
            .replace(/WriteReg(?:Str|DWORD) (?:SHCTX|HKCU) /g, 'WriteINIStr "${REGFILE}" ')
            .replace('EnumRegValue $0 SHCTX "${UNINSTKEY}" 0', 'ReadINIStr $0 "${REGFILE}" "${UNINSTKEY}" "UninstallString"')
            .replace(/^  System::Call 'msi::MsiGetProductInfoW\(.*$/m,
                '  ReadINIStr $0 "${REGFILE}" "msi" "$R6"\n  StrCpy $1 0')
            .replace(/EnumRegKey (\$\w+) HKLM ("[^"]+") (\$\w+)/g, 'ReadINIStr $1 "${REGFILE}" $2 $3')
            .replaceAll('"${MANUPRODUCTKEY}" ""', '"${MANUPRODUCTKEY}" "default"');
    });
    const hive = "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall";
    const reg = path.join(dir, "registry.ini");
    async function register(msiPath, nsisPath = a, commandDir = nsisPath) {
        const ini = ["[manufacturer's registry]", "default=" + nsisPath, "[uninstall]", 'UninstallString="' + commandDir + '\\uninstall.exe"',
            "[msi]", "second=" + msiPath,
            "[" + hive + "]", "0=first", "1=second", "[" + hive + "\\first]", "DisplayName=Fixture",
            "Publisher=Test", "UninstallString=other", "[" + hive + "\\second]", "DisplayName=Fixture",
            "Publisher=Test", "UninstallString=msiexec.exe /x dummy", "InstallLocation=" + msiPath];
        await writeFile(reg, "\ufeff" + ini.join("\r\n"), "utf16le");
    }
    const fixture = [
        "Unicode true", "RequestExecutionLevel user", "SilentUnInstall silent", 'Name "Maintenance test"', 'OutFile "portable B\\setup.exe"',
        "!include MUI2.nsh", "!include FileFunc.nsh", "!include StrFunc.nsh", "!include Win\\COM.nsh", "${StrLoc}",
        "!insertmacro MUI_PAGE_INSTFILES",
        ...["English", "Japanese", "Korean", "TradChinese", "SimpChinese"].map(lang => '!insertmacro MUI_LANGUAGE "' + lang + '"'),
        '!define REGFILE "' + reg + '"', "!define MANUPRODUCTKEY \"manufacturer's registry\"", '!define UNINSTKEY "uninstall"',
        '!define PRODUCTNAME "Fixture"', '!define MANUFACTURER "Test"', '!define MAINBINARYNAME "app"',
        'LangString unableToUninstall 1033 "Could not uninstall"', "Var RegisteredDirectory",
        "Var PassiveMode", "Var DeleteAppDataCheckboxState", "Var MatchesInstallDirectory", '!define INSTALLMODE "currentUser"',
        "Var SelectedInstallPath", "Var InstallDirectoryHandle", "Var CreatedInstallDirectory", "Var SelectedEdition", "Var DestinationShortcut",
        '!define BUNDLEID "VRCT.fixture.' + process.pid + '"', '!define ESTIMATEDSIZE "1"', '!define VERSION "1.0.0"',
        "!macro SetLnkAppUserModelId shortcut", "!macroend",
        "!macro SetContext", "!macroend", "!macro UnpinShortcut link", "!macroend", '!define DISPLAYLANGUAGESELECTOR "true"',
        '!include "' + path.join(nsis, "ui-language.nsh") + '"',
        ...["appRunningOkKill", "appRunning", "failedToKillApp"].map(key => 'LangString ' + key + ' 1033 "' + key + '"'),
        guard, ...functions,
        "Function .onInit", "Call SelectInstallerLanguage", '${If} $INSTDIR == ""', 'StrCpy $INSTDIR "$EXEDIR\\default"',
        "Call RestorePreviousInstallLocation", "${EndIf}", "FunctionEnd",
        "Section", 'WriteUninstaller "$EXEDIR\\fixture-uninstaller.exe"', "Call PinInstallDirectory", "Call FindMaintenanceRegistration",
        '${GetOptions} $CMDLINE "/EDITION=" $SelectedEdition', "Call InheritInstalledEdition",
        'FileOpen $0 "$EXEDIR\\edition.txt" w', 'FileWrite $0 "$SelectedEdition"', "FileClose $0",
        '${GetOptions} $CMDLINE "/REGISTER" $0', "${IfNot} ${Errors}", "Call RegisterInstallation", "${EndIf}",
        '${GetOptions} $CMDLINE "/SHORTCUT" $0', "${IfNot} ${Errors}", 'StrCpy $DestinationShortcut "$EXEDIR\\shared.lnk"',
        "Call CreateOwnedShortcut", "${EndIf}",
        '${GetOptions} $CMDLINE "/SWAP" $0', "${IfNot} ${Errors}",
        'System::Call \'kernel32::RemoveDirectoryW(w "$SelectedInstallPath") i.r0\'', 'StrCmp $0 0 0 +2', 'Abort', 'ClearErrors',
        'Rename "$EXEDIR\\..\\next-junction" "$SelectedInstallPath"', "IfErrors 0 +2", "Abort",
        "Call CheckInstallProcesses", 'Delete "$INSTDIR\\payload.txt"', "${EndIf}",
        '${GetOptions} $CMDLINE "/LINKS" $0', "${IfNot} ${Errors}",
        'CreateShortcut "$INSTDIR\\owned.lnk" "$INSTDIR\\app.exe"',
        'CreateShortcut "$INSTDIR\\other.lnk" "$EXEDIR\\app.exe"', "${EndIf}",
        // Simulate a user choosing another directory, then navigating forward again.
        '${GetOptions} $CMDLINE "/PICK" $0', "${IfNot} ${Errors}", "StrCpy $INSTDIR $EXEDIR",
        "Call PinInstallDirectory", "Call FindMaintenanceRegistration", "${EndIf}",
        // Force a stale page selection through the real leave callback.
        '${GetOptions} $CMDLINE "/STALE" $0', "${IfNot} ${Errors}", "StrCpy $INSTDIR $EXEDIR",
        "StrCpy $R5 2", "StrCpy $R2 0", "Call PageLeaveReinstall", "${EndIf}",
        '${GetOptions} $CMDLINE "/MAINTAIN" $0', "${IfNot} ${Errors}",
        "StrCpy $R5 2", "StrCpy $R2 0", "Call PageLeaveReinstall", "${EndIf}",
        '${GetOptions} $CMDLINE "/APPLY" $0', "${IfNot} ${Errors}", "Call CheckInstallProcesses",
        'Delete "$INSTDIR\\payload.txt"', "${EndIf}",
        'FileOpen $0 "$EXEDIR\\selection.txt" w', 'FileWriteUTF16LE $0 "$INSTDIR|$R7"', "FileClose $0", "SectionEnd",
        "Section Uninstall", "Call un.MatchNsisRegistration", 'FileOpen $0 "$INSTDIR\\owns-registration.txt" w',
        'FileWrite $0 "$MatchesInstallDirectory"', "FileClose $0", '!insertmacro CheckIfAppIsRunning "" "un."',
        'Push "$INSTDIR\\owned.lnk"', "Call un.RemoveOwnedShortcut", 'Push "$INSTDIR\\other.lnk"', "Call un.RemoveOwnedShortcut",
        'Delete "$INSTDIR\\app.exe"',
        'Delete "$INSTDIR\\payload.txt"', 'FileOpen $0 "$INSTDIR\\uninstall-language.txt" w',
        'FileWrite $0 "$(AppLocale)"', "FileClose $0", "SectionEnd",
    ].join("\n");
    await writeFile(path.join(dir, "test.nsi"), fixture);
    const built = spawnSync(compiler, ["/INPUTCHARSET", "UTF8", "/V2", "test.nsi"], { cwd: dir, encoding: "utf8", windowsHide: true });
    assert.ifError(built.error);
    assert.equal(built.status, 0, built.stdout + built.stderr);
    const setup = path.join(b, "setup.exe");
    function run(args, exe = setup) {
        // NSIS consumes /D= and all remaining text as an unquoted directory.
        const result = spawnSync(exe, ["/S", ...args], {
            argv0: '"' + exe + '"', windowsVerbatimArguments: true, windowsHide: true, timeout: 30000,
        });
        assert.ifError(result.error);
        return result.status;
    }
    async function check(args, folder, kind) {
        assert.equal(run(args), 0);
        assert.equal(await readFile(path.join(b, "selection.txt"), "utf16le"), folder + "|" + kind);
    }
    await t.test("registration, directory changes and in-app updates", async () => {
        await register("");
        await check([], a, "nsis");
        await check(["/D=" + b], b, "");
        await check(["/PICK"], b, "");
        await check(["/EDITION=cpu", "/CHANNEL=stable"], b, "");
        await check(["/EDITION=cpu", "/CHANNEL=stable", "/D=" + a], a, "nsis");
        assert.notEqual(run(["/STALE"]), 0);
        assert.equal(await readFile(path.join(a, "app.exe"), "utf8"), "fixture");
        assert.equal(await readFile(path.join(b, "app.exe"), "utf8"), "fixture");
        await register(b);
        await check([], a, "nsis");
        await check(["/D=" + b], b, "wix");
    });
    await t.test("Unicode-equivalent NTFS names cannot select another registration", async () => {
        const composed = path.join(dir, "Caf\u00e9");
        const decomposed = path.join(dir, "Cafe\u0301");
        await mkdir(composed);
        await mkdir(decomposed);
        await register(composed + "\\", composed);
        await check(["/D=" + composed], composed, "wix");
        await check(["/D=" + decomposed], decomposed, "");
        await register("", decomposed, composed);
        await check(["/D=" + decomposed], decomposed, "");
        await check([], path.join(b, "default"), "");
    });
    await t.test("an update can create or refresh its own registration and preserves the other copy's entry", async () => {
        await writeFile(reg, "\ufeff[manufacturer's registry]\r\ndefault=" + b, "utf16le");
        assert.equal(run(["/REGISTER", "/D=" + a]), 0);
        const registered = await readFile(reg, "utf16le");
        assert.ok(registered.includes("default=" + a));
        assert.ok(registered.includes(a + "\\uninstall.exe"));
        assert.equal(run(["/REGISTER", "/D=" + b]), 0);
        assert.equal(await readFile(reg, "utf16le"), registered);
        await register("");
        assert.equal(run(["/REGISTER", "/D=" + a]), 0);
        assert.ok((await readFile(reg, "utf16le")).includes("DisplayVersion=1.0.0"));
    });
    await t.test("shortcut creation respects /NS and the existing link target", async () => {
        const link = path.join(b, "shared.lnk");
        assert.equal(run(["/SHORTCUT", "/NS", "/D=" + a]), 0);
        assert.equal(existsSync(link), false);
        assert.equal(run(["/SHORTCUT", "/D=" + a]), 0);
        const previous = await readFile(link);
        assert.equal(run(["/SHORTCUT", "/D=" + b]), 0);
        assert.deepEqual(await readFile(link), previous);
    });
    await t.test("a switched destination junction aborts before maintenance can touch either copy", async () => {
        const alias = path.join(dir, "selected junction");
        await symlink(a, alias, "junction");
        await symlink(b, path.join(dir, "next-junction"), "junction");
        for (const folder of [a, b]) await writeFile(path.join(folder, "payload.txt"), "preserve");
        await check(["/D=" + alias], a, "nsis");
        assert.notEqual(run(["/SWAP", "/D=" + alias]), 0);
        assert.equal(await realpath(alias), await realpath(b));
        for (const folder of [a, b]) assert.equal(await readFile(path.join(folder, "payload.txt"), "utf8"), "preserve");
    });
    await t.test("unattended edition selection uses the chosen runtime unless an edition was supplied", async () => {
        const target = path.join(dir, "edition");
        const runtime = path.join(target, "_internal");
        await mkdir(path.join(runtime, "ct2-rocm"), { recursive: true });
        async function edition(flags, expected) {
            assert.equal(run([...flags, "/D=" + target]), 0);
            assert.equal(await readFile(path.join(b, "edition.txt"), "utf8"), expected);
        }
        await edition([], "cpu");
        await writeFile(path.join(runtime, "cublas64_12.dll"), "cuda");
        await edition(["/P"], "gpu");
        await writeFile(path.join(runtime, "ct2-rocm", "ctranslate2.dll"), "amd");
        await edition([], "amd");
        await edition(["/P", "/EDITION=cpu"], "cpu");
    });
    await t.test("verification and extraction use the same setup-private download directory", () => {
        assert.doesNotMatch(template, /\$TEMP\\\$file_name/);
        for (const name of ["", ".p0", ".p1", ".p2", ".p3", ".sha256"]) {
            assert.ok(template.includes('"$PLUGINSDIR\\$file_name' + name + '"'));
        }
        assert.match(template, /NScurl::sha256 -file "\$PLUGINSDIR\\\$file_name"/);
        assert.match(template, /tar\.exe" -xvf "\$PLUGINSDIR\\\$file_name"/);
    });
    async function withServer(relative, check) {
        const exe = path.join(b, relative);
        await mkdir(path.dirname(exe), { recursive: true });
        await copyFile(path.join(process.env.SystemRoot, "System32", "ping.exe"), exe);
        const child = spawn(exe, ["-t", "127.0.0.1"], { windowsHide: true, stdio: "ignore" });
        const exited = once(child, "exit");
        await once(child, "spawn");
        try {
            await check();
            assert.equal(child.exitCode, null);
        } finally {
            child.kill();
            await exited;
        }
    }
    await t.test("live inference servers block replacement and removal before any file is deleted", async () => {
        await register("");
        const payload = path.join(b, "payload.txt");
        await writeFile(payload, "preserve");
        await writeFile(path.join(a, "payload.txt"), "replace");
        await withServer("_internal/llama/llama-server.exe", async () => {
            await register("", b);
            await mkdir(path.join(b, "_internal/sudachi"));
            await writeFile(path.join(b, "_internal/sudachi/system.dic"), "dictionary");
            assert.notEqual(run(["/MAINTAIN", "/D=" + b]), 0);
            assert.equal(existsSync(path.join(b, "weights/sudachi/legacy.dic")), false);
            assert.equal(await readFile(path.join(b, "app.exe"), "utf8"), "fixture");
            assert.notEqual(run(["/APPLY", "/D=" + b]), 0);
            assert.equal(await readFile(payload, "utf8"), "preserve");
            assert.equal(run(["/APPLY", "/D=" + a]), 0);
            assert.equal(existsSync(path.join(a, "payload.txt")), false);
        });
        await rm(path.join(b, "app.exe"));
        const uninstaller = path.join(b, "fixture-uninstaller.exe");
        await withServer("_internal.old/speech/speech.exe", async () => {
            assert.notEqual(run(["_?=" + b], uninstaller), 0);
            assert.equal(await readFile(payload, "utf8"), "preserve");
        });
        await register("");
        assert.equal(run(["_?=" + b], uninstaller), 0);
        assert.equal(await readFile(path.join(b, "owns-registration.txt"), "utf8"), "0");
        assert.equal(existsSync(payload), false);
        await register("");
        assert.equal(run(["/MAINTAIN", "/D=" + a]), 0);
        assert.equal(existsSync(path.join(a, "app.exe")), false);
        assert.equal(await readFile(path.join(a, "owns-registration.txt"), "utf8"), "1");
    });
    await t.test("a failed dictionary migration leaves the old installation intact", async () => {
        const target = path.join(dir, "migration");
        await mkdir(path.join(target, "_internal/sudachi"), { recursive: true });
        await writeFile(path.join(target, "_internal/sudachi/system.dic"), "dictionary");
        await writeFile(path.join(target, "weights"), "blocks directory creation");
        for (const file of ["app.exe", "uninstall.exe"]) await writeFile(path.join(target, file), "fixture");
        await register("", target);
        assert.notEqual(run(["/MAINTAIN", "/D=" + target]), 0);
        assert.equal(await readFile(path.join(target, "app.exe"), "utf8"), "fixture");
        assert.equal(await readFile(path.join(target, "_internal/sudachi/system.dic"), "utf8"), "dictionary");
    });
    await t.test("uninstall removes only shortcuts targeting the selected copy", async () => {
        await register("", b);
        for (const target of [a, b]) await writeFile(path.join(target, "app.exe"), "fixture");
        assert.equal(run(["/LINKS", "/D=" + a]), 0);
        for (const link of ["owned.lnk", "other.lnk"]) assert.ok(existsSync(path.join(a, link)));
        assert.equal(run(["_?=" + a], path.join(b, "fixture-uninstaller.exe")), 0);
        assert.equal(existsSync(path.join(a, "owned.lnk")), false);
        assert.ok(existsSync(path.join(a, "other.lnk")));
        assert.equal(await readFile(path.join(b, "app.exe"), "utf8"), "fixture");
    });
    await t.test("a DLL still in use blocks an orphan-only installation", async () => {
        const dll = path.join(b, "_internal", "llama", "backends", "fixture.dll");
        await mkdir(path.dirname(dll), { recursive: true });
        await writeFile(dll, "library");
        const ps = spawnSync("powershell.exe", ["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass",
            "-Command", [
                "$lock = [IO.File]::OpenRead($env:FIXTURE_DLL)",
                "try { & $env:TARGET_SCRIPT -Mode Check -ExecutablePath $env:FIXTURE_HOST } finally { $lock.Dispose() }",
                "exit $LASTEXITCODE",
            ].join("\n")], {
            windowsHide: true, timeout: 30000, encoding: "utf8",
            env: { ...process.env, FIXTURE_DLL: dll, FIXTURE_HOST: path.join(b, "app.exe"),
                TARGET_SCRIPT: path.join(nsis, "target-process.ps1") },
        });
        assert.ifError(ps.error);
        assert.equal(ps.status, 1, ps.stderr);
        assert.match(ps.stderr, /fixture\.dll/);
        assert.equal(run(["/APPLY", "/D=" + b]), 0);
    });
    await t.test("the maintenance uninstaller inherits the current setup language", async () => {
        await register("");
        for (const locale of ["en", "ja", "ko", "zh-Hant", "zh-Hans"]) {
            await writeFile(path.join(a, "app.exe"), "fixture");
            assert.equal(run(["/MAINTAIN", "/UILANG=" + locale, "/D=" + a]), 0);
            assert.equal(await readFile(path.join(a, "uninstall-language.txt"), "utf8"), locale);
        }
    });
});
