import React, { useState, useEffect, useRef } from "react";
import { useI18n } from "@useI18n";
import clsx from "clsx";
import styles from "./Vr.module.scss";
import { SubtitleForm } from "./SubtitleForm";
import { ui_configs } from "@ui_configs";
import { Slider } from "../_components";
import {
    RadioButtonContainer,
    SwitchBoxContainer,
    CheckboxContainer,
    ActionButtonContainer,
    SliderContainer,
} from "../_templates/Templates";

import {
    SectionLabelComponent,
} from "../_components";

import { ResetButton } from "@common_components";

import {
    useVr,
} from "@logics_configs";
import { useStdoutToPython } from "@useStdoutToPython";
import { useSteamVrBindings, useVrPanelSteamVr } from "@logics_common";

import RedoSvg from "@images/redo.svg?react";
import CheckMarkSvg from "@images/check_mark.svg?react";
import SquareSvg from "@images/square.svg?react";
import TriangleSvg from "@images/triangle.svg?react";
import LockSvg from "@images/lock.svg?react";
import UnlockSvg from "@images/unlock.svg?react";
import { randomIntMinMax } from "@utils";

// VR UI is the main way to use VR; the classic subtitle overlay stays available behind the second tab
export const Vr = () => {
    const { t } = useI18n();
    const vr = useVr();
    // Someone using only the classic overlay lands on it instead of a VR UI that is off
    const [is_vr_ui_tab, setIsVrUiTab] = useState(() => vr.currentIsEnabledOverlayVrPanel.data === true
        || !(vr.currentIsEnabledOverlaySmallLog.data === true || vr.currentIsEnabledOverlayLargeLog.data === true));

    return (
        <div className={styles.container}>
            <PageSwitcherContainer
                toggleFunction={() => setIsVrUiTab(!is_vr_ui_tab)}
                is_selected={is_vr_ui_tab}
                label_1={t("config_page.vr.tab_vr_ui")}
                label_2={t("config_page.vr.tab_legacy_overlay")}
                label="VR"
            />
            {is_vr_ui_tab ? <VrUiContainer /> : <LegacyOverlayContainer goVrUi={() => setIsVrUiTab(true)} />}
            <CommonSettingsContainer />
        </div>
    );
};

const VrUiContainer = () => {
    const { t } = useI18n();
    const vr = useVr();
    const { currentVrPanelSteamVr } = useVrPanelSteamVr();
    const { asyncStdoutToPython } = useStdoutToPython();
    const { currentSteamVrBindings, updateSteamVrBindings } = useSteamVrBindings();
    const bindings = currentSteamVrBindings.data;
    const is_on = vr.currentIsEnabledOverlayVrPanel.data === true;
    const status = is_on && t(`config_page.vr.vr_panel.${currentVrPanelSteamVr.data ? "connected" : "waiting"}`);

    return (
        <div className={styles.groups}>
            <SwitchBoxContainer
                label={t("config_page.vr.vr_panel.label")}
                desc={[t("config_page.vr.vr_panel.desc"), status].filter(Boolean).join("\n")}
                variable={vr.currentIsEnabledOverlayVrPanel}
                toggleFunction={vr.toggleIsEnabledOverlayVrPanel}
            />
            {/* everything below configures the VR UI itself, so it waits until the VR UI is on */}
            <div className={clsx(styles.groups, { [styles.is_off]: !is_on })} inert={is_on ? undefined : ""}>
                <div>
                <SectionLabelComponent label={t("config_page.vr.section_log_window")} />
                <SubtitleForm />
                </div>

                <div>
                <SectionLabelComponent label={t("vr_panel.launcher")} />
                <RadioButtonContainer
                    label={t("vr_panel.launcher_hand")}
                    desc={t("vr_panel.launcher_hand_desc")}
                    name="overlay_vr_launcher_hand"
                    checked_variable={vr.currentOverlayVrLauncherHand}
                    selectFunction={vr.setOverlayVrLauncherHand}
                    options={[
                        { id: "LeftHand", label: t("vr_panel.anchor_left_hand") },
                        { id: "RightHand", label: t("vr_panel.anchor_right_hand") },
                    ]}
                />
                <CheckboxContainer
                    label={t("vr_panel.launcher_auto_hide")}
                    desc={t("vr_panel.launcher_auto_hide_desc")}
                    variable={vr.currentOverlayVrLauncherAutoHide}
                    toggleFunction={vr.toggleOverlayVrLauncherAutoHide}
                />
                <ActionButtonContainer
                    label={t("config_page.vr.reset_launcher.label")}
                    desc={t("config_page.vr.reset_launcher.desc")}
                    IconComponent={RedoSvg}
                    ClickedIconComponent={CheckMarkSvg}
                    clicked_duration={1000}
                    onclickFunction={() => asyncStdoutToPython("/run/vr_launcher_reset")}
                />
                </div>

                <div>
                <SectionLabelComponent label={t("config_page.vr.section_controls")} />
                <SliderContainer
                    setting_id="overlay_vr_laser_pitch"
                    label={t("vr_panel.laser_pitch")}
                    desc={t("vr_panel.laser_pitch_desc")}
                    variable={vr.currentOverlayVrLaserPitch.data}
                    setterFunction={vr.setOverlayVrLaserPitch}
                    min={-30}
                    max={30}
                    step={1}
                    valueLabelFormat="value°"
                    show_label_values={[-30, -15, 0, 15, 30]}
                    ariaLabel={t("vr_panel.laser_pitch")}
                />
                <CheckboxContainer
                    label={t("vr_panel.tooltip_enabled")}
                    desc={t("vr_panel.tooltip_enabled_desc")}
                    variable={vr.currentOverlayVrTooltip}
                    toggleFunction={vr.toggleOverlayVrTooltip}
                />
                {/* VR UI のコントローラの割り当て (既定の割り当てが無い機種、変えたいとき)。SteamVR の画面をデスクトップに開く */}
                <ActionButtonContainer
                    label={t("config_page.vr.steamvr_bindings.label")}
                    desc={[t("config_page.vr.steamvr_bindings.desc"), bindings && t(`config_page.vr.steamvr_bindings.${bindings}`)].filter(Boolean).join("\n")}
                    IconComponent={RedoSvg}
                    ClickedIconComponent={CheckMarkSvg}
                    clicked_duration={1000}
                    onclickFunction={() => {
                        updateSteamVrBindings("pending");
                        asyncStdoutToPython("/run/steamvr_bindings");
                    }}
                />
                </div>
            </div>
        </div>
    );
};

const LegacyOverlayContainer = ({ goVrUi }) => {
    const { t } = useI18n();
    const [is_opened_small_settings, setIsOpenedSmallSettings] = useState(true);

    const {
        currentIsEnabledOverlayLargeLog,
        toggleIsEnabledOverlayLargeLog,
        currentIsEnabledOverlaySmallLog,
        toggleIsEnabledOverlaySmallLog,
        currentOverlayLargeLogSettings,
        setOverlayLargeLogSettings,
        currentOverlaySmallLogSettings,
        setOverlaySmallLogSettings,
    } = useVr();

    // ロック中のオーバーレイは、位置・回転とロックを今のまま残す (初期化で動いたりロックが外れたりしないように)
    const defaultsKeepingLock = (defaults, current) => {
        if (!current?.locked) return defaults;
        const { x_pos, y_pos, z_pos, x_rotation, y_rotation, z_rotation, locked } = current;
        return { ...defaults, x_pos, y_pos, z_pos, x_rotation, y_rotation, z_rotation, locked };
    };
    // Resets only the overlay shown, since the button sits under it
    const restoreDefaultSettings = () => is_opened_small_settings
        ? setOverlaySmallLogSettings(defaultsKeepingLock(ui_configs.overlay_small_log_default_settings, currentOverlaySmallLogSettings.data))
        : setOverlayLargeLogSettings(defaultsKeepingLock(ui_configs.overlay_large_log_default_settings, currentOverlayLargeLogSettings.data));

    return (
        <div className={styles.wrapper}>
            <p className={styles.legacy_note}>
                {t("config_page.vr.legacy_note")}
                <button className={styles.link} onClick={goVrUi}>{t("config_page.vr.go_vr_ui")}</button>
            </p>
            <PageSwitcherContainer
                toggleFunction={() => setIsOpenedSmallSettings(!is_opened_small_settings)}
                is_selected={is_opened_small_settings}
                label_1={t("config_page.vr.single_line")}
                label_2={t("config_page.vr.multi_lines")}
            />
            {is_opened_small_settings ? (
                <OverlaySettingsContainer
                    id="overlay_settings_small"
                    ui_configs={ui_configs.overlay_small_log}
                    default_ui_configs={ui_configs.overlay_small_log_default_settings}
                    current_overlay_settings={currentOverlaySmallLogSettings.data}
                    setOverlaySettings={setOverlaySmallLogSettings}
                    current_is_enabled_overlay={currentIsEnabledOverlaySmallLog}
                    toggle_is_enabled_overlay={toggleIsEnabledOverlaySmallLog}
                />
            ) : (
                <OverlaySettingsContainer
                    id="overlay_settings_large"
                    ui_configs={ui_configs.overlay_large_log}
                    default_ui_configs={ui_configs.overlay_large_log_default_settings}
                    current_overlay_settings={currentOverlayLargeLogSettings.data}
                    setOverlaySettings={setOverlayLargeLogSettings}
                    current_is_enabled_overlay={currentIsEnabledOverlayLargeLog}
                    toggle_is_enabled_overlay={toggleIsEnabledOverlayLargeLog}
                />
            )}
            <button className={styles.restore_default_settings_button} onClick={restoreDefaultSettings}>
                {t("config_page.vr.restore_default_settings")}
            </button>
        </div>
    );
};

const OverlaySettingsContainer = ({
    current_overlay_settings,
    setOverlaySettings,
    current_is_enabled_overlay,
    toggle_is_enabled_overlay,
    ui_configs,
    default_ui_configs,
    id
}) => {
    const { t } = useI18n();
    const [settings, setSettings] = useState(current_overlay_settings);
    const [timeout_id, setTimeoutId] = useState(null);

    useEffect(() => {
        setSettings(current_overlay_settings);
    }, [current_overlay_settings]);


    const [is_opened_position_controller, setIsOpenedPositionController] = useState(true);
    const togglePositionRotationController = () => {
        setIsOpenedPositionController(!is_opened_position_controller);
    };

    const onChangeFunction = (key, value) => {
        setSettings((prev) => ({ ...prev, [key]: value }));

        if (timeout_id) clearTimeout(timeout_id);

        const new_timeout_id = setTimeout(() => {
            const new_data = { ...settings, [key]: value };
            setOverlaySettings(new_data);
        }, 50);

        setTimeoutId(new_timeout_id);
    };

    const selectFunction = (key, value) => {
        // 送信待ちのスライダー操作は、いまの settings (操作を反映済み) に含めて送る。後から古い値で上書きさせない
        if (timeout_id) clearTimeout(timeout_id);
        const new_data = { ...settings, [key]: value };
        setOverlaySettings(new_data);
    };


    return (
        <>
            <SwitchBoxContainer
                label={t("config_page.vr.overlay_enable")}
                variable={current_is_enabled_overlay}
                toggleFunction={toggle_is_enabled_overlay}
            />
            <div className={styles.controller_type_switch_row}>
                <PageSwitcherContainer
                    toggleFunction={togglePositionRotationController}
                    is_selected={is_opened_position_controller}
                    label_1={t("config_page.vr.position")}
                    label_2={t("config_page.vr.rotation")}
                />
                <button
                    className={clsx(styles.lock_button, { [styles.is_locked]: settings.locked })}
                    onClick={() => selectFunction("locked", !settings.locked)}
                    title={t("config_page.vr.lock_position")}
                    aria-label={t("config_page.vr.lock_position")}
                    aria-pressed={!!settings.locked}
                >
                    {settings.locked ? <LockSvg className={styles.lock_button_svg} /> : <UnlockSvg className={styles.lock_button_svg} />}
                </button>
            </div>

            <div className={styles.position_rotation_controls_box}>
                {is_opened_position_controller ? (
                    <PositionControls settings={settings} onChangeFunction={onChangeFunction} ui_configs={ui_configs} default_ui_configs={default_ui_configs} selectFunction={selectFunction} is_locked={settings.locked}/>
                ) : (
                    <RotationControls settings={settings} onChangeFunction={onChangeFunction} ui_configs={ui_configs} default_ui_configs={default_ui_configs} selectFunction={selectFunction} is_locked={settings.locked}/>
                )}
            <SendSampleTextToggleButton />
            </div>
            <OtherControls settings={settings} onChangeFunction={onChangeFunction} ui_configs={ui_configs} />
            <RadioButtonContainer
                label={t("config_page.vr.tracker")}
                selectFunction={(value) => selectFunction("tracker", value)}
                name={id}
                options={[
                    { id: "HMD", label: t("config_page.vr.hmd") },
                    { id: "LeftHand", label: t("config_page.vr.left_hand") },
                    { id: "RightHand", label: t("config_page.vr.right_hand") },
                ]}
                checked_variable={{data: settings.tracker}}
                column={true}
            />
        </>
    );
};


const PageSwitcherContainer = (props) => {
    const option = (is_selected, label) => (
        <button type="button" aria-pressed={is_selected}
            className={clsx(styles.controller_type_switcher, { [styles.is_selected]: is_selected })}
            onClick={() => !is_selected && props.toggleFunction()}>
            <p className={styles.controller_switcher_label}>{label}</p>
        </button>
    );

    return (
        <div className={styles.controller_type_switch} role="group" aria-label={props.label}>
            {option(props.is_selected, props.label_1)}
            {option(!props.is_selected, props.label_2)}
        </div>
    );
};


export const PositionControls = ({ settings, onChangeFunction, selectFunction, ui_configs, default_ui_configs, is_locked }) => {
    const { t } = useI18n();

    const {
        variable_display: x_variable_display,
        is_max: is_max_position_x,
        is_min: is_min_position_x,
        countUp: countUpPositionX,
        countDown: countDownPositionX,
    } = useVariableControl("x_pos", settings, onChangeFunction, ui_configs);

    const {
        variable_display: y_variable_display,
        is_max: is_max_position_y,
        is_min: is_min_position_y,
        countUp: countUpPositionY,
        countDown: countDownPositionY,
    } = useVariableControl("y_pos", settings, onChangeFunction, ui_configs);

    const {
        variable_display: z_variable_display,
        is_max: is_max_position_z,
        is_min: is_min_position_z,
        countUp: countUpPositionZ,
        countDown: countDownPositionZ,
    } = useVariableControl("z_pos", settings, onChangeFunction, ui_configs);

    return (
        <div className={clsx(styles.position_controls, { [styles.is_locked_controls]: is_locked })} inert={is_locked ? "" : undefined}>
            <div className={styles.position_wrapper}>
                <p className={clsx(styles.slider_label, styles.x_position_label)}>
                    {t("config_page.vr.x_position")}
                    <ResetButton onClickFunction={() => selectFunction("x_pos", default_ui_configs.x_pos)} />
                </p>
                <Slider
                    className={styles.x_position_slider}
                    no_padding={true}
                    variable={settings.x_pos}
                    step={ui_configs.x_pos.step}
                    min={ui_configs.x_pos.min}
                    max={ui_configs.x_pos.max}
                    setterFunction={(value) => onChangeFunction("x_pos", value)}
                    setter_timing="on_change"
                    valueLabelDisplay={x_variable_display}
                    valueLabelDisplayLocation="top"
                />
                <AdjustButtonContainer
                    wrapper_class_name={styles.x_position_button_wrapper}
                    is_max={is_max_position_x}
                    is_min={is_min_position_x}
                    countUp={countUpPositionX}
                    countDown={countDownPositionX}
                />
            </div>

            <div className={styles.position_wrapper}>
                <p className={clsx(styles.slider_label, styles.y_position_label)}>
                    {t("config_page.vr.y_position")}
                    <ResetButton onClickFunction={() => selectFunction("y_pos", default_ui_configs.y_pos)} />
                </p>
                <Slider
                    className={styles.y_position_slider}
                    no_padding={true}
                    variable={settings.y_pos}
                    step={ui_configs.y_pos.step}
                    min={ui_configs.y_pos.min}
                    max={ui_configs.y_pos.max}
                    setterFunction={(value) => onChangeFunction("y_pos", value)}
                    setter_timing="on_change"
                    orientation="vertical"
                    valueLabelDisplay={y_variable_display}
                    valueLabelDisplayLocation="right"
                />
                <AdjustButtonContainer
                    wrapper_class_name={styles.y_position_button_wrapper}
                    is_max={is_max_position_y}
                    is_min={is_min_position_y}
                    countUp={countUpPositionY}
                    countDown={countDownPositionY}
                />
            </div>

            <div className={styles.position_wrapper}>
                <p className={clsx(styles.slider_label, styles.z_position_label)}>
                    {t("config_page.vr.z_position")}
                    <ResetButton onClickFunction={() => selectFunction("z_pos", default_ui_configs.z_pos)} />
                </p>
                <Slider
                    className={styles.z_position_slider}
                    no_padding={true}
                    variable={settings.z_pos}
                    step={ui_configs.z_pos.step}
                    min={ui_configs.z_pos.min}
                    max={ui_configs.z_pos.max}
                    setterFunction={(value) => onChangeFunction("z_pos", value)}
                    setter_timing="on_change"
                    orientation="vertical"
                    valueLabelDisplay={z_variable_display}
                    valueLabelDisplayLocation="left"
                />
                <AdjustButtonContainer
                    wrapper_class_name={styles.z_position_button_wrapper}
                    is_max={is_max_position_z}
                    is_min={is_min_position_z}
                    countUp={countUpPositionZ}
                    countDown={countDownPositionZ}
                />
            </div>
        </div>
    );
};

export const RotationControls = ({ settings, onChangeFunction, selectFunction, ui_configs, default_ui_configs, is_locked }) => {
    const { t } = useI18n();

    const {
        variable_display: x_variable_display,
        is_max: is_max_rotation_x,
        is_min: is_min_rotation_x,
        countUp: countUpRotationX,
        countDown: countDownRotationX,
    } = useVariableControl("x_rotation", settings, onChangeFunction, ui_configs);

    const {
        variable_display: y_variable_display,
        is_max: is_max_rotation_y,
        is_min: is_min_rotation_y,
        countUp: countUpRotationY,
        countDown: countDownRotationY,
    } = useVariableControl("y_rotation", settings, onChangeFunction, ui_configs);

    const {
        variable_display: z_variable_display,
        is_max: is_max_rotation_z,
        is_min: is_min_rotation_z,
        countUp: countUpRotationZ,
        countDown: countDownRotationZ,
    } = useVariableControl("z_rotation", settings, onChangeFunction, ui_configs);

    return (
        <div className={clsx(styles.rotation_controls, { [styles.is_locked_controls]: is_locked })} inert={is_locked ? "" : undefined}>
            <div className={styles.rotation_wrapper}>
                <p className={clsx(styles.slider_label, styles.x_rotation_label)}>
                    {t("config_page.vr.x_rotation")}
                    <ResetButton onClickFunction={() => selectFunction("x_rotation", default_ui_configs.x_rotation)} />
                </p>
                <Slider
                    className={styles.x_rotation_slider}
                    no_padding={true}
                    variable={-settings.x_rotation}
                    valueLabelFunction={(val) => -val}
                    step={ui_configs.x_rotation.step}
                    min={ui_configs.x_rotation.min}
                    max={ui_configs.x_rotation.max}
                    setterFunction={(value) => onChangeFunction("x_rotation", -value)}
                    setter_timing="on_change"
                    orientation="vertical"
                    valueLabelDisplay={x_variable_display}
                    valueLabelDisplayLocation="right"
                />
                <AdjustButtonContainer
                    wrapper_class_name={styles.x_rotation_button_wrapper}
                    is_max={is_min_rotation_x}
                    is_min={is_max_rotation_x}
                    countUp={countDownRotationX}
                    countDown={countUpRotationX}
                />
            </div>

            <div className={styles.rotation_wrapper}>
                <p className={clsx(styles.slider_label, styles.y_rotation_label)}>
                    {t("config_page.vr.y_rotation")}
                    <ResetButton onClickFunction={() => selectFunction("y_rotation", default_ui_configs.y_rotation)} />
                </p>
                <Slider
                    className={styles.y_rotation_slider}
                    no_padding={true}
                    variable={settings.y_rotation}
                    step={ui_configs.y_rotation.step}
                    min={ui_configs.y_rotation.min}
                    max={ui_configs.y_rotation.max}
                    setterFunction={(value) => onChangeFunction("y_rotation", value)}
                    setter_timing="on_change"
                    valueLabelDisplay={y_variable_display}
                    valueLabelDisplayLocation="top"
                />
                <AdjustButtonContainer
                    wrapper_class_name={styles.y_rotation_button_wrapper}
                    is_max={is_max_rotation_y}
                    is_min={is_min_rotation_y}
                    countUp={countUpRotationY}
                    countDown={countDownRotationY}
                />
            </div>

            <div className={styles.rotation_wrapper}>
                <p className={clsx(styles.slider_label, styles.z_rotation_label)}>
                    {t("config_page.vr.z_rotation")}
                    <ResetButton onClickFunction={() => selectFunction("z_rotation", default_ui_configs.z_rotation)} />
                </p>
                <Slider
                    className={styles.z_rotation_slider}
                    no_padding={true}
                    variable={settings.z_rotation}
                    step={ui_configs.z_rotation.step}
                    min={ui_configs.z_rotation.min}
                    max={ui_configs.z_rotation.max}
                    setterFunction={(value) => onChangeFunction("z_rotation", value)}
                    setter_timing="on_change"
                    orientation="vertical"
                    valueLabelDisplay={z_variable_display}
                    valueLabelDisplayLocation="left"
                />
                <AdjustButtonContainer
                    wrapper_class_name={styles.z_rotation_button_wrapper}
                    is_max={is_max_rotation_z}
                    is_min={is_min_rotation_z}
                    countUp={countUpRotationZ}
                    countDown={countDownRotationZ}
                />
            </div>
        </div>
    );
};

const AdjustButtonContainer = ({ wrapper_class_name, is_max, is_min, countUp, countDown }) => {
    return (
        <div className={wrapper_class_name}>
            <div
                className={clsx(
                    styles.button_wrapper,
                    {
                        [styles.is_disabled]: is_max,
                        [styles.up]: true,
                    }
                )}
                onClick={countUp}
            >
                <TriangleSvg className={styles.adjust_button_triangle_svg} />
            </div>
            <div
                className={clsx(
                    styles.button_wrapper,
                    {
                        [styles.is_disabled]: is_min,
                    }
                )}
                onClick={countDown}
            >
                <TriangleSvg className={styles.adjust_button_triangle_svg} />
            </div>
        </div>
    );
};


const OtherControls = ({settings, onChangeFunction, ui_configs}) => {
    const { t } = useI18n();

    const ui_variable_opacity = (settings.opacity * 100).toFixed(0);
    const ui_variable_ui_scaling = (settings.ui_scaling * 100).toFixed(0);

    return(
        <div className={styles.other_controls}>
            <div className={styles.other_controls_wrapper}>
                <p className={clsx(styles.other_controls_slider_label, styles.opacity_label)}>
                    {t("config_page.vr.opacity")}
                </p>
                <Slider
                    className={clsx(styles.other_controls_slider, styles.opacity_slider)}
                    no_padding={true}
                    variable={settings.opacity * 100}
                    valueLabelFunction={(val) => val.toFixed(0)}
                    valueLabelFormat="value %"
                    step={5}
                    min={10}
                    max={100}
                    setterFunction={(value) => onChangeFunction("opacity", value / 100)}
                    setter_timing="on_change"
                />
            </div>
            <div className={styles.other_controls_wrapper}>
                <p className={clsx(styles.other_controls_slider_label, styles.ui_scaling_label)}>
                    {t("config_page.vr.ui_scaling")}
                </p>
                <Slider
                    className={clsx(styles.other_controls_slider, styles.ui_scaling_slider)}
                    no_padding={true}
                    variable={settings.ui_scaling * 100}
                    valueLabelFunction={(val) => val.toFixed(0)}
                    valueLabelFormat="value %"
                    step={ui_configs.ui_scaling.step}
                    min={ui_configs.ui_scaling.min}
                    max={ui_configs.ui_scaling.max}
                    setterFunction={(value) => onChangeFunction("ui_scaling", value / 100)}
                    setter_timing="on_change"
                />
            </div>
            <div className={styles.other_controls_wrapper}>
                <p className={clsx(styles.other_controls_slider_label, styles.display_duration_label)}>{t("config_page.vr.display_duration")}</p>
                <Slider
                    className={clsx(styles.other_controls_slider, styles.display_duration_slider)}
                    no_padding={true}
                    variable={settings.display_duration}
                    valueLabelFormat="value second(s)"
                    step={1}
                    min={1}
                    max={60}
                    setterFunction={(value) => onChangeFunction("display_duration", value)}
                    setter_timing="on_change"
                />
            </div>
            <div className={styles.other_controls_wrapper}>
                <p className={clsx(styles.other_controls_slider_label, styles.fadeout_duration_label)}>{t("config_page.vr.fadeout_duration")}</p>
                <Slider
                    className={clsx(styles.other_controls_slider, styles.fadeout_duration_slider)}
                    no_padding={true}
                    variable={settings.fadeout_duration}
                    valueLabelFormat="value second(s)"
                    step={1}
                    min={0}
                    max={5}
                    setterFunction={(value) => onChangeFunction("fadeout_duration", value)}
                    setter_timing="on_change"
                />
            </div>
        </div>
    );
};


const CommonSettingsContainer = () => {
    const { t } = useI18n();
    const { currentOverlayShowOnlyTranslatedMessages, toggleOverlayShowOnlyTranslatedMessages } = useVr();

    return (
        <div className={styles.common_container}>
            <SectionLabelComponent label={t("config_page.vr.common_settings")} />
            <CheckboxContainer
                label={t("config_page.vr.overlay_show_only_translated_messages.label")}
                desc={t("config_page.vr.overlay_show_only_translated_messages.desc")}
                variable={currentOverlayShowOnlyTranslatedMessages}
                toggleFunction={toggleOverlayShowOnlyTranslatedMessages}
            />
        </div>
    );
};


const SendSampleTextToggleButton = () => {
    const { t } = useI18n();
    const { sendTextToOverlay } = useVr();
    const [is_started, setIsStarted] = useState(false);

    useEffect(() => {
        let interval_id;

        if (is_started) {
            interval_id = setInterval(() => {
                const text_data = Array.from(
                    { length: randomIntMinMax(1, 5) },
                    () => t("config_page.vr.sample_text_button.sample_text")
                ).join(" ");
                sendTextToOverlay(text_data);
            }, 1000);
        };

        return () => {
            if (interval_id) {
                clearInterval(interval_id);
            }
        };
    }, [is_started]);

    const toggleFunction = () => {
        setIsStarted(!is_started);
    };

    const label = is_started
        ? t("config_page.vr.sample_text_button.stop")
        : t("config_page.vr.sample_text_button.start");

    return (
        <div className={styles.sample_text_button_wrapper}>
            <button
                className={clsx(styles.sample_text_button, { [styles.is_started]: is_started })}
                onClick={toggleFunction}
            >
                {is_started ? (
                    <SquareSvg className={styles.sample_text_button_square_svg} />
                ) : (
                    <TriangleSvg className={styles.sample_text_button_triangle_svg} />
                )}
            </button>
            <p className={styles.sample_text_button_label}>{label}</p>
        </div>
    );
};



const useVariableControl = (key, settings, onChangeFunction, ui_configs) => {
    const [variable_display, setVariableDisplay] = useState("auto");

    const [is_max, setIsMax] = useState(settings[key] >= ui_configs[key].max);
    const [is_min, setIsMin] = useState(settings[key] <= ui_configs[key].min);

    const timerRef = useRef();

    useEffect(() => {
        return () => {
            clearTimeout(timerRef.current);
        };
    }, []);

    const triggerDisplay = () => {
        setVariableDisplay("on");
        clearTimeout(timerRef.current);
        timerRef.current = setTimeout(() => {
            setVariableDisplay("auto");
        }, 2000);
    };

    useEffect(() => {
        setIsMax(settings[key] >= ui_configs[key].max);
        setIsMin(settings[key] <= ui_configs[key].min);
    }, [settings[key]]);

    const countUp = () => {
        if (is_max) return;
        const step = ui_configs[key].step;
        const new_value = parseFloat((settings[key] + step).toFixed(2));
        onChangeFunction(key, new_value);
        triggerDisplay();
    };

    const countDown = () => {
        if (is_min) return;
        const step = ui_configs[key].step;
        const new_value = parseFloat((settings[key] - step).toFixed(2));
        onChangeFunction(key, new_value);
        triggerDisplay();
    };

    return {
        variable_display,
        is_max,
        is_min,
        countUp,
        countDown,
    };
};