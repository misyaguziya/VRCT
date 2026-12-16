import test from "node:test";
import assert from "node:assert/strict";
import { CANCEL_ENDPOINT, readingDisplay, readingToggleEndpoint } from "./readingDisplay.js";

const otherOption = (option) => (option === "romaji" ? "hiragana" : "romaji");
const allOff = { romaji: false, hiragana: false };

test("an unavailable dictionary status preserves the selected options", () => {
    const result = readingDisplay(null, { romaji: true, hiragana: false });
    assert.deepEqual(result.options.romaji, { checked: true, downloading: false });
    assert.equal(result.notice, false);
    assert.equal(result.cancelEndpoint, null);
});

for (const option of ["romaji", "hiragana"]) {
    const other = otherOption(option);

    test(`clicking ${option} starts the dictionary download`, () => {
        // The only option that is checked starts disabled, so clicking it enables the setting.
        assert.equal(readingToggleEndpoint(option, false), `/set/enable/convert_message_to_${option}`);
        assert.equal(readingToggleEndpoint(option, true), `/set/disable/convert_message_to_${option}`);
    });

    test(`the ${option} area shows progress and cancel while downloading, then leaves only it checked`, () => {
        const initial = readingDisplay({ phase: "missing", percent: 0, romaji: false, hiragana: false }, allOff);
        assert.deepEqual(initial.options[option], { checked: false, downloading: false });
        assert.equal(initial.notice, true);
        assert.equal(initial.error, "missing");
        assert.equal(initial.cancelEndpoint, null);

        for (const [phase, percent] of [["downloading", 37], ["verifying", 100]]) {
            const dictionary = { phase, percent, romaji: option === "romaji", hiragana: option === "hiragana" };
            const view = readingDisplay(dictionary, allOff);
            // The clicked row replaces its checkbox with the progress and the cancel button.
            assert.deepEqual(view.options[option], { checked: false, downloading: true });
            assert.deepEqual(view.options[other], { checked: false, downloading: false });
            assert.equal(view.progress, percent);
            assert.equal(view.cancelEndpoint, CANCEL_ENDPOINT);
            assert.equal(view.notice, false);
        }

        for (const [phase, notice] of [["cancelled", false], ["offline", true], ["failed", true]]) {
            const view = readingDisplay({ phase, percent: 0, romaji: false, hiragana: false }, allOff);
            assert.deepEqual([view.options.romaji.checked, view.options.hiragana.checked], [false, false]);
            assert.deepEqual([view.options.romaji.downloading, view.options.hiragana.downloading], [false, false]);
            assert.equal(view.cancelEndpoint, null);
            assert.equal(view.notice, notice);
        }

        const done = readingDisplay(
            { phase: "ready", percent: 100, romaji: option === "romaji", hiragana: option === "hiragana" },
            { romaji: option === "romaji", hiragana: option === "hiragana" },
        );
        assert.deepEqual(done.options[option], { checked: true, downloading: false });
        assert.deepEqual(done.options[other], { checked: false, downloading: false });
        assert.equal(done.cancelEndpoint, null);
        assert.equal(done.notice, false);
    });
}

test("the dictionary notice names the saved options and the failure reason", () => {
    assert.equal(readingDisplay({ phase: "missing", romaji: true, hiragana: true }, allOff).target, "both");
    assert.equal(readingDisplay({ phase: "unavailable" }, allOff).notice, false);
    assert.equal(readingDisplay({ phase: "failed", reason: "disk_space", romaji: true }, allOff).error, "disk_space");
    assert.equal(readingDisplay({ phase: "failed", reason: "unknown", romaji: true }, allOff).error, "failed");
});

test.skip("the rendered checkbox and cancel button call the reading handlers", { skip: "needs a React renderer, which is not a dependency; no replacement was added" }, () => {
    // Renderer-only wiring: the decisions above are covered by readingDisplay and readingToggleEndpoint.
});
