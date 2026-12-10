import { useEffect, useState } from "react";
import { atom, useAtom } from "jotai";
import { useI18n } from "@useI18n";
import styles from "./Transcription.module.scss";
import { genNumObjArray } from "@utils";
import { useStore_SelectedConfigTabId, useStore_SelectedPresetTabNumber, useStore_SelectedYourLanguages, useStore_SelectedTargetLanguages } from "@store";
import {
    usedSpeechLanguages, speechRowLanguages, addableSpeechLanguages, speechModelChoices, speechModelInfo,
    resolvePendingSpeech, speechRowStatus, speechLanguageSides, speechRoutes, speechSideModel,
} from "@logics_configs/config_page_setter/usedSpeechLanguages";
import { formatModelSize } from "@logics_configs/config_page_setter/modelInventory";
import modelSelectorStyles from "../_components/model_selector/ModelSelector.module.scss";

import {
    useTranscription,
    useModels,
} from "@logics_configs";

import {
    WordFilterContainer,
    ModelSelectorContainer,
    DropdownMenuContainer,
    MultiDropdownMenuContainer,
    SliderContainer,
    LabelOnlyContainer,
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
            <Speech_Container />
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
                    <HintWordsBox />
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
    const { currentSelectedTranscriptionEngine, setSelectedTranscriptionEngine, currentSelectableTranscriptionEngines } = useTranscription();
    const [setup, setSetup] = useState(null);
    useEffect(() => {
        if (setup && currentSelectableTranscriptionEngines.data.includes(setup)) setSetup(null);
    }, [setup, currentSelectableTranscriptionEngines.data]);
    const ids = ["Google", "Whisper", ...transcriptionApis.map(api => api.id)];
    const name = id => t(`config_page.transcription.select_transcription_engine.engines.${id}`);
    const active = transcriptionApis.find(api => api.id === (setup ?? currentSelectedTranscriptionEngine.data));
    const label = t("config_page.transcription.select_transcription_engine.label");
    return (
        <div className={styles.engine} data-setting-id="select_transcription_engine" data-setting-label={label}>
            <RadioButton cards name="select_transcription_engine" label={label}
                checked_variable={currentSelectedTranscriptionEngine}
                selectFunction={id => { setSetup(null); setSelectedTranscriptionEngine(id); }}
                options={ids.map(id => {
                    const api = transcriptionApis.some(provider => provider.id === id);
                    // Google / Whisper stay selectable as before: the backend refreshes the list only at startup and on key saves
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

const WhisperWeightType_Box = () => {
    const { t } = useI18n();
    const { currentWhisperWeightTypeStatus, currentSelectedWhisperWeightType, setSelectedWhisperWeightType } = useTranscription();

    return (
        <ModelSelectorContainer
            label={t("config_page.transcription.whisper_weight_type.label")}
            desc={t("config_page.transcription.whisper_weight_type.desc", { translator: t("main_page.translator") })}
            dropdown_id="whisper_weight_type"
            weights={currentWhisperWeightTypeStatus.data}
            selected={currentSelectedWhisperWeightType}
            selectFunction={setSelectedWhisperWeightType}
        />
    );
};

// speech.cpp (per-language local recognition). Independent of the selected transcription engine.
// Each language has a model for the microphone (SpeechLanguageModels) and one for the speaker
// (SpeakerSpeechLanguageModels: absent = same as the microphone, "" = the selected engine).
const NOT_SET_MODEL_ID = "default";
const SAME_AS_MIC_ID = "same_as_mic";
// side -> language -> model id waiting for its download; kept outside the component so it survives a tab switch
const pendingSpeechAssignmentsAtom = atom({ mic: {}, speaker: {} });

const useSpeechTables = () => {
    const transcription = useTranscription();
    return {
        mic: { table: transcription.currentSpeechLanguageModels, set: transcription.setSpeechLanguageModels },
        speaker: { table: transcription.currentSpeakerSpeechLanguageModels, set: transcription.setSpeakerSpeechLanguageModels },
    };
};

// A model's display name, and the label of the selected engine as a choice
const useSpeechModelNames = () => {
    const { t } = useI18n();
    const { catalog } = useModels();
    const { currentSelectedTranscriptionEngine } = useTranscription();
    const engine = currentSelectedTranscriptionEngine.data;
    return {
        modelName: id => speechModelInfo(id, catalog.find(model => model.id === id)?.languages?.length).name,
        engineLabel: t("config_page.transcription.speech.engine_option", {
            engine: t(`config_page.transcription.select_transcription_engine.engines.${engine}`, { defaultValue: engine }),
        }),
    };
};

const Speech_Container = () => {
    const { t } = useI18n();
    const {
        currentSelectableSpeechLanguageModels, currentSpeechWeightTypeStatus, currentSpeechServerState,
    } = useTranscription();
    const tables = useSpeechTables();
    const { updateSelectedConfigTabId } = useStore_SelectedConfigTabId();
    const { currentSelectedPresetTabNumber } = useStore_SelectedPresetTabNumber();
    const { currentSelectedYourLanguages } = useStore_SelectedYourLanguages();
    const { currentSelectedTargetLanguages } = useStore_SelectedTargetLanguages();
    const [pending, setPending] = useAtom(pendingSpeechAssignmentsAtom);
    const [added, setAdded] = useState([]);
    const tab = currentSelectedPresetTabNumber.data;
    const [your, target] = [currentSelectedYourLanguages.data?.[tab], currentSelectedTargetLanguages.data?.[tab]];
    const selectable = currentSelectableSpeechLanguageModels.data;
    const used = usedSpeechLanguages(your, target, selectable);
    const sides = speechLanguageSides(your, target);
    const rows = speechRowLanguages({
        used, assigned: { ...tables.mic.table.data, ...tables.speaker.table.data },
        pending: { ...pending.mic, ...pending.speaker }, added, selectable,
    });
    const addable = addableSpeechLanguages(selectable, rows);
    const hasModels = currentSpeechWeightTypeStatus.data.some(weight => weight.is_downloaded);
    const label = t("config_page.transcription.speech.label");

    // Assign a model chosen before its download once the download has finished (each side's own table).
    useEffect(() => {
        const next = { ...pending };
        let changed = false;
        for (const side of ["mic", "speaker"]) {
            if (Object.keys(pending[side]).length === 0) continue;
            const resolved = resolvePendingSpeech(pending[side], currentSpeechWeightTypeStatus.data, tables[side].table.data);
            if (resolved.assignments) tables[side].set(resolved.assignments);
            if (Object.keys(resolved.pending).length !== Object.keys(pending[side]).length) {
                next[side] = resolved.pending;
                changed = true;
            }
        }
        if (changed) setPending(next);
    }, [pending, currentSpeechWeightTypeStatus.data]);

    return (
        <div data-setting-id="speech" data-setting-label={label}>
            <SectionLabelComponent label={label} />
            <LabelOnlyContainer
                setting_id="speech_language_models"
                label={t("config_page.transcription.speech.intro.label")}
                desc={t("config_page.transcription.speech.intro.desc")}
            />
            {rows.length > 0 && <SpeechRoutes_Box your={your} target={target} />}
            {rows.map(language => <SpeechLanguageModel_Box key={language} language={language} sides={sides[language] ?? []} />)}
            {addable.length > 0 && (
                <DropdownMenuContainer
                    dropdown_id="speech_add_language"
                    label={t("config_page.transcription.speech.add_language.label")}
                    desc={t("config_page.transcription.speech.add_language.desc")}
                    placeholder={t("config_page.transcription.speech.add_language.placeholder")}
                    selected_id=""
                    list={Object.fromEntries(addable.map(name => [name, name]))}
                    selectFunction={({ selected_id }) => setAdded(old => [...old, selected_id])}
                    state="ok"
                />
            )}
            {rows.length === 0 && addable.length === 0 && (
                <LabelOnlyContainer setting_id="speech_no_supported_language" label={t("config_page.transcription.speech.no_supported_language")} />
            )}
            <TemplatesContainerWrapper setting_id="speech_manage_models" label={t("config_page.transcription.speech.manage_models.label")}>
                <LabelComponent label={t("config_page.transcription.speech.manage_models.label")}
                    desc={t("config_page.transcription.speech.manage_models.desc")} />
                <div className={modelSelectorStyles.controls}>
                    <button type="button" className={hasModels ? modelSelectorStyles.link : modelSelectorStyles.primary}
                        onClick={() => updateSelectedConfigTabId("models")}>
                        {t(hasModels ? "config_page.models.download_other" : "config_page.models.download_in_models")}
                    </button>
                </div>
            </TemplatesContainerWrapper>
            <SpeechDevice_Box />
            {currentSpeechServerState.data.models === undefined && <SpeechServerState_Box />}
        </div>
    );
};

// What the microphone and the speaker recognize with now, as the backend routes them: a side left
// without a model for its language (e.g. after swapping the languages) says so here.
const SpeechRoutes_Box = ({ your, target }) => {
    const { t } = useI18n();
    const tables = useSpeechTables();
    const { modelName, engineLabel } = useSpeechModelNames();
    const { currentSelectableSpeechLanguageModels } = useTranscription();
    const prefix = "config_page.transcription.speech";
    const lines = speechRoutes(your, target, tables.mic.table.data, tables.speaker.table.data).map(route => {
        const side = t(`${prefix}.sides.${route.side}`);
        if (route.multiple) return t(`${prefix}.routes.multiple`, { side });
        if (!route.language) return null;
        const supported = (currentSelectableSpeechLanguageModels.data?.[route.language]?.length ?? 0) > 0;
        const targetLabel = route.model ? modelName(route.model)
            : supported ? t(`${prefix}.routes.not_assigned`, { engine: engineLabel, side }) : engineLabel;
        return t(`${prefix}.routes.line`, { side, language: route.language, target: targetLabel });
    }).filter(Boolean);
    return <LabelOnlyContainer setting_id="speech_routes" label={t(`${prefix}.routes.label`)} desc={lines.join("\n")} />;
};

const SpeechLanguageModel_Box = ({ language, sides }) => {
    const { t, i18n } = useI18n();
    const {
        currentSelectableSpeechLanguageModels,
        currentSpeechWeightTypeStatus,
        currentSpeechServerState,
        pendingSpeechWeightTypeStatus,
        downloadSpeechWeightTypeStatus,
    } = useTranscription();
    const tables = useSpeechTables();
    const { catalog } = useModels();
    const { modelName, engineLabel } = useSpeechModelNames();
    const [pending, setPending] = useAtom(pendingSpeechAssignmentsAtom);

    const weights = currentSpeechWeightTypeStatus.data;
    const choices = speechModelChoices(currentSelectableSpeechLanguageModels.data[language] ?? [], weights);
    const prefix = "config_page.transcription.speech";
    const micTable = tables.mic.table.data;
    const speakerTable = tables.speaker.table.data;

    const modelSize = id => formatModelSize(catalog.find(model => model.id === id)?.size ?? 0, i18n.language);
    const modelLabel = ({ id, status }) => {
        const info = speechModelInfo(id, catalog.find(model => model.id === id)?.languages?.length);
        const base = info.trait ? `${info.name} ・ ${t(`${prefix}.traits.${info.trait}`, { count: info.count })}` : info.name;
        if (status === "installed") return base;
        return t(`${prefix}.${status === "downloading" ? "option_downloading" : "option_not_installed"}`, { label: base, size: modelSize(id) });
    };
    const models = Object.fromEntries(choices.map(choice => [choice.id, modelLabel(choice)]));

    // The speaker's entry: removed = same as the microphone, "" = the selected engine, else a model id.
    const select = side => ({ selected_id }) => {
        const { table, set } = tables[side];
        const { [language]: _removed, ...others } = table.data;
        setPending(old => {
            const { [language]: _waiting, ...rest } = old[side];
            return { ...old, [side]: rest };
        });
        if (selected_id === SAME_AS_MIC_ID) return set(others);
        if (selected_id === NOT_SET_MODEL_ID) return set(side === "speaker" ? { ...others, [language]: "" } : others);
        const choice = choices.find(item => item.id === selected_id);
        if (choice?.status === "installed") return set({ ...others, [language]: selected_id });
        // Not installed yet: download it, then assign it when it arrives (see Speech_Container)
        if (choice?.status === "missing") {
            pendingSpeechWeightTypeStatus(selected_id);
            downloadSpeechWeightTypeStatus(selected_id);
        }
        setPending(old => ({ ...old, [side]: { ...old[side], [language]: selected_id } }));
    };

    const micModel = micTable[language];
    const speakerOwn = speakerTable[language];
    const micSelected = pending.mic[language] ?? micModel ?? NOT_SET_MODEL_ID;
    const speakerSelected = pending.speaker[language] ?? (speakerOwn === undefined ? SAME_AS_MIC_ID : speakerOwn || NOT_SET_MODEL_ID);
    const dropdowns = [
        {
            dropdown_id: `speech_language_model_${language}`,
            secondary_label: t(`${prefix}.sides.mic`),
            label: `${language} ${t(`${prefix}.sides.mic`)}`,
            selected_id: micSelected,
            list: { [NOT_SET_MODEL_ID]: engineLabel, ...models },
            selectFunction: select("mic"),
            state: tables.mic.table.state,
        },
        {
            dropdown_id: `speech_speaker_language_model_${language}`,
            secondary_label: t(`${prefix}.sides.speaker`),
            label: `${language} ${t(`${prefix}.sides.speaker`)}`,
            selected_id: speakerSelected,
            list: { [SAME_AS_MIC_ID]: t(`${prefix}.speaker_same`, { model: micModel ? modelName(micModel) : engineLabel }), [NOT_SET_MODEL_ID]: engineLabel, ...models },
            selectFunction: select("speaker"),
            state: tables.speaker.table.state,
        },
    ];

    // What to say after the sides in use: download progress, a download error, or the server status of the assigned models
    const waiting = pending.mic[language] ?? pending.speaker[language];
    const waitingWeight = weights.find(weight => weight.id === waiting);
    const failedWeight = weights.find(weight => weight.error && choices.some(choice => choice.id === weight.id));
    const assignedIds = [...new Set(["mic", "speaker"].map(side => speechSideModel(micTable, speakerTable, language, side)).filter(Boolean))];
    const rowStatus = assignedIds.map(id => speechRowStatus(currentSpeechServerState.data, id)).find(Boolean);
    let detail = null;
    if (waitingWeight) {
        detail = t("config_page.models.downloading_model", { model: modelName(waiting), progress: `${Math.round(waitingWeight.progress ?? 0)}%` });
    } else if (failedWeight) {
        detail = t(`config_page.models.${failedWeight.error}`, { size: modelSize(failedWeight.id) });
    } else if (rowStatus?.state === "unavailable") {
        detail = t(`${prefix}.state.unavailable_reason`, { reason: t(`${prefix}.reason.${rowStatus.reason}`, { defaultValue: rowStatus.reason ?? "" }) });
    } else if (rowStatus) {
        detail = t(`${prefix}.state.${rowStatus.state}`, { defaultValue: rowStatus.state });
    }
    const usedKey = sides.length === 2 ? "used_both" : sides.length === 1 ? `used_${sides[0]}` : "unused";
    const desc = [t(`${prefix}.row.${usedKey}`), detail].filter(Boolean).join(" ・ ");

    return <MultiDropdownMenuContainer setting_id={`speech_language_model_${language}`} label={language} desc={desc} dropdown_settings={dropdowns} />;
};

const SpeechDevice_Box = () => {
    const { t } = useI18n();
    const { currentSelectableSpeechDeviceList, currentSelectedSpeechDevice, setSelectedSpeechDevice } = useTranscription();
    const list = Object.fromEntries(
        currentSelectableSpeechDeviceList.data.map(id => [id, t(`config_page.transcription.speech.device.${id}`, { defaultValue: id })])
    );

    return (
        <DropdownMenuContainer
            dropdown_id="speech_device"
            label={t("config_page.transcription.speech.device.label")}
            selected_id={currentSelectedSpeechDevice.data}
            list={list}
            selectFunction={({ selected_id }) => setSelectedSpeechDevice(selected_id)}
            state={currentSelectedSpeechDevice.state}
        />
    );
};

// Fallback for a backend that does not send per-model states: one line for the whole server
const SpeechServerState_Box = () => {
    const { t } = useI18n();
    const { currentSpeechServerState, currentSpeechLanguageModels } = useTranscription();
    const { state, reason } = currentSpeechServerState.data;

    if (state === "stopped" && Object.keys(currentSpeechLanguageModels.data).length === 0) return null;

    return (
        <LabelOnlyContainer
            setting_id="speech_server_state"
            label={`${t("config_page.transcription.speech.state.label")}: ${t(`config_page.transcription.speech.state.${state}`, { defaultValue: state })}`}
            desc={state === "unavailable" && reason ? t(`config_page.transcription.speech.reason.${reason}`, { defaultValue: reason }) : undefined}
        />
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
