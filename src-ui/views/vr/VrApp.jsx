import { useEffect, useRef, useState } from "react";
import { emit, listen } from "@tauri-apps/api/event";
import { getDefaultStore } from "jotai";

import { dynamicStoreRegistry } from "@store";
import { useStdoutToPython } from "@useStdoutToPython";
import { useIsOpenedConfigPage, useVrPanelKeyboardShortcut, useVrPanelWindows } from "@logics_common";

import {
    UiLanguageController,
    FontFamilyController,
} from "../app/_app_controllers";

import { useVr } from "@logics_configs";
import { VrLauncher } from "./VrLauncher";
import { VrLogWindow } from "./VrLogWindow";
import { VrKeyboardWindow } from "./VrKeyboardWindow";
import { VrPopupWindow } from "./VrPopupWindow";
import { VrToolbar } from "./VrToolbar";
import { VrTooltip } from "./VrTooltip";
import tooltip_styles from "./VrTooltip.module.scss";
import { keepNewestVrLayout, tooltipMarker } from "../../logics/common/vrPanelTooltip";
import { decodeOrdered } from "../../logics/common/vrPanelWire";
import { VR_WINDOWS_PATH, isUntouchedVrWindows, restoreVrWindows } from "../../logics/common/vrPanelWindows";

import styles from "./VrApp.module.scss";

// VR UI は1枚の画面外ウィンドウ (vr_layout.json の atlas) に各ウィンドウを並べて描く。
// Python 側 (models/overlay/overlay.py) が1回だけ撮影し、領域ごとに別のオーバーレイとして表示する。
// VRでは px で固定する (デスクトップのUI倍率 UiSizeController は使わない。
// 大きさはVR内で掴んで拡大縮小できる)。
// これより前に押されたショートカットでは開閉しない (VR 画面を開き直したときに送り直される分)
const SHORTCUT_FRESH_MS = 2000;

const Region = ({ layout, name, children }) => {
    const [x, y, w, h] = layout.regions[name];
    return (
        <div className={styles.region} data-vr-region={name} style={{ left: x, top: y, width: w, height: h }}>
            {children}
        </div>
    );
};

export const VrApp = () => {
    const atlas = useRef(null);
    // 並びはログの大きさで変わる (Python が決めて知らせる。models/overlay/overlay.py computeVrLayout)
    const { currentVrPanelLayout } = useVr();
    const layout = currentVrPanelLayout.data;
    const [atlas_width, atlas_height] = layout.atlas;
    const [, , panel_width, panel_height] = layout.regions.panel;
    const { asyncStdoutToPython } = useStdoutToPython();
    // 新しい並びで描き終えたら Python に知らせる (それまで撮ったフレームは表示に使われない)。
    // 並びはログの大きさで決まるので、ログの大きさを送る (全体の大きさはログを縮めても変わらないことがある)。
    // 描画が画面に反映されるのを待つため、2フレーム後に送る
    useEffect(() => {
        let second = null;
        const first = requestAnimationFrame(() => {
            second = requestAnimationFrame(() => asyncStdoutToPython("/run/vr_panel_layout_rendered", [panel_width, panel_height]));
        });
        return () => {
            cancelAnimationFrame(first);
            if (second !== null) cancelAnimationFrame(second);
        };
    }, [panel_width, panel_height]);
    // 開いているウィンドウはこの画面の中だけで持つ (同期される atom に置くとメインの値で上書きされる)。
    // 表示・非表示の結果だけを Python に伝える。一時ウィンドウは同時に1つだけ
    // 起動時はランチャーだけを出す (ログは必要なときにランチャーから開く)
    // キーボードは一時ウィンドウとは別に開く (言語・設定と同時に使える)
    const [windows, setWindows] = useState({ log: false, popup: null, keyboard: false });
    const reportWindows = (w) => asyncStdoutToPython(VR_WINDOWS_PATH, { log: w.log, popup: w.popup !== null, keyboard: w.keyboard });
    // メインの状態が届くまでは、何も開いていない最初の状態を送らない (メインが覚えている窓を、開き直す前に
    // 「全部閉じた」で上書きしない)。届いた後は、全部閉じていても送る
    const reported = useRef(false);
    useEffect(() => {
        if (!reported.current && isUntouchedVrWindows(windows)) return;
        reported.current = true;
        reportWindows(windows);
    }, [windows.log, windows.popup, windows.keyboard]);
    // 作り直した VR 画面 (VR UI の OFF → ON): メインの最初の状態が届いたら、覚えていたログ窓・キーボードを開き直し
    // (一度だけ)、その結果を必ず送る (戻さないポップアップが開いていたら、バックエンドに閉じたと伝わる)
    const [is_synced, setIsSynced] = useState(false);
    const { currentVrPanelWindows } = useVrPanelWindows();
    const restored = useRef(false);
    useEffect(() => {
        if (!is_synced || restored.current) return;
        restored.current = true;
        reported.current = true;
        const next = restoreVrWindows(windows, currentVrPanelWindows.data);
        setWindows(next);
        reportWindows(next);
    }, [is_synced]);

    // VR設定ウィンドウを開いている間は、デスクトップで設定画面を開いたのと同じ扱いにする
    // (メインがメイン機能を止め、閉じたら戻す。VrPanelSyncController)
    const is_settings_open = windows.popup === "settings";
    useEffect(() => {
        emit("vr-panel-config-page", is_settings_open);
    }, [is_settings_open]);
    // デスクトップ側で設定画面が閉じられたら、VR設定ウィンドウも閉じる
    const { currentIsOpenedConfigPage } = useIsOpenedConfigPage();
    const was_config_page_open = useRef(false);
    useEffect(() => {
        const is_open = currentIsOpenedConfigPage.data === true;
        if (was_config_page_open.current && !is_open) {
            setWindows(w => (w.popup === "settings" ? { ...w, popup: null } : w));
        }
        was_config_page_open.current = is_open;
    }, [currentIsOpenedConfigPage.data]);

    const toggleLog = () => setWindows(w => ({ ...w, log: !w.log }));
    const openLog = () => setWindows(w => ({ ...w, log: true }));
    // ログ窓が字幕の形なら開いておく (起動時と、字幕の形に変わったとき)
    const { currentOverlayVrPanelForm } = useVr();
    useEffect(() => {
        if (currentOverlayVrPanelForm.data !== "history") openLog();
    }, [currentOverlayVrPanelForm.data]);
    const togglePopup = (name) => setWindows(w => ({ ...w, popup: w.popup === name ? null : name }));
    const closePopup = () => setWindows(w => ({ ...w, popup: null }));
    const toggleKeyboard = () => setWindows(w => ({ ...w, keyboard: !w.keyboard }));
    const openKeyboard = () => setWindows(w => ({ ...w, keyboard: true }));
    // コントローラのショートカット: 押されるたびにキーボードを開閉 (開くと目の前に出る)。届くのは押された
    // 時刻で、古いもの (この画面を開き直したときに送り直される前の分) では開閉しない
    const { currentVrPanelKeyboardShortcut } = useVrPanelKeyboardShortcut();
    const shortcut_made = useRef(currentVrPanelKeyboardShortcut.data);
    useEffect(() => {
        const made = currentVrPanelKeyboardShortcut.data;
        if (made === shortcut_made.current) return;
        shortcut_made.current = made;
        if (Date.now() - made < SHORTCUT_FRESH_MS) toggleKeyboard();
    }, [currentVrPanelKeyboardShortcut.data]);

    return (
        <div ref={atlas} className={styles.atlas} style={{ width: atlas_width, height: atlas_height }}>
            <VrStateReceiver onSynced={() => setIsSynced(true)} />
            <VrPointerHover />
            <UiLanguageController />
            <FontFamilyController />

            <Region layout={layout} name="panel"><VrLogWindow is_open={windows.log} onClose={toggleLog} /></Region>
            <Region layout={layout} name="launcher"><VrLauncher windows={windows} toggleLog={toggleLog} openLog={openLog} togglePopup={togglePopup} toggleKeyboard={toggleKeyboard} openKeyboard={openKeyboard} /></Region>
            <Region layout={layout} name="popup"><VrPopupWindow popup={windows.popup} onClose={closePopup} /></Region>
            <Region layout={layout} name="toolbar"><VrToolbar /></Region>
            <Region layout={layout} name="keyboard">{windows.keyboard && <VrKeyboardWindow onClose={toggleKeyboard} />}</Region>
            <Region layout={layout} name="tooltip"><VrTooltip atlasRef={atlas} layout={layout} /></Region>
            {is_synced && <VrProbe region={layout.regions.keyboard} />}
        </div>
    );
};

// 窓を撮らない方式 (src-tauri/src/vr_panel.rs) で、撮った絵が今の画面のものかをバックエンドが確かめるための番号。
// メインの状態が届いてから、吹き出しと同じ目印で、キーボードのすぐ上のどの窓にも入らない所 (VR では透明) に描く。
// 目印を読む場所は native/vrct-overlay/src/layout.rs の probe_points
const VrProbe = ({ region: [x, y] }) => {
    const [number, setNumber] = useState(null);
    useEffect(() => {
        const unlisten = listen("vr-panel-probe", ({ payload }) => setNumber(payload));
        return () => { unlisten.then(f => f()); };
    }, []);
    if (number === null) return null;
    return <div className={tooltip_styles.marker} style={{ left: x, top: y - 8 }} data-vr-probe aria-hidden="true">
        {tooltipMarker(number, 0).map((bit, i) => <span key={i} style={{ background: bit ? "#fff" : "#000" }} />)}
    </div>;
};

// WebView2 はOSの本物のカーソル位置でホバーを判定するため、VRのポインタでは :hover が付かない。
// Python から届くポインタ位置 (この画面の論理px) にある要素へ data-vr-hover を付けて代わりにする。
// 両手で指しているときは、もう片方の手の要素に data-vr-hover2 (キーボードが両手で打てるように。
// 吹き出しは data-vr-hover の方だけを見る)
const HOVER_TARGET = "button, [data-vr-hoverable]";
const VrPointerHover = () => {
    useEffect(() => {
        const hovered = { "data-vr-hover": null, "data-vr-hover2": null };
        const mark = (attribute, xy) => {
            const element = xy ? document.elementFromPoint(xy.x, xy.y) : null;
            const target = element?.closest(HOVER_TARGET) ?? null;
            if (target === hovered[attribute]) return;
            hovered[attribute]?.removeAttribute(attribute);
            target?.setAttribute(attribute, "");
            hovered[attribute] = target;
        };
        const unlisten = listen("vr-panel-pointer", ({ payload }) => {
            mark("data-vr-hover", payload);
            mark("data-vr-hover2", payload?.second ?? null);
        });
        return () => { unlisten.then(f => f()); };
    }, []);
    return null;
};

// メインウィンドウから送られてくるatomの値を、このウィンドウのatomへそのまま反映する。
// 開いていた窓を含む状態を受け取ったら onSynced を呼ぶ
const VrStateReceiver = ({ onSynced }) => {
    useEffect(() => {
        const jotai = getDefaultStore();
        const unlisten = listen("vr-panel-state", ({ payload }) => {
            for (const [name, encoded] of Object.entries(payload)) {
                const value = decodeOrdered(encoded);
                const atom = dynamicStoreRegistry[`Atom_${name}`];
                if (atom) jotai.set(atom, previous => name === "VrPanelLayout" &&
                    keepNewestVrLayout(previous.data, value.data) === previous.data ? previous : value);
            }
            // 開いていた窓 (メインが覚えている分) が届いてから (1 つの atom の変化だけが先に届くことがある)
            if ("VrPanelWindows" in payload) onSynced();
        });
        // 受信の準備ができてから全状態を要求する (メインが先に起動していた場合)
        unlisten.then(() => emit("vr-panel-ready"));
        return () => { unlisten.then(f => f()); };
    }, []);
    return null;
};
