import test from "node:test";
import assert from "node:assert/strict";
import {
    usedSpeechLanguages, speechRowLanguages, addableSpeechLanguages, speechModelChoices, speechModelInfo,
    resolvePendingSpeech, speechRowStatus, speechAssignedLanguages, speechSideModel, speechLanguageSides, speechRoutes,
} from "./usedSpeechLanguages.js";
import { speech_weight_type_status } from "../../ui_configs.js";

const slot = (language, enable = true) => ({ language, country: "x", enable });

test("your languages first, deduplicated, disabled and unsupported dropped", () => {
    const your = { 1: slot("Japanese") };
    const target = { 1: slot("English"), 2: slot("Japanese"), 3: slot("Korean", false), 4: slot("Klingon") };
    const models = { English: ["a"], Japanese: ["a"], Korean: ["a"] };
    assert.deepEqual(usedSpeechLanguages(your, target, models), ["Japanese", "English"]);
});

test("missing data yields an empty list", () => {
    assert.deepEqual(usedSpeechLanguages(undefined, undefined, undefined), []);
});

const selectable = { Japanese: ["haas", "qwen"], English: ["qwen"], Korean: [] };

test("rows: used, assigned, pending, added; deduplicated; unsupported and empty dropped", () => {
    const rows = speechRowLanguages({
        used: ["Japanese"], assigned: { English: "qwen", Klingon: "x" }, pending: { Japanese: "qwen" }, added: ["Korean", "English"], selectable,
    });
    assert.deepEqual(rows, ["Japanese", "English"]);
});

test("addable languages are supported ones that are not shown", () => {
    assert.deepEqual(addableSpeechLanguages(selectable, ["Japanese"]), ["English"]);
    assert.deepEqual(addableSpeechLanguages(undefined, []), []);
});

test("choices put installed first and mark downloading and missing", () => {
    const weights = [{ id: "haas", is_downloaded: true }, { id: "qwen", is_pending: true }];
    assert.deepEqual(speechModelChoices(["qwen", "haas"], weights), [
        { id: "haas", status: "installed" }, { id: "qwen", status: "downloading" }]);
    assert.deepEqual(speechModelChoices(["qwen"], []), [{ id: "qwen", status: "missing" }]);
});

test("model info uses the known name and falls back to the id", () => {
    assert.deepEqual(speechModelInfo("qwen3-asr-1.7b", 28), { name: "Qwen3-ASR 1.7B", trait: "multilingual", count: 28 });
    assert.equal(speechModelInfo("haas-ja-v1.0", 1).trait, "ja_fast");
    assert.deepEqual(speechModelInfo("new-model", 1), { name: "new-model", trait: null, count: 1 });
    assert.equal(speechModelInfo("new-model", 5).trait, "multilingual");
});

test("Cohere models have distinct names, traits, and download sizes", () => {
    assert.deepEqual([
        speechModelInfo("cohere-transcribe-2.0", 14),
        speechModelInfo("cohere-transcribe-2.0-q4k", 14),
        speechModelInfo("cohere-transcribe-2.0-nano", 14),
    ].map(({ name, trait }) => [name, trait]), [
        ["Cohere Transcribe 2.0 Q8_0", "cohere_q8"],
        ["Cohere Transcribe 2.0 Q4_K", "cohere_q4k"],
        ["Cohere Transcribe 2.0 Nano Q8_0", "cohere_nano"],
    ]);
    const capacities = Object.fromEntries(speech_weight_type_status.map(({ id, capacity }) => [id, capacity]));
    assert.deepEqual([
        capacities["cohere-transcribe-2.0"],
        capacities["cohere-transcribe-2.0-q4k"],
        capacities["cohere-transcribe-2.0-nano"],
    ], ["2.29GB", "1.22GB", "493MB"]);
});

test("pending: installed becomes a whole-object assignment, others wait or drop", () => {
    const assigned = { Japanese: "haas" };
    const weights = [
        { id: "a", is_downloaded: true }, { id: "b", is_pending: true, progress: 10 },
        { id: "c", error: "error_network" }, { id: "d" },
    ];
    const pending = { English: "a", Korean: "b", French: "c", German: "d", Thai: "unknown" };
    assert.deepEqual(resolvePendingSpeech(pending, weights, assigned), {
        assignments: { Japanese: "haas", English: "a" }, pending: { Korean: "b", Thai: "unknown" } });
    assert.deepEqual(resolvePendingSpeech({}, weights, assigned), { assignments: null, pending: {} });
});

test("row status reads the per-model state and ignores stopped, unassigned and absent data", () => {
    const state = { state: "ready", reason: null, models: { m: { state: "starting", reason: null }, s: { state: "stopped", reason: null } } };
    assert.deepEqual(speechRowStatus(state, "m"), { state: "starting", reason: null });
    assert.equal(speechRowStatus(state, "s"), null);
    assert.equal(speechRowStatus(state, undefined), null);
    assert.equal(speechRowStatus({ state: "ready", reason: null }, "m"), null);
});

test("assigned languages are grouped by model id with the sides", () => {
    assert.deepEqual(speechAssignedLanguages({ Japanese: "q", English: "q", Korean: "h" }), {
        q: [{ language: "Japanese", sides: ["mic", "speaker"] }, { language: "English", sides: ["mic", "speaker"] }],
        h: [{ language: "Korean", sides: ["mic", "speaker"] }],
    });
    // the speaker's own entries: another model, none (""), or a language only the speaker has
    assert.deepEqual(speechAssignedLanguages({ Japanese: "h", English: "q" }, { Japanese: "q", English: "", Korean: "q" }), {
        h: [{ language: "Japanese", sides: ["mic"] }],
        q: [{ language: "Japanese", sides: ["speaker"] }, { language: "English", sides: ["mic"] }, { language: "Korean", sides: ["speaker"] }],
    });
    assert.deepEqual(speechAssignedLanguages(undefined, undefined), {});
});

test("a side's model: the speaker's own entry first, '' for none, else the microphone's", () => {
    const mic = { Japanese: "h" };
    assert.equal(speechSideModel(mic, {}, "Japanese", "speaker"), "h");
    assert.equal(speechSideModel(mic, { Japanese: "" }, "Japanese", "speaker"), null);
    assert.equal(speechSideModel(mic, { Japanese: "q" }, "Japanese", "speaker"), "q");
    assert.equal(speechSideModel(mic, { Japanese: "q" }, "Japanese", "mic"), "h");
    assert.equal(speechSideModel(mic, {}, "English", "mic"), null);
});

test("sides of each language and what each side goes to, also after a swap", () => {
    const mic = { Japanese: "h" };
    assert.deepEqual(speechLanguageSides({ 1: slot("Japanese") }, { 1: slot("English"), 2: slot("Japanese"), 3: slot("Korean", false) }),
        { Japanese: ["mic", "speaker"], English: ["speaker"] });
    assert.deepEqual(speechRoutes({ 1: slot("Japanese") }, { 1: slot("English") }, mic, {}), [
        { side: "mic", language: "Japanese", multiple: false, model: "h" },
        { side: "speaker", language: "English", multiple: false, model: null }]);
    // swapped, with none for Japanese on the speaker: neither side has a model
    assert.deepEqual(speechRoutes({ 1: slot("English") }, { 1: slot("Japanese") }, mic, { Japanese: "" }).map(r => r.model), [null, null]);
    // several targets: the selected engine
    assert.deepEqual(speechRoutes({ 1: slot("Japanese") }, { 1: slot("English"), 2: slot("Japanese") }, mic, {})[1],
        { side: "speaker", language: null, multiple: true, model: null });
});
