/// VRCT's models tab (logics/configs/config_page_setter/modelFilters.js): who each recommended model is for,
/// what "light" means, and which family counts as "higher accuracy" for translation (llama.cpp's, not CTranslate2's)
const RECOMMENDED = new Map([
    ["small", "cpu"],
    ["cohere-transcribe-2.0-nano", "gpu"],
    ["plamo-3-translate-0.8b", "japanese_english"],
    ["nllb-200-distilled-600M-ct2-int8", "multilingual"],
]);
export const PRIORITIES = ["all", "recommended", "light", "quality"];
const LIGHT_BYTES = 500 * 1024 ** 2;

/// The rows of one feature for a priority, with the tag each shows (filterModels): the catalog's order,
/// the light ones from the smallest
export function filterModels(models, priority) {
    const rows = models.map((model) => {
        const audience = RECOMMENDED.get(model.id);
        const traits = {
            recommended: Boolean(audience),
            light: model.size > 0 && model.size <= LIGHT_BYTES,
            // translation: VRCT's offline menu puts every llama.cpp model in its "quality" group, CTranslate2's in "light"
            quality: model.kind === "asr" ? model.high_accuracy : !model.ct2,
        };
        const tag = priority === "recommended" && audience ? `models.recommendation_audience.${audience}`
            : traits.quality ? "models.model_priority.quality" : traits.light ? "models.model_priority.light" : null;
        return { model, traits, tag };
    }).filter((row) => priority === "all" || row.traits[priority]);
    if (priority === "light") rows.sort((a, b) => a.model.size - b.model.size);
    return rows;
}

/// Where a CTranslate2 model runs, for its row: "CPU only" while the GPU cannot be used, else the
/// device of the loaded one (it falls back to the CPU when the GPU fails)
export function ct2Label(model, status, kind) {
    if (!model.ct2) return null;
    if (status.gpu.ct2_device === "cpu") return "cpu_only";
    const feature = status[kind];
    if (feature.model !== model.id || !feature.device) return null;
    return feature.device === "cuda" ? "running_gpu" : "running_cpu";
}
