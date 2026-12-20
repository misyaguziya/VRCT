import { test } from "node:test";
import assert from "node:assert/strict";
import { TOUR, placePopup, tourMove } from "./tour.js";

test("next goes step by step, moving to the settings' models tab and back, and the last one finishes", () => {
    const seen = [];
    let move = tourMove(0, "restart");
    while (!move.hide) {
        seen.push([TOUR[move.index].key, move.settings, move.tab]);
        move = tourMove(move.index, "next");
    }
    assert.deepEqual(seen, [
        ["listen", false, undefined],
        ["start", false, undefined],
        ["download", true, "models"],
        ["urls", false, undefined],
        ["key", false, undefined],
    ]);
});

test("skip closes it from any step; show again starts at the first step on the main page", () => {
    for (let i = 0; i < TOUR.length; i++) assert.deepEqual(tourMove(i, "skip"), { hide: true });
    assert.deepEqual(tourMove(3, "restart"), { index: 0, settings: false, tab: undefined });
});

const box = { width: 300, height: 160 };
const rect = (left, top, width, height) => ({ left, top, right: left + width, bottom: top + height });
const inside = (p, view) => p.left >= 8 && p.top >= 8 && p.left + box.width <= view.width - 8 && p.top + box.height <= view.height - 8;
const covers = (p, t) => p.left < t.right && t.left < p.left + box.width && p.top < t.bottom && t.top < p.top + box.height;

test("the popup stays in the window and off the target", () => {
    const view = { width: 640, height: 560 };
    for (const t of [rect(20, 80, 600, 90), rect(500, 10, 60, 32), rect(20, 380, 600, 120), rect(20, 200, 600, 200), rect(10, 100, 200, 400)]) {
        const p = placePopup(t, box, view);
        assert.ok(inside(p, view), JSON.stringify({ t, p }));
        assert.ok(!covers(p, t), JSON.stringify({ t, p }));
    }
    assert.equal(placePopup(rect(20, 80, 600, 90), box, view).side, "bottom");
    assert.equal(placePopup(rect(20, 380, 600, 120), box, view).side, "top");
});

test("a target as large as the window: the popup still stays in the window", () => {
    const view = { width: 400, height: 300 };
    const p = placePopup(rect(0, 0, 400, 300), box, view);
    assert.equal(p.side, "over");
    assert.ok(inside(p, view));
    assert.equal(placePopup(null, box, view).side, "center");
});
