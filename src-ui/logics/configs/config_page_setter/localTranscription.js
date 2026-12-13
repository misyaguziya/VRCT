// AI Transcription (Local): each side's model is a Whisper weight (shared by the sides, the side's speech
// model "") or a speech.cpp model. Menus hold "whisper:<weight>" for the former, the model id for the latter.
const WHISPER = "whisper:";

// Display names and a localized trait for known speech.cpp models; unknown ids fall back to the id.
const speechModelNames = {
    "haas-ja-v1.0": { name: "Haas-ja v1.0", trait: "ja_fast" },
    "qwen3-asr-1.7b": { name: "Qwen3-ASR 1.7B", trait: "multilingual" },
    "cohere-transcribe-2.0": { name: "Cohere 2.0 Q8_0", trait: "multilingual" },
    "cohere-transcribe-2.0-q4k": { name: "Cohere 2.0 Q4_K", trait: "multilingual" },
    "cohere-transcribe-2.0-nano": { name: "Cohere 2.0 Nano", trait: "multilingual" },
    "kanaria-v1.0": { name: "Kanaria v1.0" },
    "klab-asr-v1.0": { name: "KLab-ASR v1.0" },
    "qwen3-asr-0.6b": { name: "Qwen3-ASR 0.6B", trait: "multilingual" },
    "parakeet-tdt-0.6b-v3": { name: "Parakeet v3", trait: "european" },
    "parakeet-tdt_ctc-0.6b-ja-dialogue": { name: "Parakeet ja dialogue" },
};
export const speechModelInfo = (id, languageCount = 0) => {
    const known = speechModelNames[id];
    return { name: known?.name ?? id, trait: known?.trait ?? (languageCount > 1 ? "multilingual" : null), count: languageCount };
};

// A model's short name: "Whisper base", "Haas-ja v1.0"
export const localModelName = id => id.startsWith(WHISPER) ? `Whisper ${id.slice(WHISPER.length)}` : speechModelInfo(id).name;

// The menu value of a side: its speech.cpp model, else the Whisper weight
export const sideModelId = (speechModel, whisperWeight) => speechModel || (whisperWeight ? `${WHISPER}${whisperWeight}` : "");

// What choosing `id` writes: the side's speech model, and the shared Whisper weight for a Whisper choice
export const sideModelSelection = id => id.startsWith(WHISPER)
    ? { speechModel: "", whisperWeight: id.slice(WHISPER.length) }
    : { speechModel: id, whisperWeight: null };

// The installed models a side can choose: Whisper weights, then speech.cpp models. `current` stays in the
// list when it is not installed, so the menu still shows what is set.
export const localModelChoices = (whisperWeights, speechWeights, current) => {
    const choices = [
        ...whisperWeights.filter(weight => weight.is_downloaded).map(weight => ({ id: `${WHISPER}${weight.id}`, kind: "whisper" })),
        ...speechWeights.filter(weight => weight.is_downloaded).map(weight => ({ id: weight.id, kind: "speech" })),
    ];
    if (current && !choices.some(choice => choice.id === current)) {
        choices.push({ id: current, kind: current.startsWith(WHISPER) ? "whisper" : "speech", missing: true });
    }
    return choices;
};

// model id (Whisper weight or speech.cpp model) -> the sides on local transcription with it, from the routes
export const localModelSides = routes => {
    const sides = {};
    for (const side of ["mic", "speaker"]) {
        const route = routes?.[side];
        if (route?.engine === "Whisper" && route.model) (sides[route.model] ??= []).push(side);
    }
    return sides;
};

// A speech.cpp model's server state from speech_server_state.models; null when stopped or not sent.
export const speechModelStatus = (serverState, modelId) => {
    const status = modelId ? serverState?.models?.[modelId] : null;
    return status && status.state !== "stopped" ? status : null;
};
