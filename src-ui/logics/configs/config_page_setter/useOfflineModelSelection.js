import { atom, useAtom } from "jotai";
import { useEffect } from "react";
import { useTranslation } from "@logics_configs";
import { offlineModelChoices, offlineSelectActions, resolvePendingLlama } from "./offlineTranslation";

// llama.cpp model chosen before its download; outside the component so it survives a tab switch
const pendingLlamaAtom = atom(null);
// the last llama.cpp model whose download was started here, to show its error after the pending choice is dropped
const failedLlamaAtom = atom(null);

// Choosing the offline model: in the Translation tab, and in the Models tab for a license it was sent to.
export const useOfflineModelSelection = openConsent => {
    const {
        currentLlamaWeightTypeStatus, currentSelectedLlamaModel, setSelectedLlamaModel,
        pendingLlamaWeightTypeStatus, downloadLlamaWeightTypeStatus, currentPlamoLicenseAccepted,
    } = useTranslation();
    const [pending, setPending] = useAtom(pendingLlamaAtom);
    const [failed, setFailed] = useAtom(failedLlamaAtom);
    const llamaWeights = currentLlamaWeightTypeStatus.data;

    // Select a model chosen before its download once it has arrived.
    useEffect(() => {
        if (!pending) return;
        const resolved = resolvePendingLlama(pending, llamaWeights);
        if (resolved.select) setSelectedLlamaModel(resolved.select);
        if (resolved.pending !== pending) setPending(resolved.pending);
    }, [pending, llamaWeights]);

    const select = id => {
        const actions = offlineSelectActions(id, offlineModelChoices(llamaWeights), {
            selectedLlama: currentSelectedLlamaModel.data ?? "", plamoAccepted: currentPlamoLicenseAccepted.data,
        });
        for (const action of actions) {
            if (action.type === "open_consent") openConsent?.(action.id);
            if (action.type === "clear_pending") setPending(null);
            if (action.type === "pending_llama") setPending(action.id);
            if (action.type === "set_llama") setSelectedLlamaModel(action.id);
            if (action.type === "download_llama") {
                setFailed(action.id);
                pendingLlamaWeightTypeStatus(action.id);
                downloadLlamaWeightTypeStatus(action.id);
            }
        }
    };
    return { pending, failed, select };
};
