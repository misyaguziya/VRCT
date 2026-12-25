import { useEffect, useRef, useState } from "react";
import clsx from "clsx";
import { useI18n } from "@useI18n";
import { useVr } from "@logics_configs";
import { useKeyboardTriggerLevel } from "@logics_common";
import { useStdoutToPython } from "@useStdoutToPython";
import styles from "./VrKeyboardWindow.module.scss";

// キーボードを開閉するコントローラのショートカット (off は手首のランチャーからだけ開く)
const SHORTCUTS = ["off", "stick_double", "menu_long", "menu_double"];

// つまみを引いて選ぶ値 (min〜max を step ごと)。動かす間に何度も送る (すぐ見た目に出る)
const Slider = ({ label, value, min, max, step, format, onChange }) => {
    const track = useRef(null);
    const [drag, setDrag] = useState(null);
    const valueAt = (event) => {
        const r = track.current.getBoundingClientRect();
        const x = Math.min(1, Math.max(0, (event.clientX - r.left) / r.width));
        return Number((min + Math.round((x * (max - min)) / step) * step).toFixed(2));
    };
    const onMouseDown = (event) => {
        if (event.button !== 0) return;
        event.preventDefault();
        let last = valueAt(event);
        setDrag(last);
        onChange(last);
        const move = (e) => {
            const v = valueAt(e);
            if (v === last) return;
            last = v;
            setDrag(v);
            onChange(v);
        };
        const up = () => {
            window.removeEventListener("mousemove", move);
            window.removeEventListener("mouseup", up);
            setDrag(null);
        };
        window.addEventListener("mousemove", move);
        window.addEventListener("mouseup", up);
    };
    const shown = drag ?? value;
    const at = `${((shown - min) / (max - min)) * 100}%`;
    return <>
        <div ref={track} className={styles.slider} role="slider" aria-label={label} aria-valuemin={min} aria-valuemax={max} aria-valuenow={shown}
            onMouseDown={onMouseDown}>
            <span className={styles.slider_fill} style={{ width: at }} />
            <span className={styles.slider_thumb} style={{ left: at }} />
        </div>
        <span className={styles.setting_value}>{format(shown)}</span>
    </>;
};

// キーが反応するトリガーの深さ: 0 は SteamVR に任せる、自分で調整するときはこの値から始める。
// 上限は 95% (最後まで引いても 1.0 に届かないトリガーで、この設定ごと押せなくならないように)
const TRIGGER_DEPTH_START = 40;
const TRIGGER_DEPTH_MIN = 5;
const TRIGGER_DEPTH_MAX = 95;
const TRIGGER_LEVEL_POLL_MS = 100;

// 「自分で調整」の間だけ、トリガーの今の押し込みを読み続けて反応位置と並べて見せる
const TriggerDepth = ({ depth, onSave }) => {
    const { t } = useI18n();
    const { asyncStdoutToPython } = useStdoutToPython();
    const { currentKeyboardTriggerLevel } = useKeyboardTriggerLevel();
    const dragging = useRef(false);
    const [draft, setDraft] = useState(null);
    useEffect(() => {
        const timer = setInterval(() => asyncStdoutToPython("/get/data/keyboard_trigger_level"), TRIGGER_LEVEL_POLL_MS);
        return () => clearInterval(timer);
    }, []);
    const level = currentKeyboardTriggerLevel.data;
    const shown = draft ?? depth;
    const cancel = () => {
        dragging.current = false;
        setDraft(null);
    };
    return <div className={styles.trigger_details}>
        <div className={styles.trigger_readings}>
            <span><i className={styles.trigger_thumb_key} aria-hidden="true" />{t("vr_panel.keyboard.trigger_activation")} <b>{shown}%</b></span>
            <span><i className={styles.trigger_fill_key} aria-hidden="true" />{t("vr_panel.keyboard.trigger_current")} <b>{level == null ? t("vr_panel.keyboard.trigger_unavailable") : `${level}%`}</b></span>
        </div>
        <div className={styles.trigger_scale}>
            <span aria-hidden="true">{t("vr_panel.keyboard.trigger_shallow")}</span>
            <div className={styles.trigger_slider} style={{ "--minimum": TRIGGER_DEPTH_MIN / 100, "--remaining": (100 - TRIGGER_DEPTH_MAX) / 100 }}>
                <div className={styles.trigger_track} aria-hidden="true">
                    {level != null && <span className={styles.trigger_fill} style={{ width: `${level}%` }} />}
                </div>
                <input type="range" min={TRIGGER_DEPTH_MIN} max={TRIGGER_DEPTH_MAX} step={1} value={shown}
                    aria-label={t("vr_panel.keyboard.trigger_activation")} aria-valuetext={`${shown}%`} data-vr-hoverable=""
                    onPointerDown={(event) => { if (event.button === 0) dragging.current = true; }}
                    onChange={(event) => {
                        const value = event.currentTarget.valueAsNumber;
                        if (dragging.current) setDraft(value);
                        else if (value !== depth) onSave(value);
                    }}
                    onPointerUp={(event) => {
                        if (!dragging.current) return;
                        const value = event.currentTarget.valueAsNumber;
                        cancel();
                        // レーザー入力を中断すると、ネイティブ側から画面外に mouse up が届く。
                        if (!(event.clientX < -1000 && event.clientY < -1000) && value !== depth) onSave(value);
                    }}
                    onPointerCancel={cancel} onLostPointerCapture={cancel} />
            </div>
            <span aria-hidden="true">{t("vr_panel.keyboard.trigger_deep")}</span>
        </div>
    </div>;
};

// 歯車のパネル: キーボードだけの設定 (VR 設定ウィンドウには置かない)。歯車の下に右寄せ、縦1列。
// press: キーと同じ押し方 (音を鳴らして handler)
export const KeyboardSettings = ({ press, onClose }) => {
    const { t } = useI18n();
    const { currentKeyboardOpacity, setKeyboardOpacity, currentIsEnabledKeyboardKeySound, toggleIsEnabledKeyboardKeySound,
        currentKeyboardKeySoundVolume, setKeyboardKeySoundVolume, currentIsEnabledKeyboardTypingIndicator,
        toggleIsEnabledKeyboardTypingIndicator, currentKeyboardShortcut, setKeyboardShortcut, currentKeyboardTriggerDepth, setKeyboardTriggerDepth } = useVr();
    const depth = Number(currentKeyboardTriggerDepth.data) || 0;
    const depth_label = t("vr_panel.keyboard.trigger_depth");
    const last_custom_depth = useRef(TRIGGER_DEPTH_START);
    const pickDepthMode = (custom) => {
        if (custom === (depth > 0)) return;
        if (!custom) last_custom_depth.current = depth;
        setKeyboardTriggerDepth(custom ? last_custom_depth.current : 0);
    };
    // ショートカットの一覧はその行の下に広がる (パネルはスクロールするので、下に開く窓だと切れる)
    const [shortcuts_open, setShortcutsOpen] = useState(false);
    // 開き終わったら (広がる動きがなければすぐ)、選択肢が全部見える所まで1回だけ送る。その前に閉じたら送らない
    const shortcuts = useRef(null);
    useEffect(() => {
        if (!shortcuts_open) return;
        let is_closed = false;
        Promise.allSettled(shortcuts.current.getAnimations().map(animation => animation.finished))
            .then(() => { if (!is_closed) shortcuts.current.scrollIntoView({ block: "nearest" }); });
        return () => { is_closed = true; };
    }, [shortcuts_open]);
    const shortcut = SHORTCUTS.includes(currentKeyboardShortcut.data) ? currentKeyboardShortcut.data : "off";
    const percent = (v) => `${Math.round(v)}%`;
    const toggle = (label, sub, variable, onToggle) => (
        <button type="button" className={styles.setting} aria-pressed={variable.data === true} onMouseDown={press(onToggle, "soft", label)}>
            <span className={styles.setting_label}>{label}{sub && <span className={styles.setting_sub}>{sub}</span>}</span>
            <span className={clsx(styles.switch, { [styles.is_on]: variable.data === true })} aria-hidden="true" />
        </button>
    );
    return <div className={clsx(styles.menu, styles.settings_menu)} role="dialog" aria-label={t("vr_panel.keyboard.customize")}>
        <div className={styles.settings}>
            <div className={styles.setting}>
                <span className={styles.setting_label}>{t("vr_panel.keyboard.opacity")}</span>
                <Slider label={t("vr_panel.keyboard.opacity")} value={Number(currentKeyboardOpacity.data) * 100} min={20} max={100} step={5} format={percent}
                    onChange={(v) => setKeyboardOpacity(v / 100)} />
            </div>
            {toggle(t("vr_panel.keyboard.key_sound"), null, currentIsEnabledKeyboardKeySound, toggleIsEnabledKeyboardKeySound)}
            <div className={clsx(styles.setting, { [styles.is_off]: currentIsEnabledKeyboardKeySound.data !== true })}>
                <span className={styles.setting_label}>{t("vr_panel.keyboard.key_sound_volume")}</span>
                <Slider label={t("vr_panel.keyboard.key_sound_volume")} value={Number(currentKeyboardKeySoundVolume.data)} min={0} max={100} step={5} format={percent}
                    onChange={setKeyboardKeySoundVolume} />
            </div>
            {toggle(t("vr_panel.keyboard.typing_indicator"), t("vr_panel.keyboard.typing_indicator_desc"),
                currentIsEnabledKeyboardTypingIndicator, toggleIsEnabledKeyboardTypingIndicator)}
            <div className={clsx(styles.setting, styles.setting_wrap)}>
                <span className={styles.setting_label}>{depth_label}</span>
                <span className={styles.trigger_modes} role="group" aria-label={depth_label}>
                    {[["steamvr", false], ["custom", true]].map(([mode, custom]) => (
                        <button key={mode} type="button" aria-pressed={custom === (depth > 0)}
                            onMouseDown={press(() => pickDepthMode(custom), "soft", `trigger_depth:${mode}`)}
                            onClick={(event) => { if (event.detail === 0) pickDepthMode(custom); }}>
                            {t(`vr_panel.keyboard.trigger_depth_${mode}`)}
                        </button>
                    ))}
                </span>
            </div>
            {depth > 0 && <TriggerDepth depth={depth} onSave={setKeyboardTriggerDepth} />}
            <div className={clsx(styles.fold, { [styles.is_open]: shortcuts_open })}>
                <button type="button" className={styles.fold_head} aria-expanded={shortcuts_open} aria-haspopup="listbox"
                    onMouseDown={press(() => setShortcutsOpen(o => !o), "soft", "shortcut")}>
                    <span className={styles.setting_label}>{t("vr_panel.keyboard.shortcut")}</span>
                    <span className={styles.fold_current}>{t(`vr_panel.keyboard.shortcut_${shortcut}`)}</span>
                    <svg className={styles.fold_chevron} viewBox="0 0 20 20" aria-hidden="true"><path d="m4 7.5 6 6 6-6" /></svg>
                </button>
                <div ref={shortcuts} className={styles.fold_panel}>
                    <div className={styles.fold_inner}>
                        <div className={styles.fold_options} role="listbox" aria-label={t("vr_panel.keyboard.shortcut")}>
                            {SHORTCUTS.map((s) => (
                                <button key={s} type="button" role="option" aria-selected={s === shortcut} className={styles.fold_option}
                                    onMouseDown={press(() => { setKeyboardShortcut(s); setShortcutsOpen(false); }, "soft", `shortcut:${s}`)}>
                                    <svg viewBox="0 0 18 18" aria-hidden="true"><path d="m3 9.5 4 4L15 5" /></svg>
                                    <span>{t(`vr_panel.keyboard.shortcut_${s}`)}</span>
                                </button>
                            ))}
                        </div>
                    </div>
                </div>
            </div>
        </div>
        <button type="button" className={styles.settings_close} onMouseDown={press(onClose, "soft", "close")}>{t("common.close_button_label")}</button>
    </div>;
};
