import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createInstance } from "i18next";
import yaml from "js-yaml";
import catalogData from "../../../../native/data/model_catalog.json" with { type: "json" };
import schema from "../../../../native/data/config_schema.json" with { type: "json" };
import { filterModels } from "./modelFilters.js";
import { createModelLanguageFormatter, getModelLanguages } from "./modelLanguages.js";
import { offlineModelChoices } from "./offlineTranslation.js";

const readYaml = path => yaml.load(readFileSync(new URL(path, import.meta.url), "utf8"));
const tables = readYaml("../../../../native/data/translation_settings/languages/languages.yml");
const catalog = catalogData.models.map(model => ({ ...model, size: model.files.reduce((sum, file) => sum + file.size, 0) }));
const weights = Object.fromEntries(["whisper", "speech", "llama", "ct2"].map(kind => [
    kind, catalog.filter(model => kind === "ct2" ? ["m2m100", "nllb"].includes(model.family)
        : model.family === kind || (kind === "llama" && model.family === "nllb-cpp"))
        .map(({ id }) => ({ id })),
]));
const filter = (purpose, priority) => filterModels(weights, catalog, purpose, priority);
const ids = result => result.rows.map(row => row.weight.id);
const defaults = Object.fromEntries(schema.properties.map(({ name, default: value }) => [name, value]));

test("each purpose recommends two catalog models and identifies their audiences", () => {
    const tags = purpose => filter(purpose, "recommended").rows.map(row => [row.weight.id, row.tag]);
    assert.deepEqual(tags("recognition"), [
        ["small", "recommendation_audience.cpu"],
        ["cohere-transcribe-2.0-nano", "recommendation_audience.gpu"],
    ]);
    assert.deepEqual(tags("translation"), [
        ["plamo-3-translate-0.8b", "recommendation_audience.japanese_english"],
        ["nllb-200-distilled-600M-ct2-int8", "recommendation_audience.multilingual"],
    ]);
    for (const [purpose, total] of [["recognition", 19], ["translation", 9]]) {
        assert.equal(filter(purpose, "all").rows.length, total);
        assert.equal(filter(purpose, "recommended").total, total);
    }
});

test("the other filters keep the default, lightweight and quality tags", () => {
    const rowTag = (purpose, priority, id) => filter(purpose, priority).rows.find(row => row.weight.id === id).tag;
    assert.equal(rowTag("recognition", "all", "base"), "default_model");
    assert.equal(rowTag("recognition", "light", "small"), "model_priority.light");
    assert.equal(rowTag("recognition", "light", "cohere-transcribe-2.0-nano"), "model_priority.light");
    assert.equal(rowTag("translation", "all", "nllb-200-distilled-600M-ct2-int8"), "default_model");
    assert.equal(rowTag("translation", "quality", "plamo-3-translate-0.8b"), "model_priority.quality");
    assert.equal(rowTag("translation", "quality", "plamo-3-translate-2b"), "model_priority.quality");
});

test("the recommendation descriptions are available in all five UI languages", () => {
    const rows = ["recognition", "translation"].flatMap(purpose => filter(purpose, "recommended").rows);
    for (const locale of ["en", "ja", "ko", "zh-Hans", "zh-Hant"]) {
        const strings = readYaml(`../../../../locales/${locale}.yml`).config_page.models;
        assert.ok(strings.hint_recommended.trim(), locale);
        for (const { tag } of rows) {
            const [group, audience] = tag.split(".");
            assert.ok(strings[group][audience].trim(), `${locale}: ${tag}`);
        }
    }
});

test("lightweight downloads are sorted by bytes across families and include the exact 500 MB boundary", () => {
    assert.deepEqual(ids(filter("recognition", "light")), ["tiny", "base", "kanaria-v1.0", "small", "cohere-transcribe-2.0-nano"]);
    const limit = 500 * 1024 ** 2;
    const sample = [{ id: "over", size: limit + 1 }, { id: "exact", size: limit }, { id: "below", size: limit - 1 }];
    const local = { speech: sample.concat({ id: "unknown" }), whisper: [] };
    assert.deepEqual(ids(filterModels(local, sample, "recognition", "light")), ["below", "exact"]);
    assert.equal(filterModels(local, sample, "recognition", "all").total, 4);
});

test("recognition quality shows the five catalog selections across both engines", () => {
    const result = filter("recognition", "quality");
    assert.deepEqual(new Set(ids(result)), new Set(["large-v3", "haas-ja-v1.0", "qwen3-asr-1.7b", "cohere-transcribe-2.0", "klab-asr-v1.0"]));
    assert.equal(result.total, 19);
});

test("recognition quality follows catalog flags even when some entries are missing", () => {
    const local = { whisper: [{ id: "large-v3" }], speech: [{ id: "new-model" }] };
    assert.deepEqual(ids(filterModels(local, [], "recognition", "quality")), []);
    assert.deepEqual(ids(filterModels(local, [{ id: "new-model", high_accuracy: true }], "recognition", "quality")), ["new-model"]);
});

test("translation quality uses the offline translation menu's group", () => {
    const menu = offlineModelChoices(weights.llama, weights.ct2, defaults.CTRANSLATE2_WEIGHT_TYPE);
    assert.deepEqual(new Set(ids(filter("translation", "quality"))), new Set(menu.filter(item => item.group === "quality").map(item => item.id)));
});

const formatter = async locale => {
    const translation = readYaml(`../../../../locales/${locale}.yml`);
    const t = await createInstance().init({ lng: locale, resources: { [locale]: { translation } } });
    return createModelLanguageFormatter(locale, t);
};

test("language summaries reflect the source table for each family and only name supported languages", async () => {
    const format = await formatter("ja");
    const rows = [...filter("recognition", "all").rows, ...filter("translation", "all").rows];
    const summary = id => format(getModelLanguages(rows.find(row => row.weight.id === id), tables));
    assert.equal(summary("base"), "日本語・英語 ほか67言語");
    assert.equal(summary("haas-ja-v1.0"), "日本語のみ");
    assert.equal(summary("qwen3-asr-1.7b"), "日本語・英語 ほか26言語");
    assert.match(summary("parakeet-tdt-0.6b-v3"), /^英語・/);
    assert.equal(summary("plamo-3-translate-0.8b"), "日本語・英語 ほか51言語");
    assert.equal(summary("plamo-3-translate-2b"), "日本語・英語 ほか51言語");
    assert.equal(summary("nllb-200-distilled-600M-ct2-int8"), "日本語・英語 ほか200言語");
    assert.equal(summary("nllb-200-distilled-600m-q4_k_m"), "日本語・英語 ほか200言語");
});

test("different input and output languages stay separate even when their counts match", async () => {
    const row = { kind: "llama", weight: { id: "example" } };
    const source = { Japanese: "ja", English: "en" };
    const target = { English: "en", Korean: "ko" };
    const data = { LlamaCpp: { example: { source, target } } };
    const format = await formatter("ja");
    assert.equal(format(getModelLanguages(row, data)), "入力：日本語・英語 ／ 出力：英語・韓国語");
    data.LlamaCpp.example.target = { English: "English", Japanese: "Japanese" };
    assert.equal(format(getModelLanguages(row, data)), "日本語・英語");
});

test("language labels use the UI locale, including distinct Chinese scripts and full details", async () => {
    const group = { source: ["Chinese Simplified", "Chinese Traditional", "Japanese", "English", "Korean"] };
    for (const [locale, first] of [["en", "English"], ["ja", "日本語"], ["ko", "한국어"],
        ["zh-Hans", new Intl.DisplayNames("zh-Hans", { type: "language" }).of("zh-Hans")],
        ["zh-Hant", new Intl.DisplayNames("zh-Hant", { type: "language" }).of("zh-Hant")]]) {
        const format = await formatter(locale);
        assert.ok(format(group).startsWith(first), locale);
        assert.ok(format(group).includes("3"), locale);
        const details = format(group, true);
        const display = new Intl.DisplayNames(locale, { type: "language" });
        for (const code of ["zh-Hans", "zh-Hant", "ja", "en", "ko"]) assert.ok(details.includes(display.of(code)), locale);
        assert.equal(format({ source: [] }), "");
    }
});
