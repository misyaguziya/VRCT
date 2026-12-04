import test from "node:test";
import assert from "node:assert/strict";
import {
    usedSpeechLanguages, speechRowLanguages, addableSpeechLanguages, speechModelChoices, speechModelInfo,
    resolvePendingSpeech, speechRowStatus, speechAssignedLanguages,
} from "./usedSpeechLanguages.js";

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

test("assigned languages are grouped by model id", () => {
    assert.deepEqual(speechAssignedLanguages({ Japanese: "q", English: "q", Korean: "h" }), { q: ["Japanese", "English"], h: ["Korean"] });
    assert.deepEqual(speechAssignedLanguages(undefined), {});
});
