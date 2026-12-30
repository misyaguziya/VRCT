import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import yaml from "js-yaml";
import { translator_status, llama_weight_type_status } from "../ui_configs.js";
import { selectedTranslationModel, translationEngineName, vrEngineLabel } from "./translationEngineLabel.js";

const serviceEngines = {
    Plamo_API: "Plamo", Gemini_API: "Gemini", OpenAI_API: "OpenAI", Groq_API: "Groq",
    OpenRouter_API: "OpenRouter", LMStudio: "LMStudio", Ollama: "Ollama", OpenAI_Compatible: "OpenAICompatible",
};
const withoutModel = ["DeepL_API", "Google", "Bing", "Papago"];

test("all engine names match the settings in every UI language", () => {
    for (const locale of ["ja", "en", "ko", "zh-Hans", "zh-Hant"]) {
        const strings = yaml.load(readFileSync(new URL(`../../../locales/${locale}.yml`, import.meta.url), "utf8"));
        const t = key => key.split(".").reduce((value, part) => value[part], strings);
        const settings = strings.config_page.translation;
        const names = { CTranslate2: settings.section_label_ai_translation, Google: "Google", Bing: "Bing", Papago: "Papago" };
        for (const [engine, key] of Object.entries({ ...serviceEngines, DeepL_API: "DeepL" })) {
            names[engine] = settings.translation_services.services[key];
        }
        for (const { id } of translator_status) {
            assert.ok(names[id], `${locale}: ${id}`);
            assert.equal(translationEngineName(id, t), names[id]);
        }
    }
});

test("VR names the active offline model and localizes the same-language warning", () => {
    const engine = translator_status.find(item => item.id === "CTranslate2");
    for (const locale of ["ja", "en", "ko", "zh-Hans", "zh-Hant"]) {
        const strings = yaml.load(readFileSync(new URL(`../../../locales/${locale}.yml`, import.meta.url), "utf8"));
        const t = key => key.split(".").reduce((value, part) => value[part], strings);
        const name = translationEngineName(engine.id, t);
        for (const [llama, expected] of [["nllb-200-distilled-600m-q4_k_m", "NLLB-200 distilled 600M Q4_K_M"], ["hy-mt3-1.8b", "Hy-MT3 1.8B"]]) {
            const model = selectedTranslationModel(engine.id, () => llama);
            assert.equal(vrEngineLabel(engine, model, t), `${name} · ${expected}`);
        }
        assert.match(strings.vr_panel.language.same_reason, /\{\{ctranslate2\}\}/);
    }
});

test("local models retain their distinguishing size and full ID, with the selected GGUF taking priority", () => {
    const names = {
        "plamo-3-translate-0.8b": "PLaMo 3 Translate 0.8B",
        "plamo-3-translate-2b": "PLaMo 3 Translate 2B",
        "hy-mt3-1.8b": "Hy-MT3 1.8B",
        "nllb-200-distilled-600m-q4_k_m": "NLLB-200 distilled 600M Q4_K_M",
    };
    const selected = llama => selectedTranslationModel("CTranslate2", key => ({
        SelectedLlamaModel: llama,
    })[key]);
    for (const { id } of llama_weight_type_status) {
        const backend = id === "nllb-200-distilled-600m-q4_k_m" ? "nllb.cpp" : "llama.cpp";
        assert.deepEqual(selected(id), { id, name: names[id], backend });
    }
    assert.equal(selected("", ""), null);
});

test("switching service uses only its own confirmed model, including long server-provided IDs", () => {
    for (const [id, service] of Object.entries(serviceEngines)) {
        const model = `example/${service}-translation-model-2026-12-q4`;
        assert.deepEqual(selectedTranslationModel(id, key => {
            assert.equal(key, `Selected${service}Model`);
            return model;
        }), { id: model, name: model });
        assert.equal(selectedTranslationModel(id, () => ""), null);
    }
    for (const id of withoutModel) {
        assert.equal(selectedTranslationModel(id, () => assert.fail(id)), null);
    }
});

test("no UI language shows internal engine or model format names outside the license details", () => {
    const internalName = /(llama|whisper|speech|nllb)\.cpp|ggml|ct2|ctranslate/i;
    const check = (value, path) => {
        if (path.endsWith(".config_page.models.license")) return;
        if (value && typeof value === "object") {
            for (const [key, child] of Object.entries(value)) check(child, `${path}.${key}`);
        } else {
            // placeholder names such as {{ctranslate2}} are replaced before display
            assert.doesNotMatch(String(value).replace(/\{\{.*?\}\}/g, ""), internalName, path);
        }
    };
    for (const locale of ["ja", "en", "ko", "zh-Hans", "zh-Hant"]) {
        check(yaml.load(readFileSync(new URL(`../../../locales/${locale}.yml`, import.meta.url), "utf8")), locale);
    }
});
