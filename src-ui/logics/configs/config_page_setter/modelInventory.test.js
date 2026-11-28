import test from "node:test";
import assert from "node:assert/strict";
import { reconcileWeights } from "./modelInventory.js";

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
