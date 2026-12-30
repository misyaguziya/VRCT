import { getDefaultStore } from "jotai";
import { dynamicStoreRegistry, store } from "@store";
import { invoke } from "@tauri-apps/api/core";
import { emit } from "@tauri-apps/api/event";
import { isLanguageMutation, beginLanguageMutation, createLanguageRequestId, getLanguageSnapshot,
    failLanguageRead, languageMutationWriteUnconfirmed } from "../main/languageMutations";
import { inOrder } from "./inOrder";

export const useStdoutToPython = () => {
    const send = async (path, value, languageRequest) => {
        const is_language_write = isLanguageMutation(path);
        const request = is_language_write ? { ...languageRequest, endpoint: path,
            requestId: languageRequest?.requestId ?? createLanguageRequestId(),
            source: languageRequest?.source ?? (store.is_vr_panel ? "vr" : "pc"),
            expectedSnapshot: languageRequest?.expectedSnapshot ?? getLanguageSnapshot() } : undefined;
        // VRパネルはメインウィンドウに送信を頼む (VrPanelSyncController)
        if (store.is_vr_panel) {
            await emit("vr-panel-stdout", { path, value, languageRequest: request });
            return;
        }

        if (is_language_write && !beginLanguageMutation(request)) return false;

        try {
            await inOrder(() => invoke("backend_request", { request: { endpoint: path, data: value } }));
            return true;
        } catch (error) {
            console.log(error);
            if (is_language_write) languageMutationWriteUnconfirmed(request.requestId);
            else failLanguageRead(path);
            return false;
        }
    };
    const asyncStdoutToPython = async (path, value, languageRequest) => {
        if (path !== "/set/data/speaker_source") return send(path, value, languageRequest);

        // PC writes and relayed VR writes reserve the same atom before calling the backend.
        // Its response (or a readback after rejection) releases both panels.
        const atom = dynamicStoreRegistry.Atom_SpeakerSource;
        const jotai = getDefaultStore();
        const previous = jotai.get(atom);
        if (previous.state !== "ok") return false;
        jotai.set(atom, { ...previous, state: "pending" });
        try {
            if (await send(path, value) !== false) return true;
        } catch (error) {
            console.error(error);
        }
        jotai.set(atom, previous);
        return false;
    };
    return { asyncStdoutToPython };
};
