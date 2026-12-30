import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { updateBanner } from "./update.js";

const info = { version: "0.1.0-beta.2", url: "https://github.com/misyaguziya/VRCT/releases/tag/server-v0.1.0-beta.2" };

test("no newer version, a failed check or later: nothing", () => {
    assert.equal(updateBanner({ info: null }), null);
    assert.equal(updateBanner({ info, hidden: true }), null);
});

test("a newer version: its line and the buttons", () => {
    assert.deepEqual(updateBanner({ info }), { text: ["update_available", { version: "0.1.0-beta.2" }], actions: true, progress: null, error: null });
});

test("installing: the progress, no buttons", () => {
    const b = updateBanner({ info, installing: true, progress: { done: 5, total: 10 } });
    assert.deepEqual(b.text, ["update_installing"]);
    assert.equal(b.actions, false);
    assert.deepEqual(b.progress, { done: 5, total: 10 });
    // no size from the server: no bar
    assert.equal(updateBanner({ info, installing: true, progress: { done: 5, total: 0 } }).progress, null);
});

test("failed: the error, and the buttons again", () => {
    const b = updateBanner({ info, installing: false, error: "SHA-256 mismatch" });
    assert.equal(b.actions, true);
    assert.equal(b.error, "SHA-256 mismatch");
});

test("one version: Cargo.toml's, package.json the same, tauri.conf.json none", () => {
    const cargo = readFileSync(new URL("../src-tauri/Cargo.toml", import.meta.url), "utf8").match(/^version = "([^"]+)"/m)[1];
    const pkg = JSON.parse(readFileSync(new URL("../package.json", import.meta.url), "utf8")).version;
    const conf = JSON.parse(readFileSync(new URL("../src-tauri/tauri.conf.json", import.meta.url), "utf8"));
    assert.equal(pkg, cargo);
    assert.equal(conf.version, undefined);
});
