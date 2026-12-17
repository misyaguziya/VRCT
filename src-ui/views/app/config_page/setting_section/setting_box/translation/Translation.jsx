import { useEffect, useRef, useState } from "react";
import { atom, useAtom } from "jotai";
import { useI18n } from "@useI18n";
import { store, useStore_SelectedConfigTabId } from "@store";

import {
    useTranslation,
    useModels,
    useRefreshModelListOnOpen,

    useSaveButtonLogic,
} from "@logics_configs";
import { formatModelSize } from "@logics_configs/config_page_setter/modelInventory";
import { openTranslationPromptFromSearchAtom } from "@logics_configs/config_page_setter/_aux/useConfigSearch";
import {
    PLAMO_LICENSE_URL, isPlamoModel, offlineModelChoices, offlineModelDetail, offlineModelName, offlineSelectActions,
    offlineSelectedId, resolvePendingLlama,
} from "@logics_configs/config_page_setter/offlineTranslation";
import modelSelectorStyles from "../_components/model_selector/ModelSelector.module.scss";
import { TranslationPromptPanel } from "./TranslationPromptPanel";

import styles from "./Translation.module.scss";

import {
    ModelSelectorContainer,
    AuthKeyContainer,
    EntryWithSaveButtonContainer,
    DropdownMenuContainer,
    ConnectionCheckButtonContainer,
    LabelOnlyContainer,
    TemplatesContainerWrapper,
} from "../_templates/Templates";

import {
    RadioButton,
    SectionLabelComponent,
    LabelComponent,
} from "../_components";

import { ComputeDevice } from "../_components/compute_device/ComputeDevice";

import {
    deepl_auth_key_url,
    plamo_auth_key_url,
    gemini_auth_key_url,
    openai_auth_key_url,
    groq_auth_key_url,
    openrouter_auth_key_url,
} from "@ui_configs";

import { useLLMConnection } from "@logics_common";

export const Translation = () => {
    return (
        <div className={styles.container}>
            <AITranslation_Container />
            <TranslationServices_Container />
        </div>
    );
};

const AITranslation_Container = () => {
    const { t } = useI18n();
    return (
        <div>
            <SectionLabelComponent label={t("config_page.translation.section_label_ai_translation")} />
            <OfflineModel_Box />
            <TranslationComputeDevice_Box />
        </div>
    );
};

// One card per service; only the selected service's connection settings are shown, like the transcription API engines.
const services = [
    { id: "DeepL", tag: "api", key: "DeepL", Panel: () => <DeepLAuthKey_Box /> },
    { id: "Plamo", tag: "api", key: "Plamo", promptEngine: "Plamo_API", Panel: () => <><PlamoAuthKey_Box /><PlamoModelContainer /></> },
    { id: "Gemini", tag: "api", key: "Gemini", promptEngine: "Gemini_API", Panel: () => <><GeminiAuthKey_Box /><GeminiModelContainer /></> },
    { id: "OpenAI", tag: "api", key: "OpenAI", promptEngine: "OpenAI_API", Panel: () => <><OpenAIAuthKey_Box /><OpenAIModelContainer /></> },
    { id: "Groq", tag: "api", key: "Groq", promptEngine: "Groq_API", Panel: () => <><GroqAuthKey_Box /><GroqModelContainer /></> },
    { id: "OpenRouter", tag: "api", key: "OpenRouter", promptEngine: "OpenRouter_API", Panel: () => <><OpenRouterAuthKey_Box /><OpenRouterModelContainer /></> },
    { id: "LMStudio", tag: "local", connection: "LMStudio", promptEngine: "LMStudio",
        Panel: () => <><LMStudioConnectionCheck_Box /><LMStudioURL_Box /><LMStudioModelContainer /></> },
    { id: "Ollama", tag: "local", connection: "Ollama", promptEngine: "Ollama", Panel: () => <><OllamaConnectionCheck_Box /><OllamaModelContainer /></> },
    // No tag: the endpoint may be this PC or a remote server.
    { id: "OpenAICompatible", key: "OpenAICompatible", promptEngine: "OpenAI_Compatible",
        Panel: () => <><OpenAICompatibleURL_Box /><OpenAICompatibleAuthKey_Box /><OpenAICompatibleModelContainer /></> },
];

const TranslationServices_Container = () => {
    const { t } = useI18n();
    const translation = useTranslation();
    const llm = useLLMConnection();
    const ready = service => service.key
        ? Boolean(translation[`current${service.key}AuthKey`].data)
        : Boolean(llm[`currentIs${service.connection}Connected`].data);
    const serviceStatus = service => {
        if (!ready(service)) return service.key ? "needs_key" : "needs_connection";
        if (service.id === "Plamo" && !translation.currentSelectedPlamoModel.data) return "needs_model";
        return service.key ? "ready" : "connected";
    };
    const [selected, setSelected] = useState(() => (services.find(ready) ?? services[0]).id);
    const active = services.find(service => service.id === selected);
    const [openPromptFromSearch, setOpenPromptFromSearch] = useAtom(openTranslationPromptFromSearchAtom);
    const promptPanel = useRef(null);
    const plamoUsesDedicatedTranslation = ["plamo-3.0-translate", "plamo-3.0-translate-trial"]
        .includes(translation.currentSelectedPlamoModel.data);
    const promptFor = service => service.id === "Plamo" && plamoUsesDedicatedTranslation
        ? null : translation.currentTranslationPromptSettings.data?.[service.promptEngine];
    const prompt = promptFor(active);
    const searchService = openPromptFromSearch
        ? (prompt ? active : services.find(service => ready(service) && promptFor(service)) ?? services.find(promptFor))
        : null;
    const tr = name => t(`config_page.translation.translation_services.${name}`);
    const label = tr("label");
    const name = id => tr(`services.${id}`);

    useEffect(() => {
        if (!searchService) return;
        if (searchService.id !== selected) {
            setSelected(searchService.id);
            return;
        }
        const panel = promptPanel.current;
        panel.open = true;
        const frame = requestAnimationFrame(() => {
            panel.querySelector("summary").focus({ preventScroll: true });
            const container = store.setting_box_scroll_container.current;
            container.scrollTop += panel.getBoundingClientRect().top - container.getBoundingClientRect().top;
            setOpenPromptFromSearch(false);
        });
        return () => cancelAnimationFrame(frame);
    }, [searchService, selected, setOpenPromptFromSearch]);

    return (
        <div className={styles.services} data-setting-id="translation_services" data-setting-label={label}>
            <SectionLabelComponent label={label} />
            <p className={styles.desc}>{tr("desc")}</p>
            <RadioButton cards name="translation_services" label={label}
                checked_variable={{ data: selected, state: "ok" }} selectFunction={setSelected}
                options={services.map(service => ({
                    id: service.id, label: t("config_page.translation.translation_services.open_settings", { service: name(service.id) }), tag: service.tag && tr(`tags.${service.tag}`),
                    desc: tr(`status.${serviceStatus(service)}`),
                }))} />
            <div className={styles.connection}>
                <SectionLabelComponent label={t("config_page.translation.translation_services.connection", { service: name(active.id) })} />
                <active.Panel />
                {prompt && (
                    <TranslationPromptPanel
                        key={active.id}
                        panelRef={promptPanel}
                        engine={active.promptEngine}
                        settings={prompt}
                        isSaving={translation.currentTranslationPromptSettings.state === "pending"}
                        save={translation.setTranslationPromptSettings}
                        restoreAfterSendError={() => translation.updateTranslationPromptSettings(previous => previous.data, { set_state: "error" })}
                    />
                )}
            </div>
        </div>
    );
};

// llama.cpp model chosen before its download; outside the component so it survives a tab switch
const pendingLlamaAtom = atom(null);
// the last llama.cpp model whose download was started here, to show its error after the pending choice is dropped
const failedLlamaAtom = atom(null);

// One menu for offline translation (proposal A): llama.cpp models first, then the installed CTranslate2 models.
const OfflineModel_Box = () => {
    const { t, i18n } = useI18n();
    const {
        currentLlamaWeightTypeStatus, currentSelectedLlamaModel, setSelectedLlamaModel, currentLlamaServerState,
        pendingLlamaWeightTypeStatus, downloadLlamaWeightTypeStatus,
        currentCTranslate2WeightTypeStatus, currentSelectedCTranslate2WeightType, setSelectedCTranslate2WeightType,
    } = useTranslation();
    const { catalog } = useModels();
    const { updateSelectedConfigTabId } = useStore_SelectedConfigTabId();
    const [pending, setPending] = useAtom(pendingLlamaAtom);
    const [failed, setFailed] = useAtom(failedLlamaAtom);
    useRefreshModelListOnOpen();
    const prefix = "config_page.translation.offline_model";

    const llamaWeights = currentLlamaWeightTypeStatus.data;
    const selectedLlama = currentSelectedLlamaModel.data ?? "";
    const selectedCt2 = currentSelectedCTranslate2WeightType.data ?? "";
    const choices = offlineModelChoices(llamaWeights, currentCTranslate2WeightTypeStatus.data, selectedCt2);

    // Select a model chosen before its download once it has arrived.
    useEffect(() => {
        if (!pending) return;
        const resolved = resolvePendingLlama(pending, llamaWeights);
        if (resolved.select) setSelectedLlamaModel(resolved.select);
        if (resolved.pending !== pending) setPending(resolved.pending);
    }, [pending, llamaWeights]);

    const size = id => {
        const bytes = catalog.find(model => model.id === id)?.size;
        return bytes ? formatModelSize(bytes, i18n.language) : (llamaWeights.find(w => w.id === id)?.capacity ?? "");
    };
    const label = ({ id, kind, group, status }) => {
        const name = offlineModelName(id);
        const base = `${name} ・ ${t(`${prefix}.groups.${group}`)}`;
        if (status === "installed" || kind === "ct2") return base;
        return t(`${prefix}.${status === "downloading" ? "option_downloading" : "option_not_installed"}`, { label: base, size: size(id) });
    };
    const list = Object.fromEntries(choices.map(choice => [choice.id, label(choice)]));

    const selectFunction = ({ selected_id }) => {
        for (const action of offlineSelectActions(selected_id, choices, { selectedLlama, selectedCt2 })) {
            if (action.type === "clear_pending") setPending(null);
            if (action.type === "pending_llama") setPending(action.id);
            if (action.type === "set_llama") setSelectedLlamaModel(action.id);
            if (action.type === "set_ct2") setSelectedCTranslate2WeightType(action.id);
            if (action.type === "download_llama") {
                setFailed(action.id);
                pendingLlamaWeightTypeStatus(action.id);
                downloadLlamaWeightTypeStatus(action.id);
            }
        }
    };

    const detail = offlineModelDetail({ selectedLlama, pendingLlama: pending, failedLlama: failed, llamaWeights,
        serverState: currentLlamaServerState.data });
    const desc = [t(`${prefix}.desc`), detail && t(detail.key, detail.values)].filter(Boolean).join(" ・ ");
    const shown = offlineSelectedId(selectedLlama, selectedCt2, pending);
    const hasModels = choices.some(choice => choice.status === "installed");

    return (
        <>
            <DropdownMenuContainer
                dropdown_id="offline_translation_model"
                label={t(`${prefix}.label`)}
                desc={desc}
                placeholder={t("config_page.models.select_model")}
                selected_id={list[shown] ? shown : ""}
                list={list}
                selectFunction={selectFunction}
                state={currentSelectedLlamaModel.state === "pending" ? "pending" : currentSelectedCTranslate2WeightType.state}
                remove_border_bottom={isPlamoModel(shown)}
            />
            {isPlamoModel(shown) && (
                <LabelOnlyContainer
                    setting_id="built_with_plamo"
                    label="Built with PLaMo"
                    desc={t(`${prefix}.plamo_desc`)}
                    webpage_url={PLAMO_LICENSE_URL}
                    open_webpage_label="PLaMo Community License"
                />
            )}
            <TemplatesContainerWrapper setting_id="offline_translation_manage_models" label={t(`${prefix}.manage_models.label`)}>
                <LabelComponent label={t(`${prefix}.manage_models.label`)} desc={t(`${prefix}.manage_models.desc`)} />
                <div className={modelSelectorStyles.controls}>
                    <button type="button" className={hasModels ? modelSelectorStyles.link : modelSelectorStyles.primary}
                        onClick={() => updateSelectedConfigTabId("models")}>
                        {t(hasModels ? "config_page.models.download_other" : "config_page.models.download_in_models")}
                    </button>
                </div>
            </TemplatesContainerWrapper>
        </>
    );
};

const TranslationComputeDevice_Box = () => {
    const { t } = useI18n();
    const {
        currentSelectableTranslationComputeDeviceList,
        currentSelectedTranslationComputeDevice,
        setSelectedTranslationComputeDevice,
        currentSelectedTranslationComputeType,
        setSelectedTranslationComputeType,
    } = useTranslation();

    return (
        <ComputeDevice
            label={t("config_page.translation.translation_compute_device.label")}
            dropdownIdPrefix="translation"
            currentDeviceList={currentSelectableTranslationComputeDeviceList}
            currentSelectedDevice={currentSelectedTranslationComputeDevice}
            setSelectedDevice={setSelectedTranslationComputeDevice}
            currentSelectedComputeType={currentSelectedTranslationComputeType}
            setSelectedComputeType={setSelectedTranslationComputeType}
        />
    );
};

const DeepLAuthKey_Box = () => {
    const { t } = useI18n();
    const { currentDeepLAuthKey, setDeepLAuthKey, deleteDeepLAuthKey } = useTranslation();

    const { variable, onChangeFunction, saveFunction } = useSaveButtonLogic({
        variable: currentDeepLAuthKey.data,
        state: currentDeepLAuthKey.state,
        setFunction: setDeepLAuthKey,
        deleteFunction: deleteDeepLAuthKey,
    });

    return (
        <>
            <AuthKeyContainer
                label={t("config_page.translation.deepl_auth_key.label")}
                desc={t("config_page.translation.deepl_auth_key.desc")}
                webpage_url={deepl_auth_key_url}
                variable={variable}
                state={currentDeepLAuthKey.state}
                onChangeFunction={onChangeFunction}
                saveFunction={saveFunction}
            />
        </>
    );
};

const PlamoAuthKey_Box = () => {
    const { t } = useI18n();
    const { currentPlamoAuthKey, setPlamoAuthKey, deletePlamoAuthKey } = useTranslation();

    const { variable, onChangeFunction, saveFunction } = useSaveButtonLogic({
        variable: currentPlamoAuthKey.data,
        state: currentPlamoAuthKey.state,
        setFunction: setPlamoAuthKey,
        deleteFunction: deletePlamoAuthKey,
    });

    return (
        <>
            <AuthKeyContainer
                label={t("config_page.translation.plamo_auth_key.label")}
                webpage_url={plamo_auth_key_url}
                variable={variable}
                state={currentPlamoAuthKey.state}
                onChangeFunction={onChangeFunction}
                saveFunction={saveFunction}
                remove_border_bottom={true}
            />
        </>
    );
};
const PlamoModelContainer = () => {
    const { t } = useI18n();
    const {
        currentSelectablePlamoModelList,

        currentSelectedPlamoModel,
        setSelectedPlamoModel,

        currentPlamoAuthKey,
    } = useTranslation();


    const label = t("config_page.translation.select_plamo_model.label");
    const selected = currentSelectedPlamoModel.data;


    return (
        <DropdownMenuContainer
            dropdown_id="select_plamo_model"
            label={label}
            selected_id={selected}
            placeholder={selected || (currentPlamoAuthKey.data ? label : t("config_page.common.correct_auth_key_required"))}
            list={currentSelectablePlamoModelList.data}
            selectFunction={({ selected_id }) => setSelectedPlamoModel(selected_id)}
            state={currentSelectedPlamoModel.state}
            is_disabled={!currentPlamoAuthKey.data}
        />
    );
};



const GeminiAuthKey_Box = () => {
    const { t } = useI18n();
    const { currentGeminiAuthKey, setGeminiAuthKey, deleteGeminiAuthKey } = useTranslation();

    const { variable, onChangeFunction, saveFunction } = useSaveButtonLogic({
        variable: currentGeminiAuthKey.data,
        state: currentGeminiAuthKey.state,
        setFunction: setGeminiAuthKey,
        deleteFunction: deleteGeminiAuthKey,
    });

    return (
        <>
            <AuthKeyContainer
                label={t("config_page.translation.gemini_auth_key.label")}
                // desc="Gemini Auth Desc"
                webpage_url={gemini_auth_key_url}
                variable={variable}
                state={currentGeminiAuthKey.state}
                onChangeFunction={onChangeFunction}
                saveFunction={saveFunction}
                remove_border_bottom={true}
            />
        </>
    );
};
const GeminiModelContainer = () => {
    const { t } = useI18n();
    const {
        currentSelectableGeminiModelList,

        currentSelectedGeminiModel,
        setSelectedGeminiModel,

        currentGeminiAuthKey,
    } = useTranslation();


    const selectFunction = (selected_data) => {
        setSelectedGeminiModel(selected_data.selected_id);
    };

    let selected_label = (!currentGeminiAuthKey.data && !currentSelectedGeminiModel.data)
        ? t("config_page.common.correct_auth_key_required")
        : currentSelectedGeminiModel.data;

    return (
        <DropdownMenuContainer
            dropdown_id="select_gemini_model"
            label={t("config_page.translation.select_gemini_model.label")}
            selected_id={selected_label}
            list={currentSelectableGeminiModelList.data}
            selectFunction={selectFunction}
            state={currentSelectedGeminiModel.state}
            is_disabled={!currentGeminiAuthKey.data}
        />
    );
};


const OpenAIAuthKey_Box = () => {
    const { t } = useI18n();
    const { currentOpenAIAuthKey, setOpenAIAuthKey, deleteOpenAIAuthKey } = useTranslation();

    const { variable, onChangeFunction, saveFunction } = useSaveButtonLogic({
        variable: currentOpenAIAuthKey.data,
        state: currentOpenAIAuthKey.state,
        setFunction: setOpenAIAuthKey,
        deleteFunction: deleteOpenAIAuthKey,
    });

    return (
        <>
            <AuthKeyContainer
                label={t("config_page.translation.openai_auth_key.label")}
                // desc="OpenAI Auth Desc"
                webpage_url={openai_auth_key_url}
                variable={variable}
                state={currentOpenAIAuthKey.state}
                onChangeFunction={onChangeFunction}
                saveFunction={saveFunction}
                remove_border_bottom={true}
            />
        </>
    );
};
const OpenAIModelContainer = () => {
    const { t } = useI18n();
    const {
        currentSelectableOpenAIModelList,

        currentSelectedOpenAIModel,
        setSelectedOpenAIModel,

        currentOpenAIAuthKey,
    } = useTranslation();


    const selectFunction = (selected_data) => {
        setSelectedOpenAIModel(selected_data.selected_id);
    };

    let selected_label = (!currentOpenAIAuthKey.data && !currentSelectedOpenAIModel.data)
        ? t("config_page.common.correct_auth_key_required")
        : currentSelectedOpenAIModel.data;

    return (
        <DropdownMenuContainer
            dropdown_id="select_openai_model"
            label={t("config_page.translation.select_openai_model.label")}
            selected_id={selected_label}
            list={currentSelectableOpenAIModelList.data}
            selectFunction={selectFunction}
            state={currentSelectedOpenAIModel.state}
            is_disabled={!currentOpenAIAuthKey.data}
        />
    );
};


const GroqAuthKey_Box = () => {
    const { t } = useI18n();
    const { currentGroqAuthKey, setGroqAuthKey, deleteGroqAuthKey } = useTranslation();

    const { variable, onChangeFunction, saveFunction } = useSaveButtonLogic({
        variable: currentGroqAuthKey.data,
        state: currentGroqAuthKey.state,
        setFunction: setGroqAuthKey,
        deleteFunction: deleteGroqAuthKey,
    });

    return (
        <>
            <AuthKeyContainer
                label={t("config_page.translation.groq_auth_key.label")}
                // desc="Groq Auth Desc"
                webpage_url={groq_auth_key_url}
                variable={variable}
                state={currentGroqAuthKey.state}
                onChangeFunction={onChangeFunction}
                saveFunction={saveFunction}
                remove_border_bottom={true}
            />
        </>
    );
};
const GroqModelContainer = () => {
    const { t } = useI18n();
    const {
        currentSelectableGroqModelList,

        currentSelectedGroqModel,
        setSelectedGroqModel,

        currentGroqAuthKey,
    } = useTranslation();


    const selectFunction = (selected_data) => {
        setSelectedGroqModel(selected_data.selected_id);
    };

    let selected_label = (!currentGroqAuthKey.data && !currentSelectedGroqModel.data)
        ? t("config_page.common.correct_auth_key_required")
        : currentSelectedGroqModel.data;

    return (
        <DropdownMenuContainer
            dropdown_id="select_groq_model"
            label={t("config_page.translation.select_groq_model.label")}
            selected_id={selected_label}
            list={currentSelectableGroqModelList.data}
            selectFunction={selectFunction}
            state={currentSelectedGroqModel.state}
            is_disabled={!currentGroqAuthKey.data}
        />
    );
};


const OpenRouterAuthKey_Box = () => {
    const { t } = useI18n();
    const { currentOpenRouterAuthKey, setOpenRouterAuthKey, deleteOpenRouterAuthKey } = useTranslation();

    const { variable, onChangeFunction, saveFunction } = useSaveButtonLogic({
        variable: currentOpenRouterAuthKey.data,
        state: currentOpenRouterAuthKey.state,
        setFunction: setOpenRouterAuthKey,
        deleteFunction: deleteOpenRouterAuthKey,
    });

    return (
        <>
            <AuthKeyContainer
                label={t("config_page.translation.openrouter_auth_key.label")}
                // desc="OpenRouter Auth Desc"
                webpage_url={openrouter_auth_key_url}
                variable={variable}
                state={currentOpenRouterAuthKey.state}
                onChangeFunction={onChangeFunction}
                saveFunction={saveFunction}
                remove_border_bottom={true}
            />
        </>
    );
};
const OpenRouterModelContainer = () => {
    const { t } = useI18n();
    const {
        currentSelectableOpenRouterModelList,

        currentSelectedOpenRouterModel,
        setSelectedOpenRouterModel,

        currentOpenRouterAuthKey,
    } = useTranslation();


    const selectFunction = (selected_data) => {
        setSelectedOpenRouterModel(selected_data.selected_id);
    };

    let selected_label = (!currentOpenRouterAuthKey.data && !currentSelectedOpenRouterModel.data)
        ? t("config_page.common.correct_auth_key_required")
        : currentSelectedOpenRouterModel.data;

    return (
        <DropdownMenuContainer
            dropdown_id="select_openrouter_model"
            label={t("config_page.translation.select_openrouter_model.label")}
            selected_id={selected_label}
            list={currentSelectableOpenRouterModelList.data}
            selectFunction={selectFunction}
            state={currentSelectedOpenRouterModel.state}
            is_disabled={!currentOpenRouterAuthKey.data}
        />
    );
};

const LMStudioConnectionCheck_Box = () => {
    const { t } = useI18n();
    const { currentIsLMStudioConnected, checkConnection_LMStudio } = useLLMConnection();

    return (
        <>
            <ConnectionCheckButtonContainer
                label={t("config_page.translation.lmstudio_connection_check.label")}
                variable={currentIsLMStudioConnected.data}
                state={currentIsLMStudioConnected.state}
                checkFunction={checkConnection_LMStudio}
                remove_border_bottom={true}
                // width="10rem"
            />
        </>
    );
};
const LMStudioURL_Box = () => {
    const { t } = useI18n();
    const { currentLMStudioURL, setLMStudioURL, deleteLMStudioURL } = useTranslation();

    const { variable, onChangeFunction, saveFunction } = useSaveButtonLogic({
        variable: currentLMStudioURL.data,
        state: currentLMStudioURL.state,
        setFunction: setLMStudioURL,
        deleteFunction: deleteLMStudioURL,
    });

    return (
        <>
            <EntryWithSaveButtonContainer
                label="LM Studio URL"
                // label={t("config_page.translation.lmstudio_url.label")}
                // desc={t("config_page.translation.lmstudio_url.desc")}
                variable={variable}
                saveFunction={saveFunction}
                onChangeFunction={onChangeFunction}
                state={currentLMStudioURL.state}
                remove_border_bottom={true}
                // width="10rem"
            />
        </>
    );
};
const LMStudioModelContainer = () => {
    const { t } = useI18n();
    const {
        currentSelectableLMStudioModelList,

        currentSelectedLMStudioModel,
        setSelectedLMStudioModel,
    } = useTranslation();

    const { currentIsLMStudioConnected } = useLLMConnection();

    const selectFunction = (selected_data) => {
        setSelectedLMStudioModel(selected_data.selected_id);
    };

    let selected_label = (!currentIsLMStudioConnected.data && !currentSelectedLMStudioModel.data)
        ? t("config_page.translation.select_lmstudio_model.connection_required")
        : currentSelectedLMStudioModel.data;

    return (
        <DropdownMenuContainer
            dropdown_id="select_lmstudio_model"
            label={t("config_page.translation.select_lmstudio_model.label")}
            selected_id={selected_label}
            list={currentSelectableLMStudioModelList.data}
            selectFunction={selectFunction}
            state={currentSelectedLMStudioModel.state}
            is_disabled={!currentIsLMStudioConnected.data}
        />
    );
};

const OllamaConnectionCheck_Box = () => {
    const { t } = useI18n();
    const { currentIsOllamaConnected, checkConnection_Ollama } = useLLMConnection();

    return (
        <>
            <ConnectionCheckButtonContainer
                label={t("config_page.translation.ollama_connection_check.label")}
                variable={currentIsOllamaConnected.data}
                state={currentIsOllamaConnected.state}
                checkFunction={checkConnection_Ollama}
                remove_border_bottom={true}
                // width="10rem"
            />
        </>
    );
};
const OllamaModelContainer = () => {
    const { t } = useI18n();
    const {
        currentSelectableOllamaModelList,

        currentSelectedOllamaModel,
        setSelectedOllamaModel,
    } = useTranslation();

    const { currentIsOllamaConnected } = useLLMConnection();

    const selectFunction = (selected_data) => {
        setSelectedOllamaModel(selected_data.selected_id);
    };

    let selected_label = (!currentIsOllamaConnected.data && !currentSelectedOllamaModel.data)
        ? t("config_page.translation.select_ollama_model.connection_required")
        : currentSelectedOllamaModel.data;

    return (
        <DropdownMenuContainer
            dropdown_id="select_ollama_model"
            label={t("config_page.translation.select_ollama_model.label")}
            selected_id={selected_label}
            list={currentSelectableOllamaModelList.data}
            selectFunction={selectFunction}
            state={currentSelectedOllamaModel.state}
            is_disabled={!currentIsOllamaConnected.data}
        />
    );
};

const OpenAICompatibleURL_Box = () => {
    const { t } = useI18n();
    const { currentOpenAICompatibleURL, setOpenAICompatibleURL } = useTranslation();

    const { variable, onChangeFunction, saveFunction } = useSaveButtonLogic({
        variable: currentOpenAICompatibleURL.data,
        state: currentOpenAICompatibleURL.state,
        setFunction: setOpenAICompatibleURL,
    });

    return (
        <>
            <EntryWithSaveButtonContainer
                label={t("config_page.translation.openai_compatible_url.label")}
                desc={t("config_page.translation.openai_compatible_url.desc")}
                variable={variable}
                saveFunction={saveFunction}
                onChangeFunction={onChangeFunction}
                state={currentOpenAICompatibleURL.state}
                remove_border_bottom={true}
            />
        </>
    );
};
const OpenAICompatibleAuthKey_Box = () => {
    const { t } = useI18n();
    const {
        currentOpenAICompatibleAuthKey,
        setOpenAICompatibleAuthKey,
        deleteOpenAICompatibleAuthKey,
    } = useTranslation();

    const { variable, onChangeFunction, saveFunction } = useSaveButtonLogic({
        variable: currentOpenAICompatibleAuthKey.data,
        state: currentOpenAICompatibleAuthKey.state,
        setFunction: setOpenAICompatibleAuthKey,
        deleteFunction: deleteOpenAICompatibleAuthKey,
    });

    return (
        <>
            <AuthKeyContainer
                label={t("config_page.translation.openai_compatible_auth_key.label")}
                variable={variable}
                state={currentOpenAICompatibleAuthKey.state}
                onChangeFunction={onChangeFunction}
                saveFunction={saveFunction}
                remove_border_bottom={true}
            />
        </>
    );
};
const OpenAICompatibleModelContainer = () => {
    const { t } = useI18n();
    const {
        currentSelectableOpenAICompatibleModelList,

        currentSelectedOpenAICompatibleModel,
        setSelectedOpenAICompatibleModel,

        currentOpenAICompatibleAuthKey,
    } = useTranslation();

    const selectFunction = (selected_data) => {
        setSelectedOpenAICompatibleModel(selected_data.selected_id);
    };

    const selected_label = (!currentOpenAICompatibleAuthKey.data && !currentSelectedOpenAICompatibleModel.data)
        ? t("config_page.common.correct_auth_key_required")
        : currentSelectedOpenAICompatibleModel.data;

    return (
        <DropdownMenuContainer
            dropdown_id="select_openai_compatible_model"
            label={t("config_page.translation.select_openai_compatible_model.label")}
            selected_id={selected_label}
            list={currentSelectableOpenAICompatibleModelList.data}
            selectFunction={selectFunction}
            state={currentSelectedOpenAICompatibleModel.state}
            is_disabled={!currentOpenAICompatibleAuthKey.data}
        />
    );
};
