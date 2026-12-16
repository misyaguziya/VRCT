export function isVrOverlayEnabled(vr) {
    return vr.currentIsEnabledOverlayVrPanel.data === true
        || vr.currentIsEnabledOverlaySmallLog.data === true
        || vr.currentIsEnabledOverlayLargeLog.data === true;
}
