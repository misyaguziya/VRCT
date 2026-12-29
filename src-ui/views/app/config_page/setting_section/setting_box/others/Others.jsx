import { invoke } from "@tauri-apps/api/core";
import { useRef } from "react";
import { useI18n } from "@useI18n";
import styles from "./Others.module.scss";
import { DownloadProgress } from "../_components/_atoms/_download_button/_DownloadButton";
import { useStdoutToPython } from "@useStdoutToPython";
import { CANCEL_ENDPOINT, readingDisplay } from "./readingDisplay";

import {
    useOpenFolder,
    useIsOscAvailable,
} from "@logics_common";

import {
    useOthers,
    useTranslation,
    useVr,
} from "@logics_configs";

import {
    CheckboxContainer,
    SliderContainer,
    TemplatesContainerWrapper,
    MessageFormatContainer,
} from "../_templates/Templates";

import {
    LabelComponent,
    ActionButton,
    DropdownMenu,
    SectionLabelComponent,
} from "../_components";
import { Checkbox } from "@common_components";

import OpenFolderSvg from "@images/open_folder.svg?react";
import CheckMarkSvg from "@images/check_mark.svg?react";

export const Others = () => {
    const { t } = useI18n();

    return (
        <div className={styles.container}>
            <div>
                <AutoClearMessageInputBoxContainer />
                <ChatBrackets_Setting />
                <SendOnlyTranslatedMessagesContainer />
                <AutoExportMessageLogsContainer />
                <VrcMicMuteSyncContainer />
                <SendMessageToVrcContainer />
                <VoiceTypingModeContainer />
            </div>
            <div>
                <SectionLabelComponent label={t("config_page.others.section_label_sounds")} />
                <EnableNotificationVrcSfxContainer />
                <LocalChatSendSoundContainer />
                <LocalChatSendSoundOptions />
            </div>
            <div>
                <SectionLabelComponent label="Speaker2Chatbox" />
                <SendReceivedMessageToVrcContainer />
            </div>
            <div>
                <SectionLabelComponent label={t("config_page.others.section_label_message_formats")} />
                <SendMessageFormatPartsContainer />
                <ReceivedMessageFormatPartsContainer />
            </div>
            <ReadingDisplaySettings />
            <div>
                <TelemetryContainer />
            </div>
        </div>
    );
};

const AutoClearMessageInputBoxContainer = () => {
    const { t } = useI18n();
    const { currentEnableAutoClearMessageInputBox, toggleEnableAutoClearMessageInputBox } = useOthers();

    return (
        <CheckboxContainer
            setting_id="auto_clear_the_message_box"
            label={t("config_page.others.auto_clear_the_message_box.label")}
            variable={currentEnableAutoClearMessageInputBox}
            toggleFunction={toggleEnableAutoClearMessageInputBox}
        />
    );
};
const ChatBrackets_Setting = () => {
    const { t } = useI18n();
    const { currentProtectChatBrackets, toggleProtectChatBrackets } = useTranslation();
    return (
        <CheckboxContainer
            setting_id="protect_chat_brackets"
            label={t("config_page.translation.protect_chat_brackets.label")}
            desc={t("config_page.translation.protect_chat_brackets.desc")}
            variable={currentProtectChatBrackets}
            toggleFunction={toggleProtectChatBrackets}
        />
    );
};

const SendOnlyTranslatedMessagesContainer = () => {
    const { t } = useI18n();
    const { currentEnableSendOnlyTranslatedMessages, toggleEnableSendOnlyTranslatedMessages } = useOthers();

    return (
        <CheckboxContainer
            setting_id="send_only_translated_messages"
            label={t("config_page.others.send_only_translated_messages.label")}
            variable={currentEnableSendOnlyTranslatedMessages}
            toggleFunction={toggleEnableSendOnlyTranslatedMessages}
        />
    );
};
const VoiceTypingModeContainer = () => {
    const { t } = useI18n();
    const { currentVoiceTypingMode, toggleVoiceTypingMode } = useVr();

    return (
        <CheckboxContainer
            setting_id="voice_typing_mode"
            label={t("config_page.others.voice_typing_mode.label")}
            desc={t("config_page.others.voice_typing_mode.desc")}
            variable={currentVoiceTypingMode}
            toggleFunction={toggleVoiceTypingMode}
        />
    );
};
const AutoExportMessageLogsContainer = () => {
    const { t } = useI18n();
    const { currentEnableAutoExportMessageLogs, toggleEnableAutoExportMessageLogs } = useOthers();
    const { openFolder_MessageLogs } = useOpenFolder();

    return (
        <div className={styles.auto_export_message_logs_container} data-setting-id="auto_export_message_logs">
            <LabelComponent
                label={t("config_page.others.auto_export_message_logs.label")}
                desc={t("config_page.others.auto_export_message_logs.desc")}
                />
            <div className={styles.auto_export_message_logs_switch_section_container}>
                <ActionButton
                    IconComponent={OpenFolderSvg}
                    ClickedIconComponent={CheckMarkSvg}
                    clicked_duration={1000}
                    onclickFunction={openFolder_MessageLogs}
                />
                <Checkbox
                    label={t("config_page.others.auto_export_message_logs.label")}
                    variable={currentEnableAutoExportMessageLogs}
                    toggleFunction={toggleEnableAutoExportMessageLogs}
                />
            </div>
        </div>
    );
};
export const VrcMicMuteSyncContainer = () => {
    const { t } = useI18n();
    const { currentEnableVrcMicMuteSync, toggleEnableVrcMicMuteSync } = useOthers();
    const { currentIsOscAvailable } = useIsOscAvailable();

    const add_warnings = [];
    if (currentIsOscAvailable.data === false) {
        add_warnings.push({
            label: t("config_page.common.warning_labels.unable_to_use_osc_query"),
        });
    }

    return (
        <CheckboxContainer
            setting_id="vrc_mic_mute_sync"
            label={t("config_page.others.vrc_mic_mute_sync.label")}
            desc={t("config_page.others.vrc_mic_mute_sync.desc")}
            variable={currentEnableVrcMicMuteSync}
            is_available={currentIsOscAvailable.data}
            add_warnings={add_warnings}
            toggleFunction={toggleEnableVrcMicMuteSync}
        />
    );
};
const SendMessageToVrcContainer = () => {
    const { t } = useI18n();
    const { currentEnableSendMessageToVrc, toggleEnableSendMessageToVrc } = useOthers();

    return (
        <CheckboxContainer
            setting_id="send_message_to_vrc"
            label={t("config_page.others.send_message_to_vrc.label")}
            desc={t("config_page.others.send_message_to_vrc.desc")}
            variable={currentEnableSendMessageToVrc}
            toggleFunction={toggleEnableSendMessageToVrc}
        />
    );
};


const EnableNotificationVrcSfxContainer = () => {
    const { t } = useI18n();
    const { currentEnableNotificationVrcSfx, toggleEnableNotificationVrcSfx } = useOthers();

    return (
        <CheckboxContainer
            setting_id="notification_vrc_sfx"
            label={t("config_page.others.notification_vrc_sfx.label")}
            desc={t("config_page.others.notification_vrc_sfx.desc")}
            variable={currentEnableNotificationVrcSfx}
            toggleFunction={toggleEnableNotificationVrcSfx}
        />
    );
};

const LocalChatSendSoundContainer = () => {
    const { t } = useI18n();
    const { currentLocalChatSendSound, toggleLocalChatSendSound } = useOthers();

    return (
        <CheckboxContainer
            setting_id="local_chat_send_sound"
            label={t("config_page.others.local_chat_send_sound.label")}
            desc={t("config_page.others.local_chat_send_sound.desc")}
            variable={currentLocalChatSendSound}
            toggleFunction={toggleLocalChatSendSound}
        />
    );
};

const LocalChatSendSoundOptions = () => {
    const { t } = useI18n();
    const previewDispatching = useRef(false);
    const {
        currentLocalChatSendSoundVolume,
        setLocalChatSendSoundVolume,
        currentLocalChatSendSoundVariant,
        setLocalChatSendSoundVariant,
    } = useOthers();
    const volumeLabel = t("config_page.others.local_chat_send_sound_volume");
    const variant = "config_page.others.local_chat_send_sound_variant";
    const variantLabel = t(`${variant}.label`);
    const changingSound = currentLocalChatSendSoundVolume.state === "pending"
        || currentLocalChatSendSoundVariant.state === "pending";
    const previewSound = async () => {
        if (previewDispatching.current) return;
        previewDispatching.current = true;
        try {
            // Admit the preview immediately instead of queuing it behind other UI requests.
            await invoke("backend_request", { request: { endpoint: "/run/preview_local_chat_send_sound" } });
        } finally {
            previewDispatching.current = false;
        }
    };

    return (
        <>
            <SliderContainer
                setting_id="local_chat_send_sound_volume"
                label={volumeLabel}
                ariaLabel={volumeLabel}
                valueLabelFormat="value %"
                variable={currentLocalChatSendSoundVolume.data}
                setterFunction={setLocalChatSendSoundVolume}
                min={0}
                max={100}
                step={1}
                show_label_values={[0, 25, 50, 75, 100]}
            />
            <TemplatesContainerWrapper setting_id="local_chat_send_sound_variant" label={variantLabel}>
                <LabelComponent label={variantLabel} />
                <div className={styles.send_sound_controls}>
                    <DropdownMenu
                        dropdown_id="local_chat_send_sound_variant"
                        label={variantLabel}
                        selected_id={currentLocalChatSendSoundVariant.data}
                        state={currentLocalChatSendSoundVariant.state}
                        list={Object.fromEntries(["message_pop", "message_swoosh", "ui_bubble"].map(id => [id, t(`${variant}.${id}`)]))}
                        selectFunction={({ selected_id }) => setLocalChatSendSoundVariant(selected_id)}
                    />
                    <ActionButton
                        label={t("config_page.others.local_chat_send_sound_preview")}
                        disabled={changingSound}
                        onclickFunction={previewSound}
                    />
                </div>
            </TemplatesContainerWrapper>
        </>
    );
};

const SendReceivedMessageToVrcContainer = () => {
    const { t } = useI18n();
    const { currentEnableSendReceivedMessageToVrc, toggleEnableSendReceivedMessageToVrc } = useOthers();

    return (
        <CheckboxContainer
            setting_id="send_received_message_to_vrc"
            label={t("config_page.others.send_received_message_to_vrc.label")}
            desc={t("config_page.others.send_received_message_to_vrc.desc")}
            variable={currentEnableSendReceivedMessageToVrc}
            toggleFunction={toggleEnableSendReceivedMessageToVrc}
        />
    );
};

const SendMessageFormatPartsContainer = () => {
    const { t } = useI18n();
    const {
        currentSendMessageFormatParts,
        setSendMessageFormatParts,
    } = useOthers();

    return (
        <MessageFormatContainer
            setting_id="send_message_format"
            label={t("config_page.others.send_message_format.label")}
            desc={t("config_page.others.send_message_format.desc")}
            variable={currentSendMessageFormatParts}
            setFunction={setSendMessageFormatParts}
            format_id="send"
        />
    );
};

const ReceivedMessageFormatPartsContainer = () => {
    const { t } = useI18n();
    const {
        currentReceivedMessageFormatParts,
        setReceivedMessageFormatParts,
    } = useOthers();

    return (
        <MessageFormatContainer
            setting_id="received_message_format"
            label={t("config_page.others.received_message_format.label")}
            desc={t("config_page.others.received_message_format.desc")}
            variable={currentReceivedMessageFormatParts}
            setFunction={setReceivedMessageFormatParts}
            format_id="received"
        />
    );
};

export const ReadingDisplaySettings = () => {
    const { t } = useI18n();
    const { asyncStdoutToPython } = useStdoutToPython();
    const {
        currentSudachiDictionary: { data: dictionary },
        currentConvertMessageToRomaji, toggleConvertMessageToRomaji,
        currentConvertMessageToHiragana, toggleConvertMessageToHiragana,
    } = useOthers();
    const display = readingDisplay(dictionary, {
        romaji: currentConvertMessageToRomaji.data,
        hiragana: currentConvertMessageToHiragana.data,
    });
    const prefix = "config_page.others.sudachi_dictionary";
    const cancel = () => asyncStdoutToPython(CANCEL_ENDPOINT);
    const commonDesc = [
        t("config_page.others.common_convert_message_hiragana_romaji.desc_1"),
        t("config_page.others.common_convert_message_hiragana_romaji.desc_2"),
    ];
    const hiraganaLabel = t("config_page.others.convert_message_to_hiragana.label");
    const romajiDesc = t("config_page.others.convert_message_to_romaji.desc", { convert_message_to_hiragana: hiraganaLabel });

    return (
        <div>
            {display.notice && (
                <TemplatesContainerWrapper setting_id="sudachi_dictionary" label={t(`${prefix}.label`)} add_break_point={false}>
                    <LabelComponent label={t(`${prefix}.label`)} desc={<span role="status" className={styles.dictionary_desc}>
                        {t(`${prefix}.${display.error}`, { target: t(`${prefix}.${display.target}`) })}
                    </span>} />
                </TemplatesContainerWrapper>
            )}
            <ReadingOption
                setting_id="convert_message_to_romaji"
                label={t("config_page.others.convert_message_to_romaji.label")}
                desc={[...commonDesc, romajiDesc].join("\n")}
                variable={currentConvertMessageToRomaji}
                checked={display.options.romaji.checked}
                toggleFunction={toggleConvertMessageToRomaji}
                downloading={display.options.romaji.downloading} progress={display.progress} cancel={cancel}
            />
            <ReadingOption
                setting_id="convert_message_to_hiragana" label={hiraganaLabel} desc={commonDesc.join("\n")}
                variable={currentConvertMessageToHiragana}
                checked={display.options.hiragana.checked}
                toggleFunction={toggleConvertMessageToHiragana}
                downloading={display.options.hiragana.downloading} progress={display.progress} cancel={cancel}
            />
        </div>
    );
};

const ReadingOption = ({ setting_id, label, desc, variable, checked, toggleFunction, downloading, progress, cancel }) => (
    <TemplatesContainerWrapper setting_id={setting_id} label={label} add_break_point={false}>
        <LabelComponent label={label} desc={desc} />
        {downloading
            ? <DownloadProgress id={label} progress={progress} onCancel={cancel} />
            : <Checkbox label={label} variable={{ ...variable, data: checked }} toggleFunction={toggleFunction} />}
    </TemplatesContainerWrapper>
);

const TelemetryContainer = () => {
    const { t } = useI18n();
    const { currentTelemetry, toggleTelemetry } = useOthers();

    return (
        <CheckboxContainer
            setting_id="telemetry"
            label={t("config_page.others.telemetry.label")}
            webpage_url="https://posthog.com/privacy"
            open_webpage_label={t("config_page.others.telemetry.posthog_privacy_policy_label")}
            desc={t("config_page.others.telemetry.desc")}
            variable={currentTelemetry}
            toggleFunction={toggleTelemetry}
        />
    );
};
