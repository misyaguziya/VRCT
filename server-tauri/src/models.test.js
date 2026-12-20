// npm test: the models tab's priorities, as VRCT's modelFilters.test.js checks them
import test from "node:test";
import assert from "node:assert/strict";
import { ct2Label, filterModels } from "./models.js";

const MB = 1024 ** 2;
const asr = [
    { id: "haas-ja-v1.0", kind: "asr", size: 625 * MB, high_accuracy: true },
    { id: "cohere-transcribe-2.0-nano", kind: "asr", size: 470 * MB, high_accuracy: false },
    { id: "kanaria-v1.0", kind: "asr", size: 268 * MB, high_accuracy: false },
    { id: "exact", kind: "asr", size: 500 * MB, high_accuracy: false },
    { id: "over", kind: "asr", size: 500 * MB + 1, high_accuracy: false },
];
const mt = [
    { id: "hy-mt3-1.8b", kind: "mt", size: 1285 * MB },
    { id: "plamo-3-translate-0.8b", kind: "mt", size: 546 * MB },
    { id: "nllb-200-distilled-600M-ct2-int8", kind: "mt", size: 634 * MB, ct2: true },
];
const ids = (rows) => rows.map((r) => r.model.id);

test("all keeps the catalog's order", () => {
    assert.deepEqual(ids(filterModels(asr, "all")), asr.map((m) => m.id));
});

test("light is up to 500 MB, the smallest first", () => {
    assert.deepEqual(ids(filterModels(asr, "light")), ["kanaria-v1.0", "cohere-transcribe-2.0-nano", "exact"]);
    assert.deepEqual(ids(filterModels(mt, "light")), []);
});

test("recommended names who the model is for", () => {
    assert.deepEqual(filterModels(asr, "recommended").map((r) => [r.model.id, r.tag]),
        [["cohere-transcribe-2.0-nano", "models.recommendation_audience.gpu"]]);
    assert.deepEqual(filterModels(mt, "recommended").map((r) => [r.model.id, r.tag]),
        [["plamo-3-translate-0.8b", "models.recommendation_audience.japanese_english"],
         ["nllb-200-distilled-600M-ct2-int8", "models.recommendation_audience.multilingual"]]);
});

test("quality is the catalog's pick for transcription and every llama.cpp model for translation", () => {
    assert.deepEqual(ids(filterModels(asr, "quality")), ["haas-ja-v1.0"]);
    // CTranslate2 is VRCT's "light" group, not "quality"
    assert.deepEqual(ids(filterModels(mt, "quality")), ["hy-mt3-1.8b", "plamo-3-translate-0.8b"]);
    assert.equal(filterModels(asr, "all").find((r) => r.model.id === "kanaria-v1.0").tag, "models.model_priority.light");
    assert.equal(filterModels(asr, "all").find((r) => r.model.id === "haas-ja-v1.0").tag, "models.model_priority.quality");
});

test("a CT2 row says CPU only without the GPU, else where the loaded one runs (the CPU after a GPU failure)", () => {
    const nllb = { id: "nllb", ct2: true }, hy = { id: "hy", ct2: false };
    const status = (ct2_device, model, device) => ({ gpu: { ct2_device }, mt: { model, device } });
    assert.equal(ct2Label(nllb, status("cpu", "nllb", "cpu"), "mt"), "cpu_only");
    assert.equal(ct2Label(hy, status("cpu", null, null), "mt"), null);
    assert.equal(ct2Label(nllb, status("cuda", null, null), "mt"), null);
    assert.equal(ct2Label(nllb, status("cuda", "nllb", "cuda"), "mt"), "running_gpu");
    assert.equal(ct2Label(nllb, status("cuda", "nllb", "cpu"), "mt"), "running_cpu");
});
