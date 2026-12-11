import test from "node:test";
import assert from "node:assert/strict";
import { languageLabel } from "../../../locales/languageLabel.js";
import tags from "../../../native/data/language_names.json" with { type: "json" };

test("the language picker keeps the English index and uses the current locale", () => {
    for (const [key, tag] of Object.entries(tags)) {
        assert.equal(languageLabel(key, "en", true), key);
        for (const locale of ["ja", "ko", "zh-Hans", "zh-Hant"]) {
            const localized = new Intl.DisplayNames(locale, { type: "language", fallback: "none" }).of(tag) ?? key;
            assert.equal(languageLabel(key, locale), localized);
            assert.equal(languageLabel(key, locale, true), key === localized ? key : `${key} · ${localized}`);
        }
    }
    assert.notEqual(languageLabel("Chinese Simplified", "ja"), languageLabel("Chinese Traditional", "ja"));
    assert.equal(languageLabel("Loading...", "ja"), "Loading...");
});
