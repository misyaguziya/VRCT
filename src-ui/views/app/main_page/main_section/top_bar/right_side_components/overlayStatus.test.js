import test from "node:test";
import assert from "node:assert/strict";
import { isVrOverlayEnabled } from "./overlayStatus.js";

test("the top bar shows enabled when the VR UI or either subtitle overlay is on", () => {
    const enabled = (panel, small, large) => isVrOverlayEnabled({
        currentIsEnabledOverlayVrPanel: { data: panel },
        currentIsEnabledOverlaySmallLog: { data: small },
        currentIsEnabledOverlayLargeLog: { data: large },
    });
    assert.equal(enabled(true, false, false), true);
    assert.equal(enabled(false, true, false), true);
    assert.equal(enabled(false, false, true), true);
    assert.equal(enabled(false, false, false), false);
});
