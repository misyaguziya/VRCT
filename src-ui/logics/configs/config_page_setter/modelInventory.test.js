import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createInstance } from "i18next";
import yaml from "js-yaml";
import { formatModelLanguages, getInstalledModelBytes, getModelStatus, reconcileWeights, splitModelRows } from "./modelInventory.js";

test("model rows list five language names and show the localized count at six", async () => {
    const languages = ["Japanese", "English", "French", "German", "Spanish", "Italian"];
    for (const [locale, expected] of [["ja", "多言語（6言語）"], ["en", "Multilingual (6 languages)"]]) {
        const file = new URL(`../../../../locales/${locale}.yml`, import.meta.url);
        const translation = yaml.load(readFileSync(file, "utf8"));
        const t = await createInstance().init({ lng: locale, resources: { [locale]: { translation } } });
        assert.equal(formatModelLanguages(languages.slice(0, 5), t), "Japanese, English, French, German, Spanish");
        assert.equal(formatModelLanguages(languages, t), expected);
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

test("rows are split by family so speech.cpp models never land in the CTranslate2 list", () => {
    const rows = ["whisper", "speech", "m2m100", "nllb", "other"].map(family => ({ id: family, family }));
    const { whisper, speech, ctranslate2 } = splitModelRows(rows);
    assert.deepEqual(whisper.map(r => r.id), ["whisper"]);
    assert.deepEqual(speech.map(r => r.id), ["speech"]);
    assert.deepEqual(ctranslate2.map(r => r.id), ["m2m100", "nllb"]);
});

test("a speech model is in use when the backend says so, not by a single selected id", () => {
    const weight = { id: "haas-ja-v1.0", is_downloaded: true };
    assert.equal(getModelStatus(weight, { in_use: true }), "in_use");
    assert.equal(getModelStatus(weight, { in_use: false }), "downloaded");
});
