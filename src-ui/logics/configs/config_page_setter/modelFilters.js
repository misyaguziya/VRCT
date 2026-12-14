import schema from "../../../../native/data/config_schema.json" with { type: "json" };
import { offlineModelGroups } from "./offlineTranslation.js";

const defaultValue = key => schema.properties.find(property => property.name === key).default;
const recommended = {
    recognition: defaultValue("WHISPER_WEIGHT_TYPE"),
    translation: defaultValue("SELECTED_LLAMA_MODEL") || defaultValue("CTRANSLATE2_WEIGHT_TYPE"),
};
const kinds = { recognition: ["whisper", "speech"], translation: ["llama", "ct2"] };

export const filterModels = (weights, catalog, purpose, priority) => {
    const candidates = kinds[purpose].flatMap(kind => weights[kind].map(weight => {
        const model = catalog.find(item => item.id === weight.id);
        const traits = {
            recommended: weight.id === recommended[purpose],
            // The size column displays MB in units of 1024² bytes.
            light: Number.isFinite(model?.size) && model.size > 0 && model.size <= 500 * 1024 ** 2,
            quality: purpose === "recognition" ? model?.high_accuracy === true : offlineModelGroups[kind] === "quality",
        };
        return { weight, model, kind, traits };
    }));
    const rows = candidates.filter(row => priority === "all" || row.traits[priority]);
    if (priority === "light") rows.sort((a, b) => a.model.size - b.model.size);
    return { rows, total: candidates.length };
};
