// VR 画面を出す WebView2 と本体の間の橋 (src-tauri/src/vr_panel.rs) は、vrPanelRequests.json にある要求だけを通す。
// VR 画面のソースが使う要求と、その一覧が同じであることを確かめる (足し忘れると、VR でそのボタンだけが効かない)
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { isRelayAllowed } from "./vrPanelWire.js";

const at = path => new URL(path, import.meta.url);
const read = path => readFileSync(at(path), "utf8");
const listed = JSON.parse(read("./vrPanelRequests.json"));

const vr = "../../views/vr/";
const sources = [...readdirSync(at(vr)).filter(name => /\.jsx?$/.test(name) && !name.endsWith(".test.js")).map(name => vr + name),
    "../configs/config_page_setter/useSpeakerSource.js", "./vrPanelWindows.js"].map(read).join("\n");
const uses = name => new RegExp(`\\b${name}\\b`).test(sources);

const both = name => [`/set/enable/${name}`, `/set/disable/${name}`];
// 設定以外の hook の関数が送る要求
const HOOKS = {
    toggleTranslation: both("translation"),
    toggleTranscriptionSend: both("transcription_send"),
    toggleTranscriptionReceive: both("transcription_receive"),
    toggleOcrCapture: both("ocr_capture"),
    volumeCheckStart_Mic: ["/set/enable/check_mic_threshold"],
    volumeCheckStop_Mic: ["/set/disable/check_mic_threshold"],
    volumeCheckStart_Speaker: ["/set/enable/check_speaker_threshold"],
    volumeCheckStop_Speaker: ["/set/disable/check_speaker_threshold"],
    setSelectedPresetTabNumber: ["/set/data/selected_tab_no"],
    setSelectedYourLanguages: ["/set/data/selected_your_languages"],
    setTargetLanguagesInOrder: ["/set/data/selected_target_languages"],
    setSelectedTranslationEngines: ["/set/data/selected_translation_engines"],
    swapSelectedLanguages: ["/run/swap_your_language_and_target_language"],
    refreshLanguageSettings: ["selected_tab_no", "selected_your_languages", "selected_target_languages",
        "selected_translation_engines", "selectable_translation_engines"].map(name => `/get/data/${name}`),
};

const used = () => {
    // 名前を組み立てて呼ぶもの (VrSettingsWindow.jsx)
    const composed = new Set([
        ...["Mic", "Speaker"].flatMap(side => ["RecordTimeout", "PhraseTimeout", "MaxWords"].map(name => `set${side}${name}`)),
        ...[...sources.matchAll(/\{ key: "(\w+)", i18n:/g)].map(([, key]) => `setSelected${key}Model`),
        ...[...sources.matchAll(/\btoggle\("(\w+)"/g)].map(([, name]) => `toggle${name}`),
    ]);
    const paths = new Set(sources.match(/"\/(get|set|run|delete)\/[^"]+"/g).map(text => JSON.parse(text)));
    const settings = read("../configs/config_page_setter/ui_config_setter.js").split(/(?=Base_Name:)/).slice(1);
    for (const setting of settings) {
        const base = setting.match(/Base_Name:\s*"(\w+)"/)[1];
        const name = setting.match(/base_endpoint_name:\s*"(\w+)"/)[1];
        const called = prefix => uses(prefix + base) || composed.has(prefix + base);
        if (called("get")) paths.add(`/get/data/${name}`);
        if (called("set")) paths.add(`/set/data/${name}`);
        if (called("toggle")) both(name).forEach(path => paths.add(path));
        assert.ok(!called("delete") && !called("download"), base);
    }
    for (const [hook, sent] of Object.entries(HOOKS)) {
        assert.ok(uses(hook), hook);
        sent.forEach(path => paths.add(path));
    }
    return [...paths].sort();
};

test("the bridge lets through exactly the requests that the VR page's sources use", () => {
    if (process.env.WRITE) console.log(JSON.stringify(used(), null, 4));
    assert.deepEqual(listed, used());
});

test("the main page relays all of them", () => {
    assert.deepEqual(listed.filter(path => !isRelayAllowed(path)), []);
});
