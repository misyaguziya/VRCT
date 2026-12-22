import { isNllbCppModel, offlineModelName } from "../configs/config_page_setter/offlineTranslation.js";

// Service keys shared by the settings cards, their translations and the selected model settings.
const serviceByEngine = new Map(Object.entries({
    DeepL_API: "DeepL",
    Plamo_API: "Plamo",
    Gemini_API: "Gemini",
    OpenAI_API: "OpenAI",
    Groq_API: "Groq",
    OpenRouter_API: "OpenRouter",
    LMStudio: "LMStudio",
    Ollama: "Ollama",
    OpenAI_Compatible: "OpenAICompatible",
}));

export function translationEngineName(id, t) {
    if (id === "CTranslate2") return t("config_page.translation.section_label_ai_translation");
    const service = serviceByEngine.get(id);
    return service ? t(`config_page.translation.translation_services.services.${service}`) : id;
}

export function vrEngineLabel(engine, offlineModel, t) {
    if (engine?.id !== "CTranslate2") return engine?.label?.replace("\n", " ") ?? "";
    const name = translationEngineName(engine.id, t);
    return offlineModel ? `${name} · ${offlineModel.name}` : name;
}

export function selectedTranslationModel(engine, readSetting) {
    if (engine === "CTranslate2") {
        const llama = readSetting("SelectedLlamaModel");
        const id = llama || readSetting("SelectedCTranslate2WeightType");
        if (!id) return null;
        const backend = isNllbCppModel(id) ? "nllb.cpp" : llama ? "llama.cpp" : "CTranslate2";
        return { id, name: offlineModelName(id), backend };
    }
    const service = serviceByEngine.get(engine);
    if (!service || service === "DeepL") return null;
    const id = readSetting(`Selected${service}Model`);
    return id ? { id, name: id } : null;
}
