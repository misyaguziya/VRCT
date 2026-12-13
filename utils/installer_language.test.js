import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync } from "node:fs";
import { link, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

test("NSIS passes its active UI language to VRCT before launch", { skip: process.platform !== "win32" }, async t => {
    const bundled = path.join(process.env.LOCALAPPDATA, "tauri", "NSIS-3.13", "makensis.exe");
    const compiler = process.env.MAKENSIS ?? (existsSync(bundled) ? bundled : "makensis.exe");
    if (spawnSync(compiler, ["/VERSION"], { windowsHide: true }).error?.code === "ENOENT") {
        t.skip("makensis is required");
        return;
    }
    const dir = await mkdtemp(path.join(tmpdir(), "VRCT installer language "));
    t.after(() => rm(dir, { recursive: true, force: true }));
    const source = fileURLToPath(new URL("../src-tauri/nsis/ui-language.nsh", import.meta.url));
    const fixtureLanguage = (await readFile(source, "utf8"))
        .replace(/ReadRegStr (\$\w+) HKCU /g, 'ReadINIStr $1 "$EXEDIR\\registry.ini" ')
        .replace(/WriteRegStr HKCU /g, 'WriteINIStr "$EXEDIR\\registry.ini" ');
    await writeFile(path.join(dir, "language.nsh"), fixtureLanguage);
    const template = await readFile(path.join(path.dirname(source), "template.nsi"), "utf8");
    // Finish-page launch and silent /R both happen after the install section.
    const install = template.match(/^Section Install\r?\n[\s\S]*?^SectionEnd/m);
    assert.match(install?.[0] ?? "", /^\s*Call WriteInstallerLanguage\s*$/m);
    const fixture = [
        "Unicode true", "RequestExecutionLevel user", 'Name "VRCT language test"', 'OutFile "test-setup.exe"',
        "!include MUI2.nsh", "!include FileFunc.nsh", "!insertmacro MUI_PAGE_INSTFILES",
        ...["English", "Japanese", "Korean", "TradChinese", "SimpChinese"].map(lang => '!insertmacro MUI_LANGUAGE "' + lang + '"'),
        '!define MANUPRODUCTKEY "Software\\VRCTLanguageTest-' + process.pid + '"',
        '!define DISPLAYLANGUAGESELECTOR "true"', "Var PassiveMode", '!include "language.nsh"',
        "Var MatchesInstallDirectory", "Function MatchNsisRegistration", "StrCpy $MatchesInstallDirectory 0", "FunctionEnd",
        "Function .onInit", "  StrCpy $INSTDIR $EXEDIR", "  Call SelectInstallerLanguage", "FunctionEnd",
        "Section", "  Call WriteInstallerLanguage", "SectionEnd",
        "Function .onInstSuccess",
        '  FileOpen $0 "$EXEDIR\\page.txt" w', '  FileWriteUTF16LE $0 "$(EditionTitle)"', "  FileClose $0",
        "FunctionEnd",
    ].join("\n");
    await writeFile(path.join(dir, "test.nsi"), fixture, "utf8");
    function run(exe, args) {
        const result = spawnSync(exe, args, { cwd: dir, windowsHide: true, encoding: "utf8", timeout: 30000 });
        assert.ifError(result.error);
        assert.equal(result.status, 0, result.stdout + result.stderr);
    }
    run(compiler, ["/INPUTCHARSET", "UTF8", "/V2", "test.nsi"]);
    const installer = path.join(dir, "test-setup.exe");
    const marker = path.join(dir, "installer_language.txt");
    const other = path.join(dir, "other-installation.txt");
    await writeFile(other, "preserve");
    await link(other, marker + ".tmp");
    for (const [lang, title] of Object.entries({
        en: "Initial settings", ja: "初期設定", ko: "초기 설정", "zh-Hant": "初始設定", "zh-Hans": "初始设置",
    })) {
        run(installer, ["/S", "/UILANG=" + lang]);
        assert.equal(await readFile(marker, "utf8"), lang);
        assert.equal(await readFile(path.join(dir, "page.txt"), "utf16le"), title);
    }
    assert.equal(await readFile(other, "utf8"), "preserve");
    for (const flags of [[], ["/UILANG=invalid"]]) {
        run(installer, ["/S", ...flags]);
        assert.equal(await readFile(marker, "utf8"), "zh-Hans");
    }
});
