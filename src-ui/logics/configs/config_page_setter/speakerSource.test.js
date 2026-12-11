import test from "node:test";
import assert from "node:assert/strict";
import { speakerOptions, speakerLabel, isSpeakerApp } from "./speakerSource.js";

test("speaker lists expose raw IDs only for their kind", () => {
    const ids = ["Headphones [Loopback]", "Music [Loopback].exe [Application]", "NoDevice"];
    const list = Object.fromEntries(ids.map(id => [id, id]));
    assert.deepEqual(speakerOptions(list, "device"), { [ids[0]]: "Headphones" });
    assert.deepEqual(speakerOptions(list, "app"), { [ids[1]]: "Music [Loopback].exe" });
    assert.deepEqual(speakerOptions({NoDevice: "NoDevice"}, "device"), {});
});

test("an offline application keeps its name without joining the current options", () => {
    const id = "Offline.exe [Application]";
    assert.equal(isSpeakerApp(id), true);
    assert.equal(speakerLabel(id), "Offline.exe");
    assert.deepEqual(speakerOptions({}, "app"), {});
});
