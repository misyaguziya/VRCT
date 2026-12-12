import { useI18n } from "@useI18n";
import styles from "./Others.module.scss";
import buttons from "../_components/_atoms/_download_button/_DownloadButton.module.scss";
import { useStdoutToPython } from "@useStdoutToPython";

import {
    useOpenFolder,
    useIsOscAvailable,
} from "@logics_common";

import {
    useOthers,
    useVr,
} from "@logics_configs";

import {
    CheckboxContainer,
    TemplatesContainerWrapper,
    MessageFormatContainer,
} from "../_templates/Templates";

import {
    LabelComponent,
    ActionButton,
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
                <SendOnlyTranslatedMessagesContainer />
                <AutoExportMessageLogsContainer />
                <VrcMicMuteSyncContainer />
                <SendMessageToVrcContainer />
                <VoiceTypingModeContainer />
            </div>
            <div>
                <SectionLabelComponent label={t("config_page.others.section_label_sounds")} />
                <EnableNotificationVrcSfxContainer />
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
    const { currentSudachiDictionary } = useOthers();
    const dictionary = currentSudachiDictionary.data;
    const available = dictionary.phase === "ready";
    return (
        <div>
            <SudachiDictionaryContainer dictionary={dictionary} />
            <ConvertMessageToRomajiContainer available={available} />
            <ConvertMessageToHiraganaContainer available={available} />
        </div>
    );
};

const SudachiDictionaryContainer = ({ dictionary }) => {
    const { t } = useI18n();
    const { asyncStdoutToPython } = useStdoutToPython();
    const { phase, percent, romaji, hiragana, reason } = dictionary;
    const prefix = "config_page.others.sudachi_dictionary";
    const target = romaji && hiragana ? "both" : hiragana ? "hiragana" : "romaji";
    const params = { percent, target: t(`${prefix}.${target}`), other: t(`${prefix}.${romaji ? "hiragana" : "romaji"}`) };
    const busy = phase === "downloading" || phase === "verifying";
    const action = {
        unavailable: "config_page.common.model_download_button_label",
        downloading: "config_page.models.cancel",
        verifying: "config_page.models.cancel",
        failed: `${prefix}.retry`,
        offline: `${prefix}.retry`,
        missing: `${prefix}.redownload`,
        cancelled: `${prefix}.redownload`,
    }[phase];
    let description = phase;
    if (phase === "ready" && romaji !== hiragana) description = "ready_other";
    if (phase === "failed" && ["disk_space", "write", "network"].includes(reason)) description = reason;
    const label = t(`${prefix}.label`);

    return (
        <TemplatesContainerWrapper setting_id="sudachi_dictionary" label={label} add_break_point={false}>
            <LabelComponent label={label} desc={<span className={styles.dictionary_desc}>{t(`${prefix}.${description}`, params)}</span>} />
            {action && (
                <div className={buttons.download_container}>
                    <button type="button" className={`${buttons.download_button} ${busy ? "" : buttons.primary}`}
                        onClick={() => asyncStdoutToPython(`/run/${busy ? "cancel" : "retry"}_sudachi_dictionary`)}>
                        {t(action)}
                    </button>
                </div>
            )}
        </TemplatesContainerWrapper>
    );
};

const ConvertMessageToRomajiContainer = ({ available }) => {
    const { t } = useI18n();
    const { currentConvertMessageToRomaji, toggleConvertMessageToRomaji } = useOthers();

    const desc_1 = t("config_page.others.common_convert_message_hiragana_romaji.desc_1");
    const desc_2 = t("config_page.others.common_convert_message_hiragana_romaji.desc_2");
    const desc_romaji = t(
        "config_page.others.convert_message_to_romaji.desc",
        { convert_message_to_hiragana: t("config_page.others.convert_message_to_hiragana.label") }
    );
    const desc = [desc_1, desc_2, desc_romaji].join("\n");

    return (
        <CheckboxContainer
            setting_id="convert_message_to_romaji"
            label={t("config_page.others.convert_message_to_romaji.label")}
            desc={desc}
            variable={currentConvertMessageToRomaji}
            is_available={available}
            toggleFunction={toggleConvertMessageToRomaji}
        />
    );
};

const ConvertMessageToHiraganaContainer = ({ available }) => {
    const { t } = useI18n();
    const { currentConvertMessageToHiragana, toggleConvertMessageToHiragana } = useOthers();

    const desc_1 = t("config_page.others.common_convert_message_hiragana_romaji.desc_1");
    const desc_2 = t("config_page.others.common_convert_message_hiragana_romaji.desc_2");
    const desc = [desc_1, desc_2].join("\n");

    return (
        <CheckboxContainer
            setting_id="convert_message_to_hiragana"
            label={t("config_page.others.convert_message_to_hiragana.label")}
            desc={desc}
            variable={currentConvertMessageToHiragana}
            is_available={available}
            toggleFunction={toggleConvertMessageToHiragana}
        />
    );
};

const TelemetryContainer = () => {
    const { t } = useI18n();
    const { currentTelemetry, toggleTelemetry } = useOthers();

    return (
        <CheckboxContainer
            setting_id="telemetry"
            label={t("config_page.others.telemetry.label")}
            webpage_url="https://posthog.com/privacy"
            open_webpage_label={t("config_page.others.telemetry.aptabase_privacy_policy_label")}
            desc={t("config_page.others.telemetry.desc")}
            variable={currentTelemetry}
            toggleFunction={toggleTelemetry}
        />
    );
};
