import { useI18n } from "@useI18n";
import styles from "./Transcription.module.scss";
import { genNumObjArray } from "@utils";

import {
    useTranscription,
} from "@logics_configs";

import {
    WordFilterContainer,
    DownloadModelsContainer,
    RadioButtonContainer,
    DropdownMenuContainer,
    SliderContainer,
    SwitchBoxContainer,
    LabelOnlyContainer,
} from "../_templates/Templates";

import {
    SectionLabelComponent,
} from "../_components";

import { ComputeDevice } from "../_components/compute_device/ComputeDevice";

export const Transcription = () => {
    return (
        <div className={styles.container}>
            <Mic_Container />
            <Speaker_Container />
            <TranscriptionEngine_Container />
            <Speech_Container />
        </div>
    );
};


const Mic_Container = () => {
    const { t } = useI18n();
    return (
        <div>
            <SectionLabelComponent label={t("config_page.transcription.section_label_mic")} />
            <MicRecordTimeout_Box />
            <MicPhraseTimeout_Box />
            <MicMaxWords_Box />
            <MicWordFilter_Box />
        </div>
    );
};

const MicRecordTimeout_Box = () => {
    const { t } = useI18n();
    const { currentMicRecordTimeout, setMicRecordTimeout } = useTranscription();

    const selectFunction = (selected_data) => {
        setMicRecordTimeout(selected_data.selected_id);
    };

    return (
        <DropdownMenuContainer
            dropdown_id="mic_record_timeout"
            label={t("config_page.transcription.mic_record_timeout.label")}
            desc={t("config_page.transcription.mic_record_timeout.desc")}
            selected_id={currentMicRecordTimeout.data}
            list={genNumObjArray(31)}
            selectFunction={selectFunction}
            state={currentMicRecordTimeout.state}
        />
    );
};
const MicPhraseTimeout_Box = () => {
    const { t } = useI18n();
    const { currentMicPhraseTimeout, setMicPhraseTimeout } = useTranscription();

    const selectFunction = (selected_data) => {
        setMicPhraseTimeout(selected_data.selected_id);
    };

    return (
        <DropdownMenuContainer
            dropdown_id="mic_phrase_timeout"
            label={t("config_page.transcription.mic_phrase_timeout.label")}
            desc={t("config_page.transcription.mic_phrase_timeout.desc")}
            selected_id={currentMicPhraseTimeout.data}
            list={genNumObjArray(31)}
            selectFunction={selectFunction}
            state={currentMicPhraseTimeout.state}
        />
    );
};
const MicMaxWords_Box = () => {
    const { t } = useI18n();
    const { currentMicMaxWords, setMicMaxWords } = useTranscription();

    const selectFunction = (selected_data) => {
        setMicMaxWords(selected_data.selected_id);
    };

    return (
        <DropdownMenuContainer
            dropdown_id="mic_max_phrase"
            label={t("config_page.transcription.mic_max_phrase.label")}
            desc={t("config_page.transcription.mic_max_phrase.desc")}
            selected_id={currentMicMaxWords.data}
            list={genNumObjArray(31)}
            selectFunction={selectFunction}
            state={currentMicMaxWords.state}
        />
    );
};

const MicWordFilter_Box = () => {
    const { t } = useI18n();

    return (
        <WordFilterContainer
            label={t("config_page.transcription.mic_word_filter.label")}
            desc={t("config_page.transcription.mic_word_filter.desc")}
        />
    );
};




const Speaker_Container = () => {
    const { t } = useI18n();
    return (
        <div>
            <SectionLabelComponent label={t("config_page.transcription.section_label_speaker")} />
            <SpeakerRecordTimeout_Box />
            <SpeakerPhraseTimeout_Box />
            <SpeakerMaxWords_Box />
        </div>
    );
};

const SpeakerRecordTimeout_Box = () => {
    const { t } = useI18n();
    const { currentSpeakerRecordTimeout, setSpeakerRecordTimeout } = useTranscription();

    const selectFunction = (selected_data) => {
        setSpeakerRecordTimeout(selected_data.selected_id);
    };

    return (
        <DropdownMenuContainer
            dropdown_id="speaker_record_timeout"
            desc={t("config_page.transcription.speaker_record_timeout.desc")}
            label={t("config_page.transcription.speaker_record_timeout.label")}
            selected_id={currentSpeakerRecordTimeout.data}
            list={genNumObjArray(31)}
            selectFunction={selectFunction}
            state={currentSpeakerRecordTimeout.state}
        />
    );
};
const SpeakerPhraseTimeout_Box = () => {
    const { t } = useI18n();
    const { currentSpeakerPhraseTimeout, setSpeakerPhraseTimeout } = useTranscription();

    const selectFunction = (selected_data) => {
        setSpeakerPhraseTimeout(selected_data.selected_id);
    };
    return (
        <DropdownMenuContainer
            dropdown_id="speaker_phrase_timeout"
            label={t("config_page.transcription.speaker_phrase_timeout.label")}
            desc={t("config_page.transcription.speaker_phrase_timeout.desc")}
            selected_id={currentSpeakerPhraseTimeout.data}
            list={genNumObjArray(31)}
            selectFunction={selectFunction}
            state={currentSpeakerPhraseTimeout.state}
        />
    );
};
const SpeakerMaxWords_Box = () => {
    const { t } = useI18n();
    const { currentSpeakerMaxWords, setSpeakerMaxWords } = useTranscription();

    const selectFunction = (selected_data) => {
        setSpeakerMaxWords(selected_data.selected_id);
    };

    return (
        <DropdownMenuContainer
            dropdown_id="speaker_max_phrase"
            label={t("config_page.transcription.speaker_max_phrase.label")}
            desc={t("config_page.transcription.speaker_max_phrase.desc")}
            selected_id={currentSpeakerMaxWords.data}
            list={genNumObjArray(61)}
            selectFunction={selectFunction}
            state={currentSpeakerMaxWords.state}
        />
    );
};



const TranscriptionEngine_Container = () => {
    const { t } = useI18n();
    const { currentSelectedTranscriptionEngine } = useTranscription();

    return (
        <div>
            <SectionLabelComponent label={t("config_page.transcription.section_label_transcription_engines")} />
            <TranscriptionEngine_Box />
            {currentSelectedTranscriptionEngine.data === "Whisper" && (
                <>
                    <WhisperWeightType_Box />
                    <TranscriptionComputeDevice_Box />
                    <MicAvgLogprobContainer />
                    <MicNoSpeechProbContainer />
                    <SpeakerAvgLogprobContainer />
                    <SpeakerNoSpeechProbContainer />
                </>
            )}
        </div>
    );
};

const TranscriptionEngine_Box = () => {
    const { t } = useI18n();
    const { currentSelectedTranscriptionEngine, setSelectedTranscriptionEngine } = useTranscription();

    return (
        <RadioButtonContainer
            label={t("config_page.transcription.select_transcription_engine.label")}
            selectFunction={setSelectedTranscriptionEngine}
            name="select_transcription_engine"
            options={[
                { id: "Google", label: "Google" },
                { id: "Whisper", label: "Whisper" },
            ]}
            checked_variable={currentSelectedTranscriptionEngine}
        />
    );
};

const WhisperWeightType_Box = () => {
    const { t } = useI18n();
    const {
        currentWhisperWeightTypeStatus,
        pendingWhisperWeightTypeStatus,
        downloadWhisperWeightTypeStatus,
    } = useTranscription();
    const { currentSelectedWhisperWeightType, setSelectedWhisperWeightType } = useTranscription();

    const selectFunction = (id) => {
        setSelectedWhisperWeightType(id);
    };

    const downloadStartFunction = (id) => {
        pendingWhisperWeightTypeStatus(id);
        downloadWhisperWeightTypeStatus(id);
    };

    const whisper_weight_types = currentWhisperWeightTypeStatus.data.map(item => {
        return {
            ...item,
            label: item.id,
        };
    });

    return (
        <>
            <DownloadModelsContainer
                label={t("config_page.transcription.whisper_weight_type.label")}
                desc={t(
                    "config_page.transcription.whisper_weight_type.desc",
                    { translator: t("main_page.translator") }
                )}
                name="whisper_weight_type"
                options={whisper_weight_types}
                checked_variable={currentSelectedWhisperWeightType}
                selectFunction={selectFunction}
                downloadStartFunction={downloadStartFunction}
            />
        </>
    );
};

const TranscriptionComputeDevice_Box = () => {
    const { t } = useI18n();
    const {
        currentSelectableTranscriptionComputeDeviceList,
        currentSelectedTranscriptionComputeDevice,
        setSelectedTranscriptionComputeDevice,
        currentSelectedTranscriptionComputeType,
        setSelectedTranscriptionComputeType,
    } = useTranscription();

    return (
        <ComputeDevice
            label={t("config_page.transcription.transcription_compute_device.label")}
            dropdownIdPrefix="transcription"
            currentDeviceList={currentSelectableTranscriptionComputeDeviceList}
            currentSelectedDevice={currentSelectedTranscriptionComputeDevice}
            setSelectedDevice={setSelectedTranscriptionComputeDevice}
            currentSelectedComputeType={currentSelectedTranscriptionComputeType}
            setSelectedComputeType={setSelectedTranscriptionComputeType}
        />
    );
};


// speech.cpp (local fast recognition per language). Independent of the selected transcription engine.
const SPEECH_MODEL_LABELS = { "haas-ja-v1.0": "Haas-ja v1.0" };
const speechModelLabel = (id) => SPEECH_MODEL_LABELS[id] ?? id;
const NOT_SET_MODEL_ID = "default";

const Speech_Container = () => {
    const { t } = useI18n();
    const { currentSelectableSpeechLanguageModels } = useTranscription();

    return (
        <div>
            <SectionLabelComponent label={t("config_page.transcription.speech.section_label")} />
            <SpeechWeightType_Box />
            {Object.keys(currentSelectableSpeechLanguageModels.data).map((language) => (
                <SpeechLanguageModel_Box key={language} language={language} />
            ))}
            <SpeechDevice_Box />
            <SpeechServerState_Box />
        </div>
    );
};

const SpeechWeightType_Box = () => {
    const { t } = useI18n();
    const {
        currentSpeechWeightTypeStatus,
        pendingSpeechWeightTypeStatus,
        downloadSpeechWeightTypeStatus,
    } = useTranscription();

    const downloadStartFunction = (id) => {
        pendingSpeechWeightTypeStatus(id);
        downloadSpeechWeightTypeStatus(id);
    };

    const speech_weight_types = currentSpeechWeightTypeStatus.data.map(item => ({
        ...item,
        label: speechModelLabel(item.id),
    }));

    return (
        <DownloadModelsContainer
            label={t("config_page.transcription.speech.model.label")}
            desc={t("config_page.transcription.speech.model.desc")}
            name="speech_weight_type"
            options={speech_weight_types}
            hide_input={true} // There is no "selected speech model": models are assigned per language below.
            checked_variable={{ data: "", state: "ok" }}
            selectFunction={() => {}}
            downloadStartFunction={downloadStartFunction}
        />
    );
};

const SpeechLanguageModel_Box = ({ language }) => {
    const { t } = useI18n();
    const {
        currentSpeechLanguageModels,
        setSpeechLanguageModels,
        currentSelectableSpeechLanguageModels,
        currentSpeechWeightTypeStatus,
    } = useTranscription();

    const downloaded_ids = currentSpeechWeightTypeStatus.data.filter(item => item.is_downloaded).map(item => item.id);
    const supported_ids = currentSelectableSpeechLanguageModels.data[language] ?? [];
    const installed_ids = supported_ids.filter(id => downloaded_ids.includes(id));

    const list = { [NOT_SET_MODEL_ID]: t("config_page.transcription.speech.use_selected_engine") };
    installed_ids.forEach(id => { list[id] = speechModelLabel(id); });

    const selectFunction = (selected_data) => {
        const { [language]: _removed, ...others } = currentSpeechLanguageModels.data;
        setSpeechLanguageModels(
            selected_data.selected_id === NOT_SET_MODEL_ID
                ? others
                : { ...others, [language]: selected_data.selected_id }
        );
    };

    return (
        <DropdownMenuContainer
            dropdown_id={`speech_language_model_${language}`}
            label={language}
            desc={installed_ids.length === 0 ? t("config_page.transcription.speech.model_not_downloaded_hint") : undefined}
            selected_id={currentSpeechLanguageModels.data[language] ?? NOT_SET_MODEL_ID}
            list={list}
            selectFunction={selectFunction}
            state={currentSpeechLanguageModels.state}
        />
    );
};

const SpeechDevice_Box = () => {
    const { t } = useI18n();
    const {
        currentSelectableSpeechDeviceList,
        currentSelectedSpeechDevice,
        setSelectedSpeechDevice,
    } = useTranscription();

    const list = Object.fromEntries(
        currentSelectableSpeechDeviceList.data.map(id => [id, t(`config_page.transcription.speech.device.${id}`, { defaultValue: id })])
    );

    return (
        <DropdownMenuContainer
            dropdown_id="speech_device"
            label={t("config_page.transcription.speech.device.label")}
            selected_id={currentSelectedSpeechDevice.data}
            list={list}
            selectFunction={(selected_data) => setSelectedSpeechDevice(selected_data.selected_id)}
            state={currentSelectedSpeechDevice.state}
        />
    );
};

const SpeechServerState_Box = () => {
    const { t } = useI18n();
    const { currentSpeechServerState, currentSpeechLanguageModels } = useTranscription();
    const { state, reason } = currentSpeechServerState.data;

    if (state === "stopped" && Object.keys(currentSpeechLanguageModels.data).length === 0) return null;

    return (
        <LabelOnlyContainer
            setting_id="speech_server_state"
            label={`${t("config_page.transcription.speech.state.label")}: ${t(`config_page.transcription.speech.state.${state}`, { defaultValue: state })}`}
            desc={(state === "unavailable" && reason) ? t(`config_page.transcription.speech.reason.${reason}`, { defaultValue: reason }) : undefined}
        />
    );
};






const MicAvgLogprobContainer = () => {
    const { t } = useI18n();
    const { currentMicAvgLogprob, setMicAvgLogprob } = useTranscription();
    return (
        <SliderContainer
            label="Mic Avg Logprob"
            desc={t("config_page.transcription.mic_avg_logprob.desc")}
            variable={currentMicAvgLogprob.data}
            setterFunction={setMicAvgLogprob}
            min={-2}
            max={0}
            step={0.1}
            marks_step={0.1}
            show_label_values={[-2, -1.8, -1.6, -1.4, -1.2, -1, -0.8, -0.6, -0.4, -0.2, 0]}
        />
    );
};

const MicNoSpeechProbContainer = () => {
    const { t } = useI18n();
    const { currentMicNoSpeechProb, setMicNoSpeechProb } = useTranscription();

    return (
        <SliderContainer
            label="Mic No Speech Prob"
            desc={t("config_page.transcription.mic_no_speech_prob.desc")}
            variable={currentMicNoSpeechProb.data}
            setterFunction={setMicNoSpeechProb}
            min={0}
            max={1}
            step={0.1}
            marks_step={0.1}
            show_label_values={[0, 0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9, 1]}
        />
    );
};

const SpeakerAvgLogprobContainer = () => {
    const { t } = useI18n();
    const { currentSpeakerAvgLogprob, setSpeakerAvgLogprob } = useTranscription();

    return (
        <SliderContainer
            label="Speaker Avg Logprob"
            desc={t("config_page.transcription.speaker_avg_logprob.desc")}
            variable={currentSpeakerAvgLogprob.data}
            setterFunction={setSpeakerAvgLogprob}
            min={-2}
            max={0}
            step={0.1}
            marks_step={0.1}
            show_label_values={[-2, -1.8, -1.6, -1.4, -1.2, -1, -0.8, -0.6, -0.4, -0.2, 0]}
        />
    );
};

const SpeakerNoSpeechProbContainer = () => {
    const { t } = useI18n();
    const { currentSpeakerNoSpeechProb, setSpeakerNoSpeechProb } = useTranscription();

    return (
        <SliderContainer
            label="Speaker No Speech Prob"
            desc={t("config_page.transcription.speaker_no_speech_prob.desc")}
            variable={currentSpeakerNoSpeechProb.data}
            setterFunction={setSpeakerNoSpeechProb}
            min={0}
            max={1}
            step={0.1}
            marks_step={0.1}
            show_label_values={[0, 0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9, 1]}
        />
    );
};