import { useEffect, useState } from "react";
import { atom, useAtom } from "jotai";
import { useI18n } from "@useI18n";
import styles from "./Transcription.module.scss";
import { genNumObjArray } from "@utils";
import { useStore_SelectedConfigTabId } from "@store";
import {
    speechModelInfo, localModelName, sideModelId, sideModelSelection, localModelChoices, speechModelStatus,
} from "@logics_configs/config_page_setter/localTranscription";
import modelSelectorStyles from "../_components/model_selector/ModelSelector.module.scss";

import {
    useTranscription,
    useModels,
    useRefreshModelListOnOpen,
} from "@logics_configs";

import {
    WordFilterContainer,
    DropdownMenuContainer,
    MultiDropdownMenuContainer,
    SliderContainer,
    SwitchBoxContainer,
    TemplatesContainerWrapper,
} from "../_templates/Templates";

import {
    SectionLabelComponent,
    LabelComponent,
    RadioButton,
} from "../_components";

import { transcriptionApis } from "@logics_configs/config_page_setter/transcriptionApis";
import { SettingCard } from "../_components/SettingCard";
import { WordListEditor } from "../_components/word_filter/WordFilter";
import { SpeechConnection } from "./SpeechConnection";
import { ComputeDevice } from "../_components/compute_device/ComputeDevice";

export const Transcription = () => {
    return (
        <div className={styles.container}>
            <TranscriptionEngine_Container />
            <Mic_Container />
            <Speaker_Container />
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

const secondsOptions = t => Object.fromEntries(
    Object.keys(genNumObjArray(31)).map(value => [value, t("common.seconds", { value })])
);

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
            list={secondsOptions(t)}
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
            list={secondsOptions(t)}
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
            list={secondsOptions(t)}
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
            list={secondsOptions(t)}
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



// Off: both sides use one engine (the cards set both). On: the speaker has its own cards. Not a setting
// of its own: on while the sides differ, and kept for this run once the user turns it on.
const separateSpeakerAtom = atom(null);

const TranscriptionEngine_Container = () => {
    const { t } = useI18n();
    const { currentMicTranscriptionEngine, currentSpeakerTranscriptionEngine, setSelectedTranscriptionEngine } = useTranscription();
    const [chosen, setChosen] = useAtom(separateSpeakerAtom);
    const mic = currentMicTranscriptionEngine.data;
    const speaker = currentSpeakerTranscriptionEngine.data;
    const separate = chosen ?? (Boolean(mic) && Boolean(speaker) && mic !== speaker);
    const local = mic === "Whisper" || speaker === "Whisper";
    const prefix = "config_page.transcription.separate_speaker_engine";
    const toggle = () => {
        // back to one engine: the speaker takes the microphone's
        if (separate && mic !== speaker) setSelectedTranscriptionEngine(mic);
        setChosen(!separate);
    };

    return (
        <div>
            <SectionLabelComponent label={t("config_page.transcription.section_label_transcription_engines")} />
            <TranscriptionRoutes_Box />
            <TranscriptionEngine_Box side={separate ? "mic" : "both"} />
            <SwitchBoxContainer setting_id="separate_speaker_engine" label={t(`${prefix}.label`)} desc={t(`${prefix}.desc`)}
                variable={{ data: separate, state: "ok" }} toggleFunction={toggle} />
            {separate && <TranscriptionEngine_Box side="speaker" />}
            {local && (
                <>
                    <LocalModel_Box />
                    <FallbackEngine_Box />
                    <TranscriptionComputeDevice_Box />
                    <HintWordsBox />
                    {mic === "Whisper" && <><MicAvgLogprobContainer /><MicNoSpeechProbContainer /></>}
                    {speaker === "Whisper" && <><SpeakerAvgLogprobContainer /><SpeakerNoSpeechProbContainer /></>}
                </>
            )}
        </div>
    );
};

// The engine cards of one side, or of both ("both": the cards set the two sides at once)
const TranscriptionEngine_Box = ({ side }) => {
    const { t } = useI18n();
    const tr = useTranscription();
    const { currentSelectableTranscriptionEngines } = tr;
    const current = side === "speaker" ? tr.currentSpeakerTranscriptionEngine : tr.currentMicTranscriptionEngine;
    const set = { both: tr.setSelectedTranscriptionEngine, mic: tr.setMicTranscriptionEngine, speaker: tr.setSpeakerTranscriptionEngine }[side];
    const [setup, setSetup] = useState(null);
    useEffect(() => {
        if (setup && currentSelectableTranscriptionEngines.data.includes(setup)) setSetup(null);
    }, [setup, currentSelectableTranscriptionEngines.data]);
    const ids = ["Google", "Whisper", ...transcriptionApis.map(api => api.id)];
    const name = id => t(`config_page.transcription.select_transcription_engine.engines.${id}`);
    const active = transcriptionApis.find(api => api.id === (setup ?? current.data));
    const label = side === "both" ? t("config_page.transcription.select_transcription_engine.label")
        : t("config_page.transcription.select_transcription_engine.side_label", { side: t(`config_page.transcription.select_transcription_engine.sides.${side}`) });
    const settingId = side === "speaker" ? "speaker_transcription_engine" : "select_transcription_engine";
    return (
        <div className={styles.engine} data-setting-id={settingId} data-setting-label={label}>
            {side !== "both" && <p className={styles.side_label}>{label}</p>}
            <RadioButton cards name={settingId} label={label}
                checked_variable={current}
                selectFunction={id => { setSetup(null); set(id); }}
                options={ids.map(id => {
                    const api = transcriptionApis.some(provider => provider.id === id);
                    // Google / local stay selectable as before: the backend refreshes the list only at startup and on key saves
                    const disabled = api && !currentSelectableTranscriptionEngines.data.includes(id);
                    const tag = api ? "api" : id === "Google" ? "free" : "local";
                    return { id, label: name(id), disabled, tag: t(`config_page.transcription.select_transcription_engine.tags.${tag}`),
                        action: disabled && api && <button className={styles.setup} aria-expanded={setup === id}
                            aria-label={t("config_page.transcription.select_transcription_engine.connection", { engine: name(id) })}
                            onClick={() => setSetup(setup === id ? null : id)}>{t("config_page.transcription.select_transcription_engine.setup")}</button> };
                })} />
            {active && <SpeechConnection key={active.id} provider={active} label={name(active.id)} />}
        </div>
    );
};

// What each side recognizes with now, as the backend routes it (a side on its fallback says so)
const TranscriptionRoutes_Box = () => {
    const { t } = useI18n();
    const { currentTranscriptionRoutes, currentSpeechServerState, currentSelectedWhisperWeightType } = useTranscription();
    const prefix = "config_page.transcription.transcription_routes";
    const engineName = id => t(`config_page.transcription.select_transcription_engine.engines.${id}`, { defaultValue: id });
    const lines = ["mic", "speaker"].map(side => {
        const route = currentTranscriptionRoutes.data?.[side];
        if (!route) return null;
        const sideName = t(`config_page.transcription.select_transcription_engine.sides.${side}`);
        const modelName = route.model ? localModelName(route.route === "engine" ? `whisper:${route.model}` : route.model) : "";
        if (route.route === "fallback" || route.route === "none") {
            const key = route.route === "fallback" ? "fallback" : "none";
            const engine = route.fallback === "Whisper"
                ? t("config_page.transcription.transcription_fallback_engine.local", { model: localModelName(`whisper:${currentSelectedWhisperWeightType.data}`) })
                : engineName(route.fallback ?? "");
            return { side, warn: true, text: t(`${prefix}.${key}`, { side: sideName, language: route.language, model: modelName, engine }) };
        }
        const target = route.engine === "Whisper" ? `${engineName("Whisper")} ・ ${modelName}` : engineName(route.engine);
        const status = route.route === "speech" ? speechModelStatus(currentSpeechServerState.data, route.model) : null;
        const state = status && (status.state === "unavailable"
            ? t("config_page.transcription.local_transcription_model.state.unavailable_reason", { reason: t(`config_page.transcription.local_transcription_model.reason.${status.reason}`, { defaultValue: status.reason ?? "" }) })
            : t(`config_page.transcription.local_transcription_model.state.${status.state}`, { defaultValue: status.state }));
        const text = route.language ? t(`${prefix}.line_language`, { side: sideName, language: route.language, target }) : t(`${prefix}.line`, { side: sideName, target });
        return { side, warn: status?.state === "unavailable", text: state ? `${text}（${state}）` : text };
    }).filter(Boolean);
    const label = t(`${prefix}.label`);
    return (
        <TemplatesContainerWrapper setting_id="transcription_routes" label={label}>
            <div className={styles.routes}>
                <LabelComponent label={label} />
                <ul aria-live="polite">
                    {lines.map(line => <li key={line.side} className={line.warn ? styles.route_warning : undefined}>{line.text}</li>)}
                </ul>
            </div>
        </TemplatesContainerWrapper>
    );
};

const ModelsLink = ({ link }) => link;

// Each side using local AI transcription can use the shared Whisper weight or a speech.cpp model.
const LocalModel_Box = () => {
    const { t } = useI18n();
    const tr = useTranscription();
    const { catalog } = useModels();
    const { updateSelectedConfigTabId } = useStore_SelectedConfigTabId();
    useRefreshModelListOnOpen();
    const prefix = "config_page.transcription.local_transcription_model";
    const weight = tr.currentSelectedWhisperWeightType.data;
    const sides = [
        { side: "mic", engine: tr.currentMicTranscriptionEngine, model: tr.currentMicSpeechModel, setModel: tr.setMicSpeechModel },
        { side: "speaker", engine: tr.currentSpeakerTranscriptionEngine, model: tr.currentSpeakerSpeechModel, setModel: tr.setSpeakerSpeechModel },
    ].filter(item => item.engine.data === "Whisper");
    const choiceLabel = ({ id, kind, missing }) => {
        const languages = catalog.find(model => model.id === id)?.languages?.length;
        const info = speechModelInfo(id, languages);
        const base = kind === "whisper" ? `${localModelName(id)} ・ ${t(`${prefix}.all_languages`)}`
            : info.trait ? `${info.name} ・ ${t(`config_page.transcription.local_transcription_model.traits.${info.trait}`, { count: info.count })}` : info.name;
        return missing ? t(`${prefix}.not_installed`, { label: base }) : base;
    };
    const installed = localModelChoices(tr.currentWhisperWeightTypeStatus.data, tr.currentSpeechWeightTypeStatus.data, "");
    const dropdowns = sides.map(({ side, model, setModel }) => {
        const selected = sideModelId(model.data, weight);
        const choices = localModelChoices(tr.currentWhisperWeightTypeStatus.data, tr.currentSpeechWeightTypeStatus.data, selected);
        return {
            dropdown_id: `${side}_local_model`,
            secondary_label: t(`config_page.transcription.select_transcription_engine.sides.${side}`),
            label: `${t(`${prefix}.label`)} ${t(`config_page.transcription.select_transcription_engine.sides.${side}`)}`,
            selected_id: selected,
            list: Object.fromEntries(choices.map(choice => [choice.id, choiceLabel(choice)])),
            selectFunction: ({ selected_id }) => {
                const { speechModel, whisperWeight } = sideModelSelection(selected_id);
                if (whisperWeight && whisperWeight !== weight) tr.setSelectedWhisperWeightType(whisperWeight);
                if (speechModel !== model.data) setModel(speechModel);
            },
            state: model.state === "pending" || tr.currentSelectedWhisperWeightType.state === "pending" ? "pending" : "ok",
        };
    });
    const hasModels = installed.length > 0;
    const link = (
        <button type="button" className={hasModels ? modelSelectorStyles.link : modelSelectorStyles.primary}
            onClick={() => updateSelectedConfigTabId("models")}>
            {t(hasModels ? "config_page.models.download_other" : "config_page.models.download_in_models")}
        </button>
    );
    return (
        <MultiDropdownMenuContainer setting_id="local_transcription_model" label={t(`${prefix}.label`)} desc={t(`${prefix}.desc`)}
            dropdown_settings={[...dropdowns, { insert_component: ModelsLink, insert_component_props: { link }, insert_to: "after" }]} />
    );
};

// The engine of a side whose speech.cpp model does not know its language ("" = none: the side stops)
const FallbackEngine_Box = () => {
    const { t } = useI18n();
    const { currentTranscriptionFallbackEngine, setTranscriptionFallbackEngine, currentSelectableTranscriptionEngines,
        currentSelectedWhisperWeightType } = useTranscription();
    const prefix = "config_page.transcription.transcription_fallback_engine";
    const engines = ["Whisper", "Google", "Groq_Whisper", "OpenAI_Whisper", "Custom_Whisper"];
    const list = {
        "": t(`${prefix}.none`),
        ...Object.fromEntries(engines.map(id => [id, id === "Whisper"
            ? t(`${prefix}.local`, { model: localModelName(`whisper:${currentSelectedWhisperWeightType.data}`) })
            : t(`config_page.transcription.select_transcription_engine.engines.${id}`)])),
    };
    // an online engine only once it is connected; local Whisper always (the backend skips it without the weight)
    const disabled = engines.filter(id => id !== "Whisper" && !currentSelectableTranscriptionEngines.data.includes(id));
    return (
        <DropdownMenuContainer dropdown_id="transcription_fallback_engine" label={t(`${prefix}.label`)} desc={t(`${prefix}.desc`)}
            selected_id={currentTranscriptionFallbackEngine.data} list={list} disabled_ids={disabled}
            selectFunction={({ selected_id }) => setTranscriptionFallbackEngine(selected_id)}
            state={currentTranscriptionFallbackEngine.state} />
    );
};

const HintWordsBox = () => {
    const { t } = useI18n();
    const { currentTranscriptionHintWords, updateTranscriptionHintWords, setTranscriptionHintWords } = useTranscription();
    const label = t("config_page.transcription.transcription_hint_words.label");
    return (
        <SettingCard id="transcription_hint_words" label={label} desc={t("config_page.transcription.transcription_hint_words.desc")}>
            <WordListEditor current={currentTranscriptionHintWords} updateList={updateTranscriptionHintWords}
                setList={setTranscriptionHintWords} label={label} placeholder={t("config_page.transcription.transcription_hint_words.placeholder")} />
        </SettingCard>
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
            note={t("config_page.transcription.transcription_compute_device.note")}
            dropdownIdPrefix="transcription"
            currentDeviceList={currentSelectableTranscriptionComputeDeviceList}
            currentSelectedDevice={currentSelectedTranscriptionComputeDevice}
            setSelectedDevice={setSelectedTranscriptionComputeDevice}
            currentSelectedComputeType={currentSelectedTranscriptionComputeType}
            setSelectedComputeType={setSelectedTranscriptionComputeType}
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
