import test from "node:test";
import assert from "node:assert/strict";
import {
    isPlamoModel, offlineModelChoices, offlineModelDetail, offlineModelName, offlineSelectActions, offlineSelectedId, resolvePendingLlama,
} from "./offlineTranslation.js";
import { splitModelRows } from "./modelInventory.js";
import { llama_weight_type_status } from "../../ui_configs.js";

const HY = "hy-mt3-1.8b";
const PLAMO = "plamo-3-translate-0.8b";
const PLAMO_2B = "plamo-3-translate-2b";
const NLLB = "nllb-200-distilled-600M-ct2-int8";
const NLLB_CPP = "nllb-200-distilled-600m-q4_k_m";
const M2M = "m2m100_418M-ct2-int8";

const llama = (patch = {}) => [
    { id: HY, is_downloaded: false, progress: null },
    { id: PLAMO, is_downloaded: false, progress: null, ...patch },
    { id: PLAMO_2B, is_downloaded: false, progress: null },
];
const ct2 = [{ id: M2M, is_downloaded: false }, { id: NLLB, is_downloaded: true }];

test("the menu lists PLaMo, then Hy-MT3, then only the installed or selected CTranslate2 models", () => {
    const choices = offlineModelChoices(llama({ is_downloaded: true }), ct2, NLLB);
    assert.deepEqual(choices.map(c => [c.id, c.kind, c.group, c.status]), [
        [PLAMO, "llama", "quality", "installed"],
        [PLAMO_2B, "llama", "quality", "missing"],
        [HY, "llama", "quality", "missing"],
        [NLLB, "ct2", "light", "installed"],
    ]);
    assert.ok(offlineModelChoices(llama(), ct2, M2M).some(c => c.id === M2M && c.status === "missing"));
});

test("the NLLB GGUF uses the existing download and selection flow separately from CT2", () => {
    assert.deepEqual(llama_weight_type_status.map(w => w.id).sort(), [HY, NLLB_CPP, PLAMO, PLAMO_2B]);
    const rows = splitModelRows([{ id: HY, family: "llama" }, { id: NLLB, family: "nllb" }, { id: NLLB_CPP, family: "nllb-cpp" }]);
    assert.deepEqual(rows.llama.map(r => r.id), [HY, NLLB_CPP]);
    assert.deepEqual(rows.ctranslate2.map(r => r.id), [NLLB]);
    const weights = [...llama(), { id: NLLB_CPP }];
    const choices = offlineModelChoices(weights, ct2, NLLB);
    assert.deepEqual(offlineSelectActions(NLLB_CPP, choices, { selectedLlama: "", selectedCt2: NLLB }), [
        { type: "download_llama", id: NLLB_CPP }, { type: "pending_llama", id: NLLB_CPP },
    ]);
    assert.deepEqual(resolvePendingLlama(NLLB_CPP, [{ id: NLLB_CPP, is_downloaded: true }]), { select: NLLB_CPP, pending: null });
});

test("the shown model: a waiting download, else llama.cpp, else CTranslate2", () => {
    assert.equal(offlineSelectedId("", NLLB, null), NLLB);
    assert.equal(offlineSelectedId(PLAMO, NLLB, null), PLAMO);
    assert.equal(offlineSelectedId(PLAMO, NLLB, HY), HY);
});

test("choosing a model sends only the settings that change", () => {
    const choices = offlineModelChoices(llama({ is_downloaded: true }), ct2, NLLB);
    const ct2Selected = { selectedLlama: "", selectedCt2: NLLB };
    const plamoSelected = { selectedLlama: PLAMO, selectedCt2: NLLB };
    assert.deepEqual(offlineSelectActions(PLAMO, choices, ct2Selected), [{ type: "clear_pending" }, { type: "set_llama", id: PLAMO }]);
    assert.deepEqual(offlineSelectActions(PLAMO, choices, plamoSelected), [{ type: "clear_pending" }]);
    // back to CTranslate2: clearing the llama.cpp model is enough when the CT2 model is already the selected one
    assert.deepEqual(offlineSelectActions(NLLB, choices, plamoSelected), [{ type: "clear_pending" }, { type: "set_llama", id: "" }]);
    assert.deepEqual(offlineSelectActions(HY, choices, ct2Selected), [{ type: "download_llama", id: HY }, { type: "pending_llama", id: HY }]);
    assert.deepEqual(offlineSelectActions(PLAMO_2B, choices, plamoSelected), [{ type: "download_llama", id: PLAMO_2B }, { type: "pending_llama", id: PLAMO_2B }]);
    const downloading = offlineModelChoices(llama({ is_pending: true }), ct2, NLLB);
    assert.deepEqual(offlineSelectActions(PLAMO, downloading, ct2Selected), [{ type: "pending_llama", id: PLAMO }]);
    assert.deepEqual(offlineSelectActions("unknown", choices, ct2Selected), []);
});

test("a model chosen before its download is selected when installed and dropped when it fails or is cancelled", () => {
    assert.deepEqual(resolvePendingLlama(PLAMO, llama({ is_pending: true, progress: 40 })), { select: null, pending: PLAMO });
    assert.deepEqual(resolvePendingLlama(PLAMO, llama({ is_downloaded: true })), { select: PLAMO, pending: null });
    assert.deepEqual(resolvePendingLlama(PLAMO, llama({ is_pending: true, error: "error_network" })), { select: null, pending: null });
    assert.deepEqual(resolvePendingLlama(PLAMO, llama()), { select: null, pending: null }); // cancelled
    assert.deepEqual(resolvePendingLlama(null, llama()), { select: null, pending: null });
});

test("the status line follows the download, then the llama.cpp server", () => {
    const base = { selectedLlama: PLAMO, pendingLlama: null, failedLlama: null, llamaWeights: llama({ is_downloaded: true }) };
    const detail = serverState => offlineModelDetail({ ...base, serverState })?.key;
    assert.equal(detail({ state: "stopped", reason: null }), "config_page.translation.offline_model.state.stopped");
    assert.equal(detail({ state: "starting", reason: null }), "config_page.translation.offline_model.state.starting");
    assert.equal(detail({ state: "ready", reason: null }), "config_page.translation.offline_model.state.ready");
    assert.equal(detail({ state: "unavailable", reason: "crashed" }), "config_page.translation.offline_model.reason.crashed");
    assert.equal(offlineModelDetail({ ...base, selectedLlama: "", serverState: { state: "stopped" } }), null);
    const progress = offlineModelDetail({ ...base, pendingLlama: HY, llamaWeights: [{ id: HY, is_pending: true, progress: 41.6 }] });
    assert.deepEqual(progress, { key: "config_page.models.downloading_model", values: { model: "Hy-MT3 1.8B", progress: "42%" } });
    const failed = offlineModelDetail({ ...base, failedLlama: HY, llamaWeights: [{ id: HY, error: "error_disk_space" }] });
    assert.equal(failed.key, "config_page.models.error_disk_space");
});

test("only PLaMo models need the PLaMo attribution", () => {
    assert.equal(isPlamoModel(PLAMO), true);
    assert.equal(offlineModelName(PLAMO_2B), "PLaMo 3 Translate 2B");
    assert.equal(isPlamoModel(PLAMO_2B), true);
    assert.equal(isPlamoModel(HY), false);
    assert.equal(isPlamoModel(""), false);
    assert.equal(isPlamoModel(undefined), false);
});
