// Languages the user uses in one preset tab (your languages first, then targets), limited to those
// speech.cpp has a model for. Disabled slots and duplicates are dropped.
export const usedSpeechLanguages = (yourLanguages, targetLanguages, selectableModels) => {
    const names = [yourLanguages, targetLanguages].flatMap(slots =>
        Object.values(slots ?? {}).filter(slot => slot?.enable).map(slot => slot.language));
    return [...new Set(names)].filter(name => isSupported(selectableModels, name));
};

const isSupported = (selectableModels, name) => (selectableModels?.[name]?.length ?? 0) > 0;

// Rows of the speech.cpp section: languages in use, then assigned, then waiting for a download, then added by hand.
// Each is shown only when some catalog model supports it.
export const speechRowLanguages = ({ used = [], assigned = {}, pending = {}, added = [], selectable }) =>
    [...new Set([...used, ...Object.keys(assigned), ...Object.keys(pending), ...added])]
        .filter(name => isSupported(selectable, name));

// Languages the "add language" menu offers: supported, but not shown yet.
export const addableSpeechLanguages = (selectable, shown) =>
    Object.keys(selectable ?? {}).filter(name => isSupported(selectable, name) && !shown.includes(name));

// Model ids supported by a language, installed first (catalog order kept inside each group).
export const speechModelChoices = (supportedIds, weights) => {
    const byId = new Map(weights.map(weight => [weight.id, weight]));
    const choices = supportedIds.map(id => {
        const weight = byId.get(id);
        return { id, status: weight?.is_downloaded ? "installed" : weight?.is_pending ? "downloading" : "missing" };
    });
    return [...choices.filter(c => c.status === "installed"), ...choices.filter(c => c.status !== "installed")];
};

// Display names and a localized trait for known models; unknown ids fall back to the id.
const speechModelNames = {
    "haas-ja-v1.0": { name: "Haas-ja v1.0", trait: "ja_fast" },
    "qwen3-asr-1.7b": { name: "Qwen3-ASR 1.7B", trait: "multilingual" },
    "cohere-transcribe-2.0": { name: "Cohere Transcribe 2.0 Q8_0", trait: "cohere_q8" },
    "cohere-transcribe-2.0-q4k": { name: "Cohere Transcribe 2.0 Q4_K", trait: "cohere_q4k" },
    "cohere-transcribe-2.0-nano": { name: "Cohere Transcribe 2.0 Nano Q8_0", trait: "cohere_nano" },
};
export const speechModelInfo = (id, languageCount = 0) => {
    const known = speechModelNames[id];
    return { name: known?.name ?? id, trait: known?.trait ?? (languageCount > 1 ? "multilingual" : null), count: languageCount };
};

// Pending assignments wait for a download. Once the model is installed they become an assignment (whole object, as the
// backend replaces everything); a cancelled or failed download drops them.
export const resolvePendingSpeech = (pending, weights, assigned) => {
    const byId = new Map(weights.map(weight => [weight.id, weight]));
    const remaining = {};
    let assignments = null;
    for (const [language, id] of Object.entries(pending)) {
        const weight = byId.get(id);
        if (weight?.is_downloaded) assignments = { ...(assignments ?? assigned), [language]: id };
        else if (!weight || (!weight.error && (weight.is_pending || weight.progress != null))) remaining[language] = id;
    }
    return { assignments, pending: remaining };
};

// Per-model server state from speech_server_state.models. null when stopped, unassigned, or the backend sends no per-model data.
export const speechRowStatus = (serverState, modelId) => {
    const status = modelId ? serverState?.models?.[modelId] : null;
    return status && status.state !== "stopped" ? status : null;
};

const SIDES = ["mic", "speaker"];
const enabledLanguages = slots => [...new Set(Object.values(slots ?? {}).filter(slot => slot?.enable).map(slot => slot.language))];

// The model a side recognizes a language with: the speaker's own entry ("" = none) before the microphone's.
// null = the selected engine.
export const speechSideModel = (micTable, speakerTable, language, side) => {
    const own = side === "speaker" ? speakerTable?.[language] : undefined;
    return (own ?? micTable?.[language]) || null;
};

// language -> the sides that hear it now: your languages on the microphone, targets on the speaker.
export const speechLanguageSides = (yourLanguages, targetLanguages) => {
    const sides = {};
    enabledLanguages(yourLanguages).forEach(language => { sides[language] = ["mic"]; });
    enabledLanguages(targetLanguages).forEach(language => { sides[language] = [...(sides[language] ?? []), "speaker"]; });
    return sides;
};

// What each side goes to now (as the backend decides): speech.cpp only when it has exactly one language
// and a model for it on that side; else the selected engine (model null, `multiple` when it has several).
export const speechRoutes = (yourLanguages, targetLanguages, micTable, speakerTable) =>
    [[SIDES[0], yourLanguages], [SIDES[1], targetLanguages]].map(([side, slots]) => {
        const languages = enabledLanguages(slots);
        const language = languages.length === 1 ? languages[0] : null;
        return { side, language, multiple: languages.length > 1, model: language ? speechSideModel(micTable, speakerTable, language, side) : null };
    });

// model id -> [{ language, sides }] it is assigned to (for the Models tab).
export const speechAssignedLanguages = (micTable, speakerTable) => {
    const result = {};
    const languages = new Set([...Object.keys(micTable ?? {}), ...Object.keys(speakerTable ?? {})]);
    languages.forEach(language => SIDES.forEach(side => {
        const id = speechSideModel(micTable, speakerTable, language, side);
        if (!id) return;
        const entries = result[id] ??= [];
        const entry = entries.find(item => item.language === language);
        if (entry) entry.sides.push(side);
        else entries.push({ language, sides: [side] });
    }));
    return result;
};
