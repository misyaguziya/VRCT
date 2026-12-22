import assert from "node:assert/strict";
import test from "node:test";
import { canInstallRelease } from "./releaseSelection.js";

test("install is unavailable before the releases load or when the channel has no releases", () => {
    assert.equal(canInstallRelease("", []), false);
    assert.equal(canInstallRelease("4.0.0", []), false);
    assert.equal(canInstallRelease("", [{ version: "" }]), false);
});

test("install accepts the selected version when it is in the filtered releases", () => {
    const releases = [{ version: "4.0.1" }, { version: "4.0.0" }];
    assert.equal(canInstallRelease(releases[0].version, releases), true);
    assert.equal(canInstallRelease("4.0.0", releases), true);
    assert.equal(canInstallRelease("4.0.2-beta.1", releases), false);
});
