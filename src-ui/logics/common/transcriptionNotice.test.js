import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import yaml from "js-yaml";
import { transcriptionNotice } from "./transcriptionNotice.js";

const mockSensitiveData = "https://example.invalid/?key=mock-api-key&lang=mock-query mock-transcript";
const notice = google_failure => ({ message: mockSensitiveData, google_failure });

const locales = ["ja", "en", "ko", "zh-Hans", "zh-Hant"];
for (const locale of locales) {
    test(`Google stop notices are localized and use safe fields in ${locale}`, () => {
        const strings = yaml.load(readFileSync(new URL(`../../../locales/${locale}.yml`, import.meta.url), "utf8"));
        const t = (key, args) => key.split(".").reduce((value, part) => value[part], strings)
            .replace("{{status}}", args?.status);
        const messages = ["http", "timeout", "connection", "response", "request"].map(reason =>
            transcriptionNotice(notice({ reason, status: 400, details: mockSensitiveData }), t)
        );
        assert.match(messages[0], /HTTP 400/);
        if (locale === "en") {
            assert.equal(messages[0], "Google speech recognition stopped. Google returned HTTP 400.");
        }
        assert.equal(new Set(messages).size, messages.length);
        for (const message of messages) {
            assert.doesNotMatch(message, /mock-|\?|https?:\/\//);
        }
        assert.equal(transcriptionNotice(notice({ reason: "http", status: mockSensitiveData }), t), messages[4]);
        assert.equal(transcriptionNotice(notice({ reason: mockSensitiveData }), t), messages[4]);
    });
}

test("other backend messages keep their existing wording", () => {
    assert.equal(transcriptionNotice({ message: "existing message" }, () => assert.fail()), "existing message");
});
