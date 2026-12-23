import test from "node:test";
import assert from "node:assert/strict";
import {
    speechModelInfo, localModelName, sideModelId, sideModelSelection, localModelChoices, localModelSides, speechModelStatus,
} from "./localTranscription.js";
import { speech_weight_type_status, whisper_weight_type_status } from "../../ui_configs.js";

test("model info uses the known name and falls back to the id", () => {
    assert.deepEqual(speechModelInfo("qwen3-asr-1.7b", 28), { name: "Qwen3-ASR 1.7B", trait: "multilingual", count: 28 });
    assert.equal(speechModelInfo("haas-ja-v1.0", 1).trait, "ja_fast");
    assert.equal(localModelName("kanaria-v1.0"), "Kanaria v1.0");
    assert.equal(localModelName("klab-asr-v1.0"), "KLab-ASR v1.0");
    assert.deepEqual(speechModelInfo("new-model", 1), { name: "new-model", trait: null, count: 1 });
    assert.equal(speechModelInfo("new-model", 5).trait, "multilingual");
});

test("Cohere models use short names, traits, and download sizes", () => {
    assert.deepEqual([
        speechModelInfo("cohere-transcribe-2.0", 14),
        speechModelInfo("cohere-transcribe-2.0-q4k", 14),
        speechModelInfo("cohere-transcribe-2.0-nano", 14),
    ].map(({ name, trait }) => [name, trait]), [
        ["Cohere 2.0 Q8_0", "multilingual"],
        ["Cohere 2.0 Q4_K", "multilingual"],
        ["Cohere 2.0 Nano", "multilingual"],
    ]);
    // the ids and what selecting them writes stay exactly as speech.cpp expects
    assert.deepEqual([
        sideModelSelection("cohere-transcribe-2.0").speechModel,
        sideModelSelection("cohere-transcribe-2.0-q4k").speechModel,
        sideModelSelection("cohere-transcribe-2.0-nano").speechModel,
    ], ["cohere-transcribe-2.0", "cohere-transcribe-2.0-q4k", "cohere-transcribe-2.0-nano"]);
    const capacities = Object.fromEntries(speech_weight_type_status.map(({ id, capacity }) => [id, capacity]));
    assert.deepEqual([
        capacities["cohere-transcribe-2.0"],
        capacities["cohere-transcribe-2.0-q4k"],
        capacities["cohere-transcribe-2.0-nano"],
    ], ["2.29GB", "1.22GB", "493MB"]);
});

test("every speech.cpp model in the download list and menus has a short name", () => {
    // the models tab shows these names too (Models.jsx passes localModelName for speech.cpp models);
    // Qwen is not in the default list, it comes with the model list (installed ones only)
    assert.deepEqual([...speech_weight_type_status.map(({ id }) => localModelName(id)), localModelName("qwen3-asr-1.7b")], [
        "Haas-ja v1.0",
        "Cohere 2.0 Q8_0",
        "Cohere 2.0 Q4_K",
        "Cohere 2.0 Nano",
        "Kanaria v1.0",
        "KLab-ASR v1.0",
        "Qwen3-ASR 0.6B",
        "Parakeet v3",
        "Parakeet ja dialogue",
        "Qwen3-ASR 1.7B",
    ]);
});

test("a side's menu value and what choosing one writes", () => {
    assert.equal(sideModelId("", "base"), "whisper:base");
    assert.equal(sideModelId("haas-ja-v1.0", "base"), "haas-ja-v1.0");
    assert.equal(sideModelId("", ""), "");
    assert.deepEqual(sideModelSelection("whisper:small"), { speechModel: "", whisperWeight: "small" });
    assert.deepEqual(sideModelSelection("haas-ja-v1.0"), { speechModel: "haas-ja-v1.0", whisperWeight: null });
    assert.equal(localModelName("whisper:large-v3-turbo"), "Whisper large-v3-turbo");
    assert.equal(localModelName("haas-ja-v1.0"), "Haas-ja v1.0");
});

test("choices: installed Whisper weights, then installed speech.cpp models; the current one kept", () => {
    const whisper = [{ id: "tiny", is_downloaded: false }, { id: "base", is_downloaded: true }];
    const speech = [{ id: "haas-ja-v1.0", is_downloaded: true }, { id: "qwen3-asr-1.7b", is_downloaded: false }];
    assert.deepEqual(localModelChoices(whisper, speech, "whisper:base"), [
        { id: "whisper:base", kind: "whisper" }, { id: "haas-ja-v1.0", kind: "speech" }]);
    assert.deepEqual(localModelChoices(whisper, speech, "qwen3-asr-1.7b").at(-1), { id: "qwen3-asr-1.7b", kind: "speech", missing: true });
    assert.deepEqual(localModelChoices([], [], "whisper:tiny"), [{ id: "whisper:tiny", kind: "whisper", missing: true }]);
});

test("the shared desktop and VR menu offers the supported Whisper weights in order", () => {
    const ids = ["tiny", "base", "small", "medium", "large-v3", "large-v3-turbo-int8", "large-v3-turbo"];
    assert.deepEqual(whisper_weight_type_status.map(({ id }) => id), ids);
    const installed = whisper_weight_type_status.map(weight => ({ ...weight, is_downloaded: true }));
    assert.deepEqual(localModelChoices(installed, [], sideModelId("", "large-v3")),
        ids.map(id => ({ id: `whisper:${id}`, kind: "whisper" })));
});

test("the sides each local model is on, from the routes", () => {
    const routes = {
        mic: { engine: "Whisper", model: "haas-ja-v1.0", route: "speech" },
        speaker: { engine: "Whisper", model: "base", route: "engine" },
    };
    assert.deepEqual(localModelSides(routes), { "haas-ja-v1.0": ["mic"], base: ["speaker"] });
    assert.deepEqual(localModelSides({ ...routes, mic: { ...routes.mic, model: "base" } }), { base: ["mic", "speaker"] });
    assert.deepEqual(localModelSides({ mic: { engine: "Google", model: "" } }), {});
    assert.deepEqual(localModelSides(undefined), {});
});

test("a model's server state ignores stopped and absent data", () => {
    const state = { state: "ready", reason: null, models: { m: { state: "starting", reason: null }, s: { state: "stopped", reason: null } } };
    assert.deepEqual(speechModelStatus(state, "m"), { state: "starting", reason: null });
    assert.equal(speechModelStatus(state, "s"), null);
    assert.equal(speechModelStatus(state, undefined), null);
    assert.equal(speechModelStatus({ state: "ready", reason: null }, "m"), null);
});
