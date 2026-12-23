import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import {
    isPlamoModel, needsPlamoConsent, plamoConsentAction, plamoLicenseUrl, offlineModelChoices, offlineModelDetail, offlineModelName, offlineSelectActions, offlineSelectedId, resolvePendingLlama,
} from "./offlineTranslation.js";
import { splitModelRows } from "./modelInventory.js";
import { llama_weight_type_status } from "../../ui_configs.js";

const HY = "hy-mt3-1.8b";
const PLAMO = "plamo-3-translate-0.8b";
const PLAMO_2B = "plamo-3-translate-2b";
const NLLB = "nllb-200-distilled-600M-ct2-int8";
const NLLB_CPP = "nllb-200-distilled-600m-q4_k_m";

const llama = (patch = {}) => [
    { id: HY, is_downloaded: false, progress: null },
    { id: PLAMO, is_downloaded: false, progress: null, ...patch },
    { id: PLAMO_2B, is_downloaded: false, progress: null },
];

test("the menu lists PLaMo, then Hy-MT3", () => {
    const choices = offlineModelChoices(llama({ is_downloaded: true }));
    assert.deepEqual(choices.map(c => [c.id, c.kind, c.group, c.status]), [
        [PLAMO, "llama", "quality", "installed"],
        [PLAMO_2B, "llama", "quality", "missing"],
        [HY, "llama", "quality", "missing"],
    ]);
});

test("the NLLB GGUF uses the existing download and selection flow", () => {
    assert.deepEqual(llama_weight_type_status.map(w => w.id).sort(), [HY, NLLB_CPP, PLAMO, PLAMO_2B]);
    const rows = splitModelRows([{ id: HY, family: "llama" }, { id: NLLB, family: "nllb" }, { id: NLLB_CPP, family: "nllb-cpp" }]);
    assert.deepEqual(rows.llama.map(r => r.id), [HY, NLLB_CPP]);
    const weights = [...llama(), { id: NLLB_CPP }];
    const choices = offlineModelChoices(weights);
    assert.deepEqual(offlineSelectActions(NLLB_CPP, choices, { selectedLlama: "" }), [
        { type: "download_llama", id: NLLB_CPP }, { type: "pending_llama", id: NLLB_CPP },
    ]);
    assert.deepEqual(resolvePendingLlama(NLLB_CPP, [{ id: NLLB_CPP, is_downloaded: true }]), { select: NLLB_CPP, pending: null });
});

test("the shown model: a waiting download or the selected model", () => {
    assert.equal(offlineSelectedId("", null), "");
    assert.equal(offlineSelectedId(PLAMO, null), PLAMO);
    assert.equal(offlineSelectedId(PLAMO, HY), HY);
});

test("the consent button says what agreeing does", () => {
    const installed = { id: PLAMO, is_downloaded: true };
    assert.equal(plamoConsentAction({ id: PLAMO }, HY, null), "download");
    assert.equal(plamoConsentAction(installed, PLAMO, null), "use");
    assert.equal(plamoConsentAction(installed, HY, null), "agree"); // the selection stays
    assert.equal(plamoConsentAction(installed, HY, PLAMO), "use"); // chosen in the Translation tab
    assert.equal(plamoConsentAction(installed, HY, PLAMO_2B), "agree");
});

test("choosing a model sends only the settings that change", () => {
    const choices = offlineModelChoices(llama({ is_downloaded: true }));
    const unselected = { selectedLlama: "", plamoAccepted: true };
    const plamoSelected = { selectedLlama: PLAMO, plamoAccepted: true };
    assert.deepEqual(offlineSelectActions(PLAMO, choices, unselected), [{ type: "clear_pending" }, { type: "set_llama", id: PLAMO }]);
    assert.deepEqual(offlineSelectActions(PLAMO, choices, plamoSelected), [{ type: "clear_pending" }]);
    assert.deepEqual(offlineSelectActions(HY, choices, unselected), [{ type: "download_llama", id: HY }, { type: "pending_llama", id: HY }]);
    assert.deepEqual(offlineSelectActions(PLAMO_2B, choices, plamoSelected), [{ type: "download_llama", id: PLAMO_2B }, { type: "pending_llama", id: PLAMO_2B }]);
    const downloading = offlineModelChoices(llama({ is_pending: true }));
    assert.deepEqual(offlineSelectActions(PLAMO, downloading, unselected), [{ type: "pending_llama", id: PLAMO }]);
    assert.deepEqual(offlineSelectActions("unknown", choices, unselected), []);
});

test("a model chosen before its download is selected when installed and dropped when it fails or is cancelled", () => {
    assert.deepEqual(resolvePendingLlama(PLAMO, llama({ is_pending: true, progress: 40 })), { select: null, pending: PLAMO });
    assert.deepEqual(resolvePendingLlama(PLAMO, llama({ is_downloaded: true })), { select: PLAMO, pending: null });
    assert.deepEqual(resolvePendingLlama(PLAMO, llama({ is_pending: true, error: "error_network" })), { select: null, pending: null });
    assert.deepEqual(resolvePendingLlama(PLAMO, llama()), { select: null, pending: null }); // cancelled
    assert.deepEqual(resolvePendingLlama(null, llama()), { select: null, pending: null });
});

test("the status line follows the download, then the llama.cpp server", () => {
    const base = { selectedLlama: PLAMO, pendingLlama: null, failedLlama: null, llamaWeights: llama({ is_downloaded: true }), plamoAccepted: true };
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

test("an unaccepted PLaMo opens its license place without a download or a selection", () => {
    for (const patch of [{}, { is_pending: true }, { is_downloaded: true }]) {
        const choices = offlineModelChoices(llama(patch));
        assert.deepEqual(offlineSelectActions(PLAMO, choices, { selectedLlama: HY, plamoAccepted: false }), [{ type: "open_consent", id: PLAMO }]);
        assert.deepEqual(offlineSelectActions(HY, choices, { selectedLlama: "", plamoAccepted: false })[0], { type: "download_llama", id: HY });
    }
    const status = { selectedLlama: PLAMO, llamaWeights: llama({ is_downloaded: true }), serverState: { state: "stopped" } };
    assert.equal(offlineModelDetail({ ...status, plamoAccepted: false }).key, "config_page.translation.offline_model.reason.license_required");
    assert.equal(offlineModelDetail({ ...status, plamoAccepted: true }).key, "config_page.translation.offline_model.state.stopped");
});

test("the consent covers exactly the catalog's PLaMo Community License models", () => {
    const { models } = JSON.parse(readFileSync(new URL("../../../../native/data/model_catalog.json", import.meta.url), "utf8"));
    for (const model of models) {
        assert.equal(needsPlamoConsent(model.id, false), model.license === "PLaMo Community License", model.id);
        assert.equal(needsPlamoConsent(model.id, true), false);
        if (!isPlamoModel(model.id)) continue;
        assert.match(plamoLicenseUrl(model.license_url, "ja"), /\/[0-9a-f]{40}\/LICENSE\/ja$/);
        assert.match(plamoLicenseUrl(model.license_url, "ko"), /\/[0-9a-f]{40}\/LICENSE\/en$/);
    }
});

test("only PLaMo models need the PLaMo attribution", () => {
    assert.equal(isPlamoModel(PLAMO), true);
    assert.equal(offlineModelName(PLAMO_2B), "PLaMo 3 Translate 2B");
    assert.equal(isPlamoModel(PLAMO_2B), true);
    assert.equal(isPlamoModel(HY), false);
    assert.equal(isPlamoModel(""), false);
    assert.equal(isPlamoModel(undefined), false);
});
