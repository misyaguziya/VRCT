import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const moduleUrl = source => `data:text/javascript;base64,${Buffer.from(source).toString("base64")}`;
const depsUrl = moduleUrl(`
    export const history = [];
    export const requests = [];
    export const useStore_MessageLogs = () => ({
        addMessageLogs: entry => history.push(entry),
        updateMessageLogs: update => {
            const items = update({ data: history });
            history.splice(0, history.length, ...items);
        },
    });
    export const useStore_MessageInputValue = () => ({});
    export const useStdoutToPython = () => ({
        asyncStdoutToPython: (path, data) => requests.push({ path, data }),
    });
    export const useI18n = () => ({});
    export const store = {};
`);
const { history, requests } = await import(depsUrl);
const source = readFileSync(new URL("./useMessage.js", import.meta.url), "utf8")
    .replace(/"@(?:store|useStdoutToPython|useI18n)"/g, JSON.stringify(depsUrl))
    .replace('"./transcriptionNotice.js"', JSON.stringify(new URL("./transcriptionNotice.js", import.meta.url).href));
const { useMessage } = await import(moduleUrl(source));
const { sendMessage, resendMessage, messageInputFromHistory, updateSentMessageLogById, addSentMessageLog } = useMessage();

const typed = String.raw`Visit [Moon Garden] near \[the sign\].`;

function completeLastMessage(original, translations) {
    const { path, data } = requests.at(-1);
    assert.equal(path, "/run/send_message_box");
    assert.deepEqual(Object.keys(data), ["id", "message"]);
    updateSentMessageLogById({ id: data.id, original: { message: original, transliteration: [] }, translations });
    return history.at(-1);
}

test("resending uses the original brackets and escapes after the display is updated", () => {
    sendMessage(typed);
    const pending = history.at(-1);
    assert.equal(pending.messages.original.message, typed);
    const display = "Visit Moon Garden near [the sign].";
    const translations = [{ message: "See Moon Garden by [the sign].", transliteration: [] }];
    const sent = completeLastMessage(display, translations);
    assert.equal(sent.status, "ok");
    assert.equal(sent.created_at, pending.created_at);
    assert.equal(sent.messages.original.message, display);
    assert.deepEqual(sent.messages.translations, translations);
    assert.equal(messageInputFromHistory(sent), typed);
    resendMessage(sent);
    assert.equal(requests.at(-1).data.message, typed);
    assert.notEqual(requests.at(-1).data.id, sent.id);
    assert.equal(history.at(-1).messages.original.message, typed);
});

test("history without the submitted text resends the displayed original", () => {
    const original = { message: "Existing history entry", transliteration: [] };
    addSentMessageLog({ original });
    const entry = history.at(-1);
    assert.equal(Object.hasOwn(entry, "submittedMessage"), false);
    resendMessage(entry);
    assert.equal(requests.at(-1).data.message, original.message);
});

test("unchanged originals and the resend payload retain literal syntax when protection is off", () => {
    sendMessage(typed);
    const sent = completeLastMessage(typed, [{ message: "Translation with literal brackets.", transliteration: [] }]);
    assert.equal(sent.messages.original.message, typed);
    resendMessage(sent);
    assert.equal(requests.at(-1).data.message, typed);
    assert.equal(completeLastMessage(typed, []).messages.original.message, typed);
});
