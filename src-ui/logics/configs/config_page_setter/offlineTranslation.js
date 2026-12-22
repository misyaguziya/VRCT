// Offline translation: GGUF models (SELECTED_LLAMA_MODEL) win when one is
// selected; an empty selection means CTranslate2 (SELECTED_CTRANSLATE2_WEIGHT_TYPE), as before.

export const PLAMO_LICENSE_URL = "https://plamo.preferredai.jp/info/plamo-community-license-en";

const offlineModelNames = {
    "plamo-3-translate-0.8b": "PLaMo 3 Translate 0.8B",
    "plamo-3-translate-2b": "PLaMo 3 Translate 2B",
    "hy-mt3-1.8b": "Hy-MT3 1.8B",
    "m2m100_418M-ct2-int8": "M2M100 418M",
    "m2m100_1.2B-ct2-int8": "M2M100 1.2B",
    "nllb-200-distilled-600M-ct2-int8": "NLLB-200 distilled 600M",
    "nllb-200-distilled-1.3B-ct2-int8": "NLLB-200 distilled 1.3B",
    "nllb-200-3.3B-ct2-int8": "NLLB-200 3.3B",
    "nllb-200-distilled-600m-q4_k_m": "NLLB-200 distilled 600M Q4_K_M (nllb.cpp)",
};
// Keep the recommended 0.8B first, followed by the other PLaMo size.
const llamaOrder = ["plamo-3-translate-0.8b", "plamo-3-translate-2b", "hy-mt3-1.8b"];

export const offlineModelName = id => Object.hasOwn(offlineModelNames, id) ? offlineModelNames[id] : id;

// The PLaMo Community License asks for "Built with PLaMo" wherever a PLaMo model is used.
export const isPlamoModel = id => typeof id === "string" && id.startsWith("plamo-");
export const isNllbCppModel = id => id === "nllb-200-distilled-600m-q4_k_m";

const weightStatus = weight => weight?.is_downloaded ? "installed"
    : (weight?.is_pending || weight?.progress != null) ? "downloading" : "missing";

export const offlineModelGroups = { llama: "quality", ct2: "light" };

// Choices for the offline model menu: every llama.cpp model ("quality" group, offered for download when missing),
// then the installed CTranslate2 models ("light" group; others are downloaded from the Models tab as before).
// The selected CTranslate2 model stays listed even if it is not installed, so the menu can show it.
export const offlineModelChoices = (llamaWeights, ct2Weights, selectedCt2) => {
    const llama = [...llamaWeights].sort((a, b) => rank(a.id) - rank(b.id))
        .map(weight => ({ id: weight.id, kind: "llama", group: offlineModelGroups.llama, status: weightStatus(weight) }));
    const ct2 = ct2Weights.filter(weight => weight.is_downloaded || weight.id === selectedCt2)
        .map(weight => ({ id: weight.id, kind: "ct2", group: offlineModelGroups.ct2, status: weightStatus(weight) }));
    return [...llama, ...ct2];
};
const rank = id => {
    const index = llamaOrder.indexOf(id);
    return index === -1 ? llamaOrder.length : index;
};

// The model the menu shows: a waiting download, else the llama.cpp model, else the CTranslate2 model.
export const offlineSelectedId = (selectedLlama, selectedCt2, pendingLlama) => pendingLlama || selectedLlama || selectedCt2 || "";

// What choosing an id means. Each step is a separate setting so the backend keeps its keys apart.
export const offlineSelectActions = (id, choices, { selectedLlama, selectedCt2 }) => {
    const choice = choices.find(item => item.id === id);
    if (!choice) return [];
    if (choice.kind === "llama") {
        if (choice.status === "missing") return [{ type: "download_llama", id }, { type: "pending_llama", id }];
        if (choice.status === "downloading") return [{ type: "pending_llama", id }]; // select it when it arrives
        return id === selectedLlama ? [{ type: "clear_pending" }] : [{ type: "clear_pending" }, { type: "set_llama", id }];
    }
    const actions = [{ type: "clear_pending" }];
    if (selectedLlama) actions.push({ type: "set_llama", id: "" });
    if (id !== selectedCt2) actions.push({ type: "set_ct2", id });
    return actions;
};

// A model chosen before its download is selected once installed; a failed or cancelled download drops it.
export const resolvePendingLlama = (pendingId, llamaWeights) => {
    if (!pendingId) return { select: null, pending: null };
    const weight = llamaWeights.find(item => item.id === pendingId);
    if (weight?.is_downloaded) return { select: pendingId, pending: null };
    if (weight && !weight.error && (weight.is_pending || weight.progress != null)) return { select: null, pending: pendingId };
    return { select: null, pending: null };
};

// Status line for the menu as an i18n key and its values; null when there is nothing to say.
// A failed download keeps its weight error (the Models tab's wording) even after the pending choice is dropped.
const prefix = "config_page.translation.offline_model";
export const offlineModelDetail = ({ selectedLlama, pendingLlama, failedLlama, llamaWeights, serverState }) => {
    const failed = failedLlama && llamaWeights.find(item => item.id === failedLlama && item.error);
    if (failed) return { key: `config_page.models.${failed.error}`, values: {} };
    const waiting = pendingLlama && llamaWeights.find(item => item.id === pendingLlama);
    if (waiting) return { key: "config_page.models.downloading_model", values: { model: offlineModelName(waiting.id), progress: `${Math.round(waiting.progress ?? 0)}%` } };
    if (!selectedLlama) return null;
    const { state, reason } = serverState ?? {};
    if (state === "unavailable") return { key: `${prefix}.reason.${reason ?? "unknown"}`, values: {} };
    if (state === "starting" || state === "ready") return { key: `${prefix}.state.${state}`, values: {} };
    return { key: `${prefix}.state.stopped`, values: {} };
};
