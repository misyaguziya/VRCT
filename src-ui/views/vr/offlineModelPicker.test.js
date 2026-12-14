import test from "node:test";
import assert from "node:assert/strict";
import { offlineModelPicker } from "./offlineModelPicker.js";
import { selectedTranslationModel } from "../../logics/main/translationEngineLabel.js";

const hy = "hy-mt3-1.8b";
const nllb = "nllb-200-distilled-600M-ct2-int8";
const m2m = "m2m100_418M-ct2-int8";
const plamo = "plamo-3-translate-0.8b";
const ok = data => ({ state: "ok", data });

function setup(selectedLlama = hy) {
    const writes = [];
    const translation = {
        currentSelectedLlamaModel: ok(selectedLlama),
        currentSelectedCTranslate2WeightType: ok(nllb),
        currentLlamaWeightTypeStatus: ok([{ id: plamo, progress: 60 }, { id: hy, is_downloaded: true, capacity: "1.26GB" }]),
        currentCTranslate2WeightTypeStatus: ok([{ id: nllb, is_downloaded: true }, { id: m2m, is_downloaded: true }]),
        setSelectedLlamaModel: id => writes.push(["llama", id]),
        setSelectedCTranslate2WeightType: id => writes.push(["ct2", id]),
    };
    return { translation, writes };
}

test("VR settings and language show the same active offline model in both modes", () => {
    for (const llama of [hy, ""]) {
        const { translation } = setup(llama);
        const picker = offlineModelPicker(translation);
        const languageModel = selectedTranslationModel("CTranslate2", key => translation[`current${key}`].data);
        assert.equal(picker.selected_id, languageModel.id);
        assert.equal(picker.value, languageModel.name);
        assert.deepEqual(picker.options.map(option => option.id), [hy, nllb, m2m]);
        assert.equal(picker.options[0].label, "Hy-MT3 1.8B (1.26GB)");
    }
});

test("VR clears llama priority before changing CTranslate2 and skips redundant writes", () => {
    for (const [llama, choice, expected] of [
        [hy, m2m, [["llama", ""], ["ct2", m2m]]],
        [hy, nllb, [["llama", ""]]],
        ["", hy, [["llama", hy]]],
        [hy, hy, []],
        ["", nllb, []],
    ]) {
        const { translation, writes } = setup(llama);
        offlineModelPicker(translation).select(choice);
        assert.deepEqual(writes, expected);
    }
});

test("VR shows the active model but cannot select unavailable or pending weights", () => {
    const { translation, writes } = setup(plamo);
    translation.currentCTranslate2WeightTypeStatus.data[0].is_downloaded = false;
    const picker = offlineModelPicker(translation);
    assert.equal(picker.value, "PLaMo 3 Translate 0.8B");
    assert.deepEqual(picker.options.map(option => option.id), [hy, m2m]);
    for (const id of [plamo, nllb, "unknown"]) picker.select(id);
    translation.currentSelectedLlamaModel.state = "pending";
    const pending = offlineModelPicker(translation);
    assert.equal(pending.pending, true);
    pending.select(hy);
    assert.deepEqual(writes, []);
});
