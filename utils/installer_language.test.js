import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync } from "node:fs";
import { link, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const maintenanceCopy = [
    ["English", "en", 1033, "An older version of VRCT is installed on your system.", "An unknown version of VRCT is installed on your system.",
        " It's recommended that you uninstall the current version before installing. Select the operation you want to perform and click Next to continue."],
    ["Japanese", "ja", 1041, "お使いのシステムには、古いバージョンの VRCT がインストールされています。", "お使いのシステムには、バージョン不明の VRCT がインストールされています。",
        "インストールする前に、現在のバージョンをアンインストールすることをお勧めします。実行したい操作を選択し、「次へ」をクリックして続行します。"],
    ["Korean", "ko", 1042, "시스템에 VRCT의 이전 버전이 설치되어 있습니다.", "시스템에 버전을 확인할 수 없는 VRCT가 설치되어 있습니다.",
        " 설치하기 전에 현재 버전을 제거하는 것이 좋습니다. 수행하려는 작업을 선택하고 다음을 클릭하여 계속합니다."],
    ["TradChinese", "zh-Hant", 1028, "你的系統已經安裝舊版的 VRCT。", "你的系統已經安裝版本不明的 VRCT。",
        "建議你先解除安裝現在的版本後再進行安裝。選擇你想要進行的操作後再進行下一步。"],
    ["SimpChinese", "zh-Hans", 2052, "系统中已安装旧版本的 VRCT。", "系统中已安装版本未知的 VRCT。",
        "推荐先卸载当前版本后再进行安装。选择你想要执行的操作后点击下一步以继续。"],
];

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
    const language = await readFile(source, "utf8");
    assert.match(language, /^\s*LangDLL::LangDialog .+$/m);
    // Record the dialog call and accept the preselected language without showing any windows.
    const fixtureLanguage = language.replace(/^\s*LangDLL::LangDialog .+$/m, '    StrCpy $DialogShown 1\n    Push $LANGUAGE')
        .replace(/ReadRegStr (\$\w+) HKCU /g, 'ReadINIStr $1 "$EXEDIR\\registry.ini" ');
    assert.doesNotMatch(fixtureLanguage, /(?:Read|Write|Delete|Enum)Reg\w*/i);
    await writeFile(path.join(dir, "language.nsh"), fixtureLanguage);
    const template = await readFile(path.join(path.dirname(source), "template.nsi"), "utf8");
    // Finish-page launch and silent /R both happen after the install section.
    const install = template.match(/^Section Install\r?\n[\s\S]*?^SectionEnd/m);
    assert.match(install?.[0] ?? "", /^\s*Call WriteInstallerLanguage\s*$/m);
    const compare = template.match(/^Function CompareMaintenanceVersion\r?\n[\s\S]*?^FunctionEnd/m)[0]
        .replace(/^ +ReadRegStr \$R0 .*$/gm, '    ReadINIStr $R0 "$EXEDIR\\registry.ini" "Fixture" "DisplayVersion"')
        // Only the copy selection is under test here. Both fixtures use the upgrade branch.
        .replace(/  nsis_tauri_utils::SemverCompare[^\r\n]*\r?\n  Pop \$R0/, '  StrCpy $R0 1');
    const upgradeCopy = template.match(/; Upgrading\r?\n\s*\$\{ElseIf\} \$R0 == 1\r?\n( +StrCpy \$R1 .*?)\r?\n/)[1];
    const fixture = [
        "Unicode true", "RequestExecutionLevel user", 'Name "VRCT language test"', 'OutFile "test-setup.exe"',
        "!include MUI2.nsh", "!include FileFunc.nsh", "!insertmacro MUI_PAGE_INSTFILES",
        ...maintenanceCopy.map(([lang]) => '!insertmacro MUI_LANGUAGE "' + lang + '"'),
        '!define MANUPRODUCTKEY "Software\\VRCTLanguageTest-' + process.pid + '"',
        '!define DISPLAYLANGUAGESELECTOR "true"', "Var PassiveMode", "Var DialogShown", "Var ExistingVersionKind",
        '!include "language.nsh"', compare,
        "Var MatchesInstallDirectory", "Function MatchNsisRegistration", "StrCpy $MatchesInstallDirectory 0", "FunctionEnd",
        "Function .onInit", "  StrCpy $INSTDIR $EXEDIR", "  StrCpy $DialogShown 0",
        '  ${GetOptions} $CMDLINE "/P" $0', '  ${IfNot} ${Errors}', "    StrCpy $PassiveMode 1", "  ${EndIf}",
        "  Call SelectInstallerLanguage", "  SetSilent silent", "FunctionEnd",
        "Section", "  Call WriteInstallerLanguage", "SectionEnd",
        "Function .onInstSuccess",
        "  Call CompareMaintenanceVersion", upgradeCopy,
        '  FileOpen $0 "$EXEDIR\\page.txt" w', '  FileWriteUTF16LE $0 "$DialogShown|$(AppLocale)|$R1"', "  FileClose $0",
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
    const fallback = path.join(dir, "vrct-maintenance.ini");
    const registry = path.join(dir, "registry.ini");
    const page = path.join(dir, "page.txt");
    for (const [, lang, nsisId, older, unknown, instructions] of maintenanceCopy) {
        const otherLanguageId = lang === "en" ? 1041 : 1033;
        for (const [version, firstSentence] of [["3.6.1", older], ["", unknown]]) {
            await writeFile(registry, "[Fixture]\r\nDisplayVersion=" + version + "\r\n");
            for (const [args, fallbackId, dialog, writesMarker] of [
                [["/UILANG=" + lang], otherLanguageId, 0, true], [[], nsisId, 1, true],
                [["/UILANG="], nsisId, 1, true], [["/UILANG=invalid"], nsisId, 1, true],
                [["/S", "/UILANG=" + lang], otherLanguageId, 0, true], [["/S"], nsisId, 0, false],
                [["/S", "/UILANG=invalid"], nsisId, 0, false], [["/P"], nsisId, 0, false],
            ]) {
                await writeFile(fallback, "[Maintenance]\r\nLanguage=" + fallbackId + "\r\n");
                await writeFile(marker, "preserve");
                run(installer, args);
                const scenario = JSON.stringify({ lang, version, args });
                assert.equal(await readFile(marker, "utf8"), writesMarker ? lang : "preserve", scenario);
                assert.equal(await readFile(page, "utf16le"), dialog + "|" + lang + "|" + firstSentence + instructions, scenario);
            }
        }
    }
    assert.equal(await readFile(other, "utf8"), "preserve");
});
