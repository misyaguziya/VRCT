export const PLAMO_LICENSE_URL = "https://plamo.preferredai.jp/info/plamo-community-license-en";

const offlineModelNames = {
    "plamo-3-translate-0.8b": "PLaMo 3 Translate 0.8B",
    "plamo-3-translate-2b": "PLaMo 3 Translate 2B",
    "hy-mt3-1.8b": "Hy-MT3 1.8B",
    "nllb-200-distilled-600m-q4_k_m": "NLLB-200 distilled 600M Q4_K_M",
};
// Keep the recommended 0.8B first, followed by the other PLaMo size.
const llamaOrder = ["plamo-3-translate-0.8b", "plamo-3-translate-2b", "hy-mt3-1.8b"];

export const offlineModelName = id => Object.hasOwn(offlineModelNames, id) ? offlineModelNames[id] : id;

// The PLaMo Community License asks for "Built with PLaMo" wherever a PLaMo model is used.
export const isPlamoModel = id => typeof id === "string" && id.startsWith("plamo-");
// The models are used only after the license is agreed to (the backend checks the same).
export const needsPlamoConsent = (id, plamoAccepted) => isPlamoModel(id) && !plamoAccepted;
// What agreeing in the Models tab does besides saving it, as the button says. `requestedId`: chosen in
// the Translation tab, so it becomes the selected model; the other models only do if they already are.
export const plamoConsentAction = (weight, selectedLlama, requestedId) =>
    !weight.is_downloaded ? "download" : [selectedLlama, requestedId].includes(weight.id) ? "use" : "agree";
export const plamoLicenseUrl = (licenseUrl, language) => language === "ja" ? licenseUrl.replace(/\/en$/, "/ja") : licenseUrl;
export const isNllbCppModel = id => id === "nllb-200-distilled-600m-q4_k_m";

const weightStatus = weight => weight?.is_downloaded ? "installed"
    : (weight?.is_pending || weight?.progress != null) ? "downloading" : "missing";

export const offlineModelGroups = { llama: "quality" };

export const offlineModelChoices = llamaWeights =>
    [...llamaWeights].sort((a, b) => rank(a.id) - rank(b.id))
        .map(weight => ({ id: weight.id, kind: "llama", group: offlineModelGroups.llama, status: weightStatus(weight) }));

const rank = id => {
    const index = llamaOrder.indexOf(id);
    return index === -1 ? llamaOrder.length : index;
};

export const offlineSelectedId = (selectedLlama, pendingLlama) => pendingLlama || selectedLlama || "";

export const offlineSelectActions = (id, choices, { selectedLlama, plamoAccepted }) => {
    const choice = choices.find(item => item.id === id);
    if (!choice) return [];
    if (needsPlamoConsent(id, plamoAccepted)) return [{ type: "open_consent", id }];
    if (choice.status === "missing") return [{ type: "download_llama", id }, { type: "pending_llama", id }];
    if (choice.status === "downloading") return [{ type: "pending_llama", id }];
    return id === selectedLlama ? [{ type: "clear_pending" }] : [{ type: "clear_pending" }, { type: "set_llama", id }];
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
export const offlineModelDetail = ({ selectedLlama, pendingLlama, failedLlama, llamaWeights, serverState, plamoAccepted }) => {
    const failed = failedLlama && llamaWeights.find(item => item.id === failedLlama && item.error);
    if (failed) return { key: `config_page.models.${failed.error}`, values: {} };
    const waiting = pendingLlama && llamaWeights.find(item => item.id === pendingLlama);
    if (waiting) return { key: "config_page.models.downloading_model", values: { model: offlineModelName(waiting.id), progress: `${Math.round(waiting.progress ?? 0)}%` } };
    if (!selectedLlama) return null;
    if (needsPlamoConsent(selectedLlama, plamoAccepted)) return { key: `${prefix}.reason.license_required`, values: {} };
    const { state, reason } = serverState ?? {};
    if (state === "unavailable") return { key: `${prefix}.reason.${reason ?? "unknown"}`, values: {} };
    if (state === "starting" || state === "ready") return { key: `${prefix}.state.${state}`, values: {} };
    return { key: `${prefix}.state.stopped`, values: {} };
};
