import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import yaml from "js-yaml";
import { formatModelSize, getInstalledModelBytes, getModelStatus, reconcileWeights, splitModelRows } from "./modelInventory.js";

test("model license labels are translated in every locale", () => {
    for (const locale of ["en", "ja", "ko", "zh-Hans", "zh-Hant"]) {
        const file = new URL(`../../../../locales/${locale}.yml`, import.meta.url);
        const { license } = yaml.load(readFileSync(file, "utf8")).config_page.models;
        assert.match(license.for_model, /\{\{model\}\}/, locale);
        for (const text of [license.commercial_use, license.usage.allowed, license.usage.conditional,
            license.usage.non_commercial, license.name, license.author, license.full_text, license.notice]) {
            assert.ok(typeof text === "string" && text.trim(), locale);
        }
    }
});

test("speech model license details resolve in every locale", () => {
    const catalog = JSON.parse(readFileSync(new URL("../../../../native/data/model_catalog.json", import.meta.url), "utf8"));
    const models = catalog.models.filter(model => model.family === "speech" && model.license_details);
    for (const locale of ["en", "ja", "ko", "zh-Hans", "zh-Hant"]) {
        const file = new URL(`../../../../locales/${locale}.yml`, import.meta.url);
        const { license } = yaml.load(readFileSync(file, "utf8")).config_page.models;
        for (const model of models) {
            const details = model.license_details;
            const texts = [license.changes, license.redistribution, license.sources];
            if (details.changes) texts.push(license.change_text[details.changes]);
            if (details.redistribution) texts.push(license.redistribution_text[details.redistribution]);
            for (const source of details.sources ?? []) texts.push(license.source_labels[source.label]);
            assert.ok(texts.every(text => typeof text === "string" && text.trim()), `${model.id} / ${locale}`);
        }
    }
});

test("inventory retains live progress until the worker is idle and preserves pending deletes", () => {
    const weight = { id: "base", progress: 76, awaiting_idle: true, is_deleting: true };
    const row = { id: "base", installed: false, downloading: true };
    const [active] = reconcileWeights([weight], [row]);
    assert.equal(active.progress, 76);
    assert.equal(active.awaiting_idle, true);
    assert.equal(active.is_deleting, true);
    const [idle] = reconcileWeights([active], [{ ...row, downloading: false }]);
    assert.equal(idle.progress, null);
    assert.equal(idle.is_pending, false);
    assert.equal(idle.awaiting_idle, false);
    assert.equal(idle.is_deleting, true);
});

test("total size counts every model's on-disk bytes, partial downloads included", () => {
    assert.equal(getInstalledModelBytes([]), 0);
    assert.equal(getInstalledModelBytes([
        { installed: true, bytes: 141 }, { installed: false, partial: true, bytes: 92 }, { installed: true, bytes: 600 },
    ]), 833);
});

test("model rows distinguish the selection, active downloads, and resumable files", () => {
    const weight = { id: "base" };
    const partial = { partial: true };
    assert.equal(getModelStatus(weight), "not_downloaded");
    assert.equal(getModelStatus(weight, partial), "partially_downloaded");
    assert.equal(getModelStatus({ ...weight, is_pending: true }, partial), "downloading");
    assert.equal(getModelStatus({ ...weight, progress: 0 }, partial), "downloading");
    assert.equal(getModelStatus({ ...weight, is_downloaded: true }, partial), "downloaded");
    assert.equal(getModelStatus({ ...weight, is_downloaded: true }, partial, "base"), "in_use");
    assert.equal(getModelStatus(weight, undefined, "base"), "not_downloaded", "a missing selection is not shown as in use");
});

test("rows are split by family and legacy CT2 models are excluded", () => {
    const rows = ["whisper", "speech", "m2m100", "nllb", "other"].map(family => ({ id: family, family }));
    const { whisper, speech, llama } = splitModelRows(rows);
    assert.deepEqual(whisper.map(r => r.id), ["whisper"]);
    assert.deepEqual(speech.map(r => r.id), ["speech"]);
    assert.ok(llama.every(row => row.family !== "m2m100" && row.family !== "nllb"));
});

test("a speech model is in use when the backend says so, not by a single selected id", () => {
    const weight = { id: "haas-ja-v1.0", is_downloaded: true };
    assert.equal(getModelStatus(weight, { in_use: true }), "in_use");
    assert.equal(getModelStatus(weight, { in_use: false }), "downloaded");
});

test("the space to free up is never rounded down", () => {
    const bytes = 100.01 * 1024 ** 2;
    assert.equal(formatModelSize(bytes, "en"), "100 MB");
    assert.equal(formatModelSize(bytes, "en", "ceil"), "100.1 MB");
});
