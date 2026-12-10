import { atom, useAtom } from "jotai";
import { useEffect } from "react";
import { useIsOpenedConfigPage } from "@logics_common";
import { getStoreHook } from "@store";
import { useStdoutToPython } from "@useStdoutToPython";
import { reconcileWeights, splitModelRows } from "./modelInventory";

// These replies do not echo an ID. Serialize each kind so even a bare 423/500
// releases the right row when requests span multiple models or tab changes.
const deletePath = "/delete/data/model";
const listPath = "/get/data/model_list";
const cancelPath = "/run/cancel_weight_download";
const queues = { [deletePath]: [], [cancelPath]: [] };

const catalogAtom = atom([]);
const listAtom = atom([]);
const sourceAtom = atom({ value: "", state: "loading" });

export const useRefreshModelListOnOpen = () => {
    const { currentIsOpenedConfigPage } = useIsOpenedConfigPage();
    const { currentSelectedWhisperWeightType } = getStoreHook("SelectedWhisperWeightType")();
    const { currentSelectedCTranslate2WeightType } = getStoreHook("SelectedCTranslate2WeightType")();
    const { currentSpeechLanguageModels } = getStoreHook("SpeechLanguageModels")();
    const { currentSpeakerSpeechLanguageModels } = getStoreHook("SpeakerSpeechLanguageModels")();
    const { currentSelectedLlamaModel } = getStoreHook("SelectedLlamaModel")();
    const { asyncStdoutToPython } = useStdoutToPython();
    useEffect(() => {
        if (currentIsOpenedConfigPage.data) asyncStdoutToPython(listPath);
    }, [currentIsOpenedConfigPage.data, currentSelectedWhisperWeightType.data, currentSelectedCTranslate2WeightType.data,
        currentSpeechLanguageModels.data, currentSpeakerSpeechLanguageModels.data, currentSelectedLlamaModel.data]);
};

export const useModels = () => {
    const [catalog, receiveCatalog] = useAtom(catalogAtom);
    const [list, setList] = useAtom(listAtom);
    const [source, setSource] = useAtom(sourceAtom);
    const { asyncStdoutToPython: send } = useStdoutToPython();
    // These atoms also drive the existing weight selection/download boxes.
    const { currentWhisperWeightTypeStatus, updateWhisperWeightTypeStatus } = getStoreHook("WhisperWeightTypeStatus")();
    const { currentCTranslate2WeightTypeStatus, updateCTranslate2WeightTypeStatus } = getStoreHook("CTranslate2WeightTypeStatus")();
    const { currentSpeechWeightTypeStatus, updateSpeechWeightTypeStatus } = getStoreHook("SpeechWeightTypeStatus")();
    const { currentLlamaWeightTypeStatus, updateLlamaWeightTypeStatus } = getStoreHook("LlamaWeightTypeStatus")();
    const weights = [...currentWhisperWeightTypeStatus.data, ...currentCTranslate2WeightTypeStatus.data, ...currentSpeechWeightTypeStatus.data,
        ...currentLlamaWeightTypeStatus.data];

    const refresh = () => send(listPath);
    const receiveList = rows => {
        setList(rows);
        const { whisper, speech, llama, ctranslate2 } = splitModelRows(rows);
        updateWhisperWeightTypeStatus(old => reconcileWeights(old.data, whisper));
        updateSpeechWeightTypeStatus(old => reconcileWeights(old.data, speech));
        updateCTranslate2WeightTypeStatus(old => reconcileWeights(old.data, ctranslate2));
        updateLlamaWeightTypeStatus(old => reconcileWeights(old.data, llama));
    };
    const patchWeight = (id, patch) => {
        const apply = old => old.data.map(item => item.id === id ? { ...item, ...patch } : item);
        updateWhisperWeightTypeStatus(apply);
        updateCTranslate2WeightTypeStatus(apply);
        updateSpeechWeightTypeStatus(apply);
        updateLlamaWeightTypeStatus(apply);
    };
    const dispatchNext = async path => {
        const id = queues[path][0];
        if (id && !await send(path, id)) finishRequest(path, "error_request");
    };
    const finishRequest = (path, error = null, responseId) => {
        const id = queues[path].shift() ?? responseId;
        if (id) patchWeight(id, path === deletePath
            ? { is_deleting: false, error }
            : { awaiting_idle: !error, error });
        if (queues[path].length) dispatchNext(path);
    };
    const enqueue = (path, id) => {
        const queue = queues[path];
        if (queue.includes(id)) return;
        queue.push(id);
        patchWeight(id, path === deletePath ? { is_deleting: true, error: null } : { awaiting_idle: true, error: null });
        if (queue.length === 1) dispatchNext(path);
    };
    const cancel = id => enqueue(cancelPath, id);
    const remove = id => enqueue(deletePath, id);
    const receiveCanceled = () => {
        finishRequest(cancelPath);
        refresh();
    };
    const receiveDeleted = rows => {
        receiveList(rows);
        finishRequest(deletePath);
        refresh();
    };
    const receiveSource = value => setSource({ value, state: "ok" });
    const saveSource = async value => {
        setSource(old => ({ ...old, state: "pending" }));
        if (!await send("/set/data/hf_endpoint", value)) {
            setSource(old => ({ ...old, state: "error_request" }));
        }
    };
    const receiveError = ({ endpoint, result }) => {
        const { error_code, details } = result ?? {};
        if (endpoint === "/set/data/hf_endpoint") {
            const state = error_code === "VALIDATION_CONFIG_VALUE_INVALID" ? "source_invalid" : "error_request";
            setSource(old => ({ ...old, state }));
            return true;
        }
        if (endpoint === deletePath || endpoint === cancelPath) {
            let error = "error_request";
            if (error_code === "WEIGHT_IN_USE") error = "error_in_use";
            if (error_code === "WEIGHT_DELETE_FAILED") error = "error_delete";
            finishRequest(endpoint, error, result?.data);
            refresh();
            return true;
        }
        if (endpoint === "/run/download_whisper_weight" || endpoint === "/run/download_ctranslate2_weight" || endpoint === "/run/download_speech_weight"
            || endpoint === "/run/download_llama_weight") {
            refresh(); // A rejected start has no worker to send a terminal push.
        }
        if (endpoint === "/run/error_whisper_weight" || endpoint === "/run/error_ctranslate2_weight" || endpoint === "/run/error_speech_weight"
            || endpoint === "/run/error_llama_weight") {
            const reason = ["network", "sha256", "disk_space"].includes(details?.reason) ? details.reason : "download";
            patchWeight(details?.weight_type, { error: `error_${reason}`, progress: null, is_pending: false, awaiting_idle: true });
            refresh();
            // The existing notification also informs users on other screens.
        }
        return false;
    };

    return { catalog, list, source, weights, refresh, receiveCatalog, receiveList, receiveDeleted, receiveCanceled, cancel, remove,
        receiveSource, saveSource, receiveError, awaitingIdle: weights.some(item => item.awaiting_idle) };
};
