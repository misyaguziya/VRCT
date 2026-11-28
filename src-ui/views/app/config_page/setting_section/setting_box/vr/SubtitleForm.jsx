import { useI18n } from "@useI18n";
import { useVrPanelSteamVr } from "@logics_common";
import { useVr } from "@logics_configs";
import { useStdoutToPython } from "@useStdoutToPython";
import { SUBTITLE_FORMS, SUBTITLE_FONT_SIZE } from "@root/src-ui/views/vr/subtitle_entries";
import { SectionLabelComponent, Slider } from "../_components";
import { SettingCard } from "../_components/SettingCard";
import styles from "./SubtitleForm.module.scss";

const forms = ["history", ...SUBTITLE_FORMS];
const anchors = { Playspace: "anchor_playspace", LeftHand: "anchor_left_hand", RightHand: "anchor_right_hand", HMD: "anchor_head" };

const RangeRow = ({ label, desc, value, min, max, step = 1, set, format, disabled }) => (
    <SettingCard label={label} desc={desc}>
        <Slider no_padding variable={value} min={min} max={max} step={step} ariaLabel={label}
            disabled={disabled} setterFunction={set} valueLabelFormat={format} />
        <span className={styles.value}>{format(value)}</span>
    </SettingCard>
);

export const SubtitleForm = () => {
    const { t, i18n } = useI18n();
    const vr = useVr();
    const { asyncStdoutToPython } = useStdoutToPython();
    const { currentVrPanelSteamVr } = useVrPanelSteamVr();
    const panelAvailable = vr.currentIsEnabledOverlayVrPanel.data && currentVrPanelSteamVr.data;
    const selected = vr.currentOverlayVrPanelForm;
    const form = selected.data;
    const subtitle = SUBTITLE_FORMS.includes(form);
    const settings = vr.currentOverlayVrSubtitleSettings;
    const values = settings.data[form];
    // Partial update, like the VR settings window: placement saved from VR is never overwritten
    const change = (field, value) => vr.setOverlayVrSubtitleSettings({ [form]: { [field]: value } });
    const formPending = selected.state === "pending";
    const busy = formPending || (subtitle && settings.state === "pending");
    const tr = key => t(`config_page.vr.subtitle_form.${key}`);
    const seconds = value => new Intl.NumberFormat(i18n.language, { style: "unit", unit: "second" }).format(value);
    const tracker = subtitle ? values.tracker : vr.currentOverlayVrPanelAnchor.data;

    return (
        <section className={styles.section} data-setting-id="overlay_vr_panel_form" data-setting-label={tr("title")}>
            {/* text-only switch like the anchor buttons below; the selected layout's description explains it */}
            <SettingCard label={tr("title")} desc={tr(form)}>
                <div className={styles.anchors} role="group" aria-label={tr("title")}>
                    {forms.map(id => <button key={id} aria-pressed={form === id} disabled={busy}
                        onClick={() => form !== id && vr.setOverlayVrPanelForm(id)}>{t(`vr_panel.form_${id}`)}</button>)}
                </div>
            </SettingCard>
            <p className={styles.note}>{tr("note")}</p>
            <SectionLabelComponent label={t("config_page.vr.subtitle_form.settings", { form: t(`vr_panel.form_${form}`) })} />
            <RangeRow key={form} label={t("vr_panel.tooltip.font")} desc={tr(subtitle ? "subtitle_font" : "history_font")}
                value={subtitle ? values.font_size : vr.currentOverlayVrPanelFontSize.data}
                min={subtitle ? SUBTITLE_FONT_SIZE.min : 14} max={subtitle ? SUBTITLE_FONT_SIZE.max : 28}
                disabled={busy || (!subtitle && vr.currentOverlayVrPanelFontSize.state === "pending")}
                set={subtitle ? v => change("font_size", v) : vr.setOverlayVrPanelFontSize} format={v => `${v} px`} />
            <RangeRow label={t("vr_panel.log_opacity")} value={subtitle ? values.opacity : vr.currentOverlayVrPanelOpacity.data}
                min={0.2} max={1} step={0.1} disabled={busy || (!subtitle && vr.currentOverlayVrPanelOpacity.state === "pending")}
                set={subtitle ? v => change("opacity", v) : vr.setOverlayVrPanelOpacity} format={v => `${Math.round(v * 100)}%`} />
            {subtitle && <>
                <RangeRow label={t("config_page.vr.display_duration")} desc={tr("display_hint")} value={values.display_duration}
                    min={1} max={60} set={v => change("display_duration", v)} format={seconds} disabled={busy} />
                <RangeRow label={t("config_page.vr.fadeout_duration")} desc={tr("fade_hint")} value={values.fadeout_duration}
                    min={0} max={10} set={v => change("fadeout_duration", v)} format={seconds} disabled={busy} />
            </>}
            <SettingCard label={t("vr_panel.tooltip.anchor")} desc={subtitle ? tr("tracker_hint") : !panelAvailable && tr("panel_required")}>
                <div className={styles.anchors} role="group" aria-label={t("vr_panel.tooltip.anchor")}>
                    {Object.entries(anchors).map(([id, key]) => <button key={id} aria-pressed={tracker === id}
                        disabled={busy || (!subtitle && (!panelAvailable || vr.currentOverlayVrPanelAnchor.state === "pending"))}
                        onClick={() => subtitle ? change("tracker", id) : vr.setOverlayVrPanelAnchor(id)}>{t(`vr_panel.${key}`)}</button>)}
                </div>
            </SettingCard>
            <SettingCard label={t("config_page.vr.position")} desc={tr(panelAvailable ? "recall_hint" : "panel_required")}>
                <button className={styles.recall} disabled={busy || !panelAvailable} onClick={() => asyncStdoutToPython("/run/vr_panel_recall_log")}>
                    {t("vr_panel.recall_log")}
                </button>
            </SettingCard>
        </section>
    );
};
