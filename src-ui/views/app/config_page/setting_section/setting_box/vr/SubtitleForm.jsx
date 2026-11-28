import { useI18n } from "@useI18n";
import { useVrPanelSteamVr } from "@logics_common";
import { useVr } from "@logics_configs";
import { useStdoutToPython } from "@useStdoutToPython";
import { SUBTITLE_FORMS, SUBTITLE_FONT_SIZE } from "@root/src-ui/views/vr/subtitle_entries";
import { ActionButtonContainer, RadioButtonContainer, SliderContainer } from "../_templates/Templates";
import RedoSvg from "@images/redo.svg?react";
import CheckMarkSvg from "@images/check_mark.svg?react";

const forms = ["history", ...SUBTITLE_FORMS];
const anchors = { Playspace: "anchor_playspace", LeftHand: "anchor_left_hand", RightHand: "anchor_right_hand", HMD: "anchor_head" };

// The VR UI log window's settings, built from the same rows as the other settings tabs
export const SubtitleForm = () => {
    const { t } = useI18n();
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
    const busy = selected.state === "pending" || (subtitle && settings.state === "pending");
    const tr = key => t(`config_page.vr.subtitle_form.${key}`);
    const anchor = subtitle ? { state: settings.state, data: values.tracker } : vr.currentOverlayVrPanelAnchor;
    const anchorDisabled = busy || (!subtitle && !panelAvailable);
    // keyed by form so a slider shows the newly selected form's value instead of keeping the previous one
    const slider = (setting_id, label, desc, props) => (
        <SliderContainer key={`${setting_id}_${form}`} setting_id={setting_id} label={label} desc={desc} ariaLabel={label} {...props} />
    );

    return (
        <div data-setting-id="overlay_vr_panel_form" data-setting-label={tr("title")}>
            <RadioButtonContainer
                label={tr("title")}
                desc={`${tr(form)}\n${tr("note")}`}
                name="overlay_vr_panel_form"
                checked_variable={selected}
                selectFunction={id => id !== form && vr.setOverlayVrPanelForm(id)}
                options={forms.map(id => ({ id, label: t(`vr_panel.form_${id}`), disabled: busy }))}
            />
            {slider("overlay_vr_panel_font_size", t("vr_panel.tooltip.font"), tr(subtitle ? "subtitle_font" : "history_font"), {
                variable: subtitle ? values.font_size : vr.currentOverlayVrPanelFontSize.data,
                setterFunction: subtitle ? v => change("font_size", v) : vr.setOverlayVrPanelFontSize,
                min: subtitle ? SUBTITLE_FONT_SIZE.min : 14, max: subtitle ? SUBTITLE_FONT_SIZE.max : 28, step: 1,
                valueLabelFormat: "value px", disabled: busy,
            })}
            {slider("overlay_vr_panel_opacity", t("vr_panel.log_opacity"), undefined, {
                variable: Math.round((subtitle ? values.opacity : vr.currentOverlayVrPanelOpacity.data) * 100),
                setterFunction: v => (subtitle ? change("opacity", v / 100) : vr.setOverlayVrPanelOpacity(v / 100)),
                min: 20, max: 100, step: 10, show_label_values: [20, 40, 60, 80, 100], valueLabelFormat: "value %", disabled: busy,
            })}
            {subtitle && <>
                {slider("overlay_vr_subtitle_display_duration", t("config_page.vr.display_duration"), tr("display_hint"), {
                    variable: values.display_duration, setterFunction: v => change("display_duration", v),
                    min: 1, max: 60, step: 1, show_label_values: [1, 15, 30, 45, 60], valueLabelFormat: "value s", disabled: busy,
                })}
                {slider("overlay_vr_subtitle_fadeout_duration", t("config_page.vr.fadeout_duration"), tr("fade_hint"), {
                    variable: values.fadeout_duration, setterFunction: v => change("fadeout_duration", v),
                    min: 0, max: 10, step: 1, show_label_values: [0, 5, 10], valueLabelFormat: "value s", disabled: busy,
                })}
            </>}
            <RadioButtonContainer
                label={t("vr_panel.tooltip.anchor")}
                desc={subtitle ? tr("tracker_hint") : !panelAvailable ? tr("panel_required") : undefined}
                name="overlay_vr_panel_anchor"
                checked_variable={anchor}
                selectFunction={id => (subtitle ? change("tracker", id) : vr.setOverlayVrPanelAnchor(id))}
                options={Object.entries(anchors).map(([id, key]) => ({ id, label: t(`vr_panel.${key}`), disabled: anchorDisabled }))}
            />
            <ActionButtonContainer
                label={t("config_page.vr.position")}
                desc={tr(panelAvailable ? "recall_hint" : "panel_required")}
                IconComponent={RedoSvg}
                ClickedIconComponent={CheckMarkSvg}
                clicked_duration={1000}
                onclickFunction={() => panelAvailable && !busy && asyncStdoutToPython("/run/vr_panel_recall_log")}
            />
        </div>
    );
};
