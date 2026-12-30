import test from "node:test";
import assert from "node:assert/strict";
import { offlineModelPicker } from "./offlineModelPicker.js";
import { selectedTranslationModel } from "../../logics/main/translationEngineLabel.js";

const hy = "hy-mt3-1.8b";
const nllb = "nllb-200-distilled-600m-q4_k_m";
const plamo = "plamo-3-translate-0.8b";
const ok = data => ({ state: "ok", data });

function setup(selectedLlama = hy) {
    const writes = [];
    const translation = {
        currentSelectedLlamaModel: ok(selectedLlama),
        currentPlamoLicenseAccepted: ok(false),
        currentLlamaWeightTypeStatus: ok([{ id: plamo, progress: 60 }, { id: hy, is_downloaded: true, capacity: "1.26GB" }, { id: nllb, is_downloaded: true }]),
        setSelectedLlamaModel: id => writes.push(["llama", id]),
    };
    return { translation, writes };
}

test("VR settings and language show the same active offline model in for both GGUF engines", () => {
    for (const llama of [hy, nllb]) {
        const { translation } = setup(llama);
        const picker = offlineModelPicker(translation);
        const languageModel = selectedTranslationModel("CTranslate2", key => translation[`current${key}`].data);
        assert.equal(picker.selected_id, languageModel.id);
        assert.equal(picker.value, languageModel.name);
        assert.deepEqual(picker.options.map(option => option.id), [hy, nllb]);
        assert.equal(picker.options[0].label, "Hy-MT3 1.8B (1.26GB)");
    }
});

test("VR selects the model in one update and skips redundant writes", () => {
    for (const [llama, choice, expected] of [
        [hy, nllb, [["llama", nllb]]],
        [nllb, hy, [["llama", hy]]],
        [hy, hy, []],
        [nllb, nllb, []],
    ]) {
        const { translation, writes } = setup(llama);
        offlineModelPicker(translation).select(choice);
        assert.deepEqual(writes, expected);
    }
});

test("VR offers an installed PLaMo only after its license is accepted on the desktop", () => {
    const { translation, writes } = setup(hy);
    translation.currentLlamaWeightTypeStatus.data[0].is_downloaded = true;
    const picker = offlineModelPicker(translation);
    assert.deepEqual(picker.options.map(option => option.id), [hy, nllb]);
    picker.select(plamo);
    assert.deepEqual(writes, []);
    translation.currentPlamoLicenseAccepted = ok(true);
    offlineModelPicker(translation).select(plamo);
    assert.deepEqual(writes, [["llama", plamo]]);
});

test("VR tells that the selected PLaMo waits for its license", () => {
    const { translation } = setup(plamo);
    assert.equal(offlineModelPicker(translation).needs_consent, true);
    translation.currentPlamoLicenseAccepted = ok(true);
    assert.equal(offlineModelPicker(translation).needs_consent, false);
    assert.equal(offlineModelPicker(setup(hy).translation).needs_consent, false);
});

test("VR shows the active model but cannot select unavailable or pending weights", () => {
    const { translation, writes } = setup(plamo);
    const picker = offlineModelPicker(translation);
    assert.equal(picker.value, "PLaMo 3 Translate 0.8B");
    assert.deepEqual(picker.options.map(option => option.id), [hy, nllb]);
    for (const id of [plamo, "unknown"]) picker.select(id);
    translation.currentSelectedLlamaModel.state = "pending";
    const pending = offlineModelPicker(translation);
    assert.equal(pending.pending, true);
    pending.select(hy);
    assert.deepEqual(writes, []);
});
