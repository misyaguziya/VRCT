import schema from "../../../../native/data/config_schema.json" with { type: "json" };
import { offlineModelGroups } from "./offlineTranslation.js";

const defaultValue = key => schema.properties.find(property => property.name === key).default;
const defaultModels = {
    recognition: defaultValue("WHISPER_WEIGHT_TYPE"),
    translation: defaultValue("SELECTED_LLAMA_MODEL") || defaultValue("CTRANSLATE2_WEIGHT_TYPE"),
};
const recommendationAudiences = new Map([
    ["small", "cpu"],
    ["cohere-transcribe-2.0-nano", "gpu"],
    ["plamo-3-translate-0.8b", "japanese_english"],
    ["nllb-200-distilled-600M-ct2-int8", "multilingual"],
]);
const kinds = { recognition: ["whisper", "speech"], translation: ["llama", "ct2"] };

export const filterModels = (weights, catalog, purpose, priority) => {
    const candidates = kinds[purpose].flatMap(kind => weights[kind].map(weight => {
        const model = catalog.find(item => item.id === weight.id);
        const audience = recommendationAudiences.get(weight.id);
        const traits = {
            recommended: Boolean(audience),
            // The size column displays MB in units of 1024² bytes.
            light: Number.isFinite(model?.size) && model.size > 0 && model.size <= 500 * 1024 ** 2,
            quality: purpose === "recognition" ? model?.high_accuracy === true : offlineModelGroups[kind] === "quality",
        };
        const tag = priority === "recommended" && audience ? `recommendation_audience.${audience}`
            : weight.id === defaultModels[purpose] ? "default_model"
            : traits.quality ? "model_priority.quality" : traits.light ? "model_priority.light" : null;
        return { weight, model, kind, traits, tag };
    }));
    const rows = candidates.filter(row => priority === "all" || row.traits[priority]);
    if (priority === "light") rows.sort((a, b) => a.model.size - b.model.size);
    return { rows, total: candidates.length };
};
