import test from "node:test";
import assert from "node:assert/strict";
import { usedSpeechLanguages } from "./usedSpeechLanguages.js";

const slot = (language, enable = true) => ({ language, country: "x", enable });

test("your languages first, deduplicated, disabled and unsupported dropped", () => {
    const your = { 1: slot("Japanese") };
    const target = { 1: slot("English"), 2: slot("Japanese"), 3: slot("Korean", false), 4: slot("Klingon") };
    const models = { English: ["a"], Japanese: ["a"], Korean: ["a"] };
    assert.deepEqual(usedSpeechLanguages(your, target, models), ["Japanese", "English"]);
});

test("missing data yields an empty list", () => {
    assert.deepEqual(usedSpeechLanguages(undefined, undefined, undefined), []);
});
