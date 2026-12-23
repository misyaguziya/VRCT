import { test } from "node:test";
import assert from "node:assert/strict";
import { inOrder } from "./inOrder.js";

test("a slow or failed send does not let the next one pass it", async () => {
    const arrived = [];
    const send = (n, ms, fails) => () => new Promise((resolve, reject) => setTimeout(() => {
        arrived.push(n);
        fails ? reject(new Error("refused")) : resolve(n);
    }, ms));
    const sent = [inOrder(send(1, 30)), inOrder(send(2, 10, true)), inOrder(send(3, 0))];
    assert.deepEqual((await Promise.allSettled(sent)).map((s) => s.value ?? s.reason.message), [1, "refused", 3]);
    assert.deepEqual(arrived, [1, 2, 3]);
});
