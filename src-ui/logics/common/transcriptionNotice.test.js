import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import yaml from "js-yaml";

const moduleUrl = source => `data:text/javascript;base64,${Buffer.from(source).toString("base64")}`;
// Use the real notification callback, with the store and Vite aliases replaced.
const depsUrl = moduleUrl(`
    import i18next from ${JSON.stringify(import.meta.resolve("i18next"))};
    export const i18n = i18next.createInstance();
    export const messages = [];
    export const useI18n = () => ({ i18n });
    export const useStore_MessageLogs = () => ({ addMessageLogs: message => messages.push(message) });
    export const useStore_MessageInputValue = () => ({});
    export const useStdoutToPython = () => ({});
    export const store = {};
`);
const { i18n, messages: logged } = await import(depsUrl);
const source = readFileSync(new URL("./useMessage.js", import.meta.url), "utf8")
    .replace(/"@(?:store|useStdoutToPython|useI18n)"/g, JSON.stringify(depsUrl))
    .replace('"./transcriptionNotice.js"', JSON.stringify(new URL("./transcriptionNotice.js", import.meta.url).href));
const { useMessage } = await import(moduleUrl(source));
const { addSystemMessageLog_FromBackend: addNotice } = useMessage();

function displayedNotice(payload) {
    addNotice(payload);
    const entries = logged.splice(0);
    assert.equal(entries.length, 1);
    assert.equal(entries[0].category, "system");
    return entries[0].messages.original.message;
}

const mockSensitiveData = "https://example.invalid/?key=mock-api-key&lang=mock-query mock-transcript";
const notice = google_failure => ({ message: mockSensitiveData, google_failure });

const locales = ["ja", "en", "ko", "zh-Hans", "zh-Hant"];
const resources = Object.fromEntries(locales.map(locale => [
    locale, { translation: yaml.load(readFileSync(new URL(`../../../locales/${locale}.yml`, import.meta.url), "utf8")) },
]));
await i18n.init({ resources, lng: "en", fallbackLng: false });

for (const locale of locales) {
    test(`Google stop notices are localized and use safe fields in ${locale}`, async () => {
        await i18n.changeLanguage(locale);
        const messages = ["http", "timeout", "connection", "response", "request", "redirect"].map(reason =>
            displayedNotice(notice({ reason, status: 400, details: mockSensitiveData }))
        );
        assert.match(messages[0], /HTTP 400/);
        if (locale === "en") {
            assert.equal(messages[0], "Google speech recognition stopped. Google returned HTTP 400.");
        }
        assert.equal(new Set(messages).size, messages.length);
        for (const message of messages) {
            assert.doesNotMatch(message, /mock-|\?|https?:\/\//);
        }
        assert.equal(displayedNotice(notice({ reason: "http", status: mockSensitiveData })), messages[4]);
        assert.equal(displayedNotice(notice({ reason: mockSensitiveData })), messages[4]);
    });

    test(`a failed cleanup and Google HTTP 400 appear together in one ${locale} notice`, async () => {
        await i18n.changeLanguage(locale);
        const payload = { ...notice({ reason: "http", status: 400 }), error_code: "CLEANUP_TIMEOUT" };
        const strings = resources[locale].translation.common_error.google_transcription_stopped;
        const message = displayedNotice(payload);
        assert.match(message, /HTTP 400/);
        assert.notEqual(message, displayedNotice(notice(payload.google_failure)));
        assert.ok(message.endsWith(strings.cleanup_timeout));
        assert.doesNotMatch(message, /mock-|\?|https?:\/\//);
    });
}

test("other backend messages keep their existing wording", () => {
    assert.equal(displayedNotice({ message: "existing message" }), "existing message");
    assert.equal(displayedNotice({ error_code: "CLEANUP_TIMEOUT", message: "Audio transcription cleanup timed out" }),
        "Audio transcription cleanup timed out");
});
