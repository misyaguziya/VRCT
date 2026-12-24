import { getDefaultStore } from "jotai";
import { dynamicStoreRegistry, store } from "@store";
import { encode } from "js-base64";
import { invoke } from "@tauri-apps/api/core";
import { emit } from "@tauri-apps/api/event";
import { isLanguageMutation, beginLanguageMutation, createLanguageRequestId, getLanguageSnapshot,
    failLanguageMutationBeforeSend, failLanguageRead, languageMutationWriteUnconfirmed } from "../main/languageMutations";
import { inOrder } from "./inOrder";

const write = (endpoint, value) => inOrder(() => {
    if (store.is_backend_in_app) return invoke("backend_request", { request: { endpoint, data: value } });

    const send_object = { endpoint };
    if (value !== undefined) send_object.data = encode(JSON.stringify(value));
    return store.backend_subprocess.write(JSON.stringify(send_object) + "\n");
});

export const useStdoutToPython = () => {
    const send = async (path, value, languageRequest) => {
        const is_language_write = isLanguageMutation(path);
        const request = is_language_write ? { ...languageRequest, endpoint: path,
            requestId: languageRequest?.requestId ?? createLanguageRequestId(),
            source: languageRequest?.source ?? (store.is_vr_panel ? "vr" : "pc"),
            expectedSnapshot: languageRequest?.expectedSnapshot ?? getLanguageSnapshot() } : undefined;
        // VRパネルはsidecarを持たないため、メインウィンドウに送信を頼む (VrPanelSyncController)
        if (store.is_vr_panel) {
            await emit("vr-panel-stdout", { path, value, languageRequest: request });
            return;
        }

        if (is_language_write && !beginLanguageMutation(request)) return false;

        // send to python
        const backend_subprocess = store.backend_subprocess;
        if (store.is_backend_in_app || backend_subprocess) {
            return await write(path, value).then(() => {
                return true;
            }).catch((err) => {
                console.log(err);
                if (is_language_write) languageMutationWriteUnconfirmed(request.requestId);
                else failLanguageRead(path);
                return false;
            });
        } else {
            console.error("Backend subprocess is not found.", backend_subprocess);
            if (is_language_write) failLanguageMutationBeforeSend(request.requestId);
            else failLanguageRead(path);
            return false;
        }
    };
    const asyncStdoutToPython = async (path, value, languageRequest) => {
        if (path !== "/set/data/speaker_source") return send(path, value, languageRequest);

        // PC writes and relayed VR writes reserve the same atom before touching the sidecar.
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
