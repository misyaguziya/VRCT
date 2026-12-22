import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import yaml from "js-yaml";
import { translator_status, ctranslate2_weight_type_status, llama_weight_type_status } from "../ui_configs.js";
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
    const ct2 = "nllb-200-distilled-600M-ct2-int8";
    for (const locale of ["ja", "en", "ko", "zh-Hans", "zh-Hant"]) {
        const strings = yaml.load(readFileSync(new URL(`../../../locales/${locale}.yml`, import.meta.url), "utf8"));
        const t = key => key.split(".").reduce((value, part) => value[part], strings);
        const name = translationEngineName(engine.id, t);
        for (const [llama, expected] of [["", "NLLB-200 distilled 600M"], ["hy-mt3-1.8b", "Hy-MT3 1.8B"]]) {
            const model = selectedTranslationModel(engine.id, key => key === "SelectedLlamaModel" ? llama : ct2);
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
        "m2m100_418M-ct2-int8": "M2M100 418M",
        "m2m100_1.2B-ct2-int8": "M2M100 1.2B",
        "nllb-200-distilled-600M-ct2-int8": "NLLB-200 distilled 600M",
        "nllb-200-distilled-1.3B-ct2-int8": "NLLB-200 distilled 1.3B",
        "nllb-200-3.3B-ct2-int8": "NLLB-200 3.3B",
        "nllb-200-distilled-600m-q4_k_m": "NLLB-200 distilled 600M Q4_K_M (nllb.cpp)",
    };
    const selected = (llama, ct2) => selectedTranslationModel("CTranslate2", key => ({
        SelectedLlamaModel: llama, SelectedCTranslate2WeightType: ct2,
    })[key]);
    for (const { id } of llama_weight_type_status) {
        const backend = id === "nllb-200-distilled-600m-q4_k_m" ? "nllb.cpp" : "llama.cpp";
        assert.deepEqual(selected(id, ctranslate2_weight_type_status[0].id), { id, name: names[id], backend });
    }
    for (const { id } of ctranslate2_weight_type_status) {
        assert.deepEqual(selected("", id), { id, name: names[id], backend: "CTranslate2" });
    }
    assert.equal(selected("", ""), null);
    assert.equal(selected("", "custom-ct2").name, "custom-ct2");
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
