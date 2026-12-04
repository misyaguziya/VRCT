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
const TRIGGER_LEVEL_POLL_MS = 100;

// 「自分で調整」の間だけ、トリガーの今の押し込みを読み続けて反応位置と並べて見せる
const TriggerDepth = ({ depth, onChange }) => {
    const { t } = useI18n();
    const { asyncStdoutToPython } = useStdoutToPython();
    const { currentKeyboardTriggerLevel } = useKeyboardTriggerLevel();
    useEffect(() => {
        const timer = setInterval(() => asyncStdoutToPython("/get/data/keyboard_trigger_level"), TRIGGER_LEVEL_POLL_MS);
        return () => clearInterval(timer);
    }, []);
    const level = currentKeyboardTriggerLevel.data;
    const label = t("vr_panel.keyboard.trigger_activation");
    return <>
        <div className={styles.setting}>
            <span className={styles.setting_label}>{label}</span>
            <Slider label={label} value={depth} min={5} max={95} step={5} format={(v) => `${Math.round(v)}%`} onChange={onChange} />
        </div>
        <div className={styles.setting}>
            <span className={styles.setting_label}>{t("vr_panel.keyboard.trigger_current")}</span>
            <div className={styles.slider} role="meter" aria-label={t("vr_panel.keyboard.trigger_current")} aria-valuemin={0} aria-valuemax={100} aria-valuenow={level ?? undefined}>
                <span className={styles.slider_fill} style={{ width: `${level ?? 0}%` }} />
                <span className={styles.slider_thumb} style={{ left: `${depth}%` }} />
            </div>
            <span className={styles.setting_value}>{level == null ? t("vr_panel.keyboard.trigger_unavailable") : `${level}%`}</span>
        </div>
    </>;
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
    const custom_depth = t("vr_panel.keyboard.trigger_depth_custom");
    // ショートカットの一覧はその行の下に広がる (パネルはスクロールするので、下に開く窓だと切れる)
    const [shortcuts_open, setShortcutsOpen] = useState(false);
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
            <button type="button" className={styles.setting} aria-pressed={depth > 0} aria-label={`${depth_label}: ${custom_depth}`}
                onMouseDown={press(() => setKeyboardTriggerDepth(depth > 0 ? 0 : TRIGGER_DEPTH_START), "soft", "trigger_depth")}>
                <span className={styles.setting_label}>{depth_label}
                    <span className={styles.setting_sub}>{depth > 0 ? custom_depth : t("vr_panel.keyboard.trigger_depth_steamvr")}</span>
                </span>
                <span className={clsx(styles.switch, { [styles.is_on]: depth > 0 })} aria-hidden="true" />
            </button>
            {depth > 0 && <TriggerDepth depth={depth} onChange={setKeyboardTriggerDepth} />}
            <div className={clsx(styles.fold, { [styles.is_open]: shortcuts_open })}>
                <button type="button" className={styles.fold_head} aria-expanded={shortcuts_open} aria-haspopup="listbox"
                    onMouseDown={press(() => setShortcutsOpen(o => !o), "soft", "shortcut")}>
                    <span className={styles.setting_label}>{t("vr_panel.keyboard.shortcut")}</span>
                    <span className={styles.fold_current}>{t(`vr_panel.keyboard.shortcut_${shortcut}`)}</span>
                    <svg className={styles.fold_chevron} viewBox="0 0 20 20" aria-hidden="true"><path d="m4 7.5 6 6 6-6" /></svg>
                </button>
                <div className={styles.fold_panel}>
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
