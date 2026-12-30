import {
    needsPlamoConsent, offlineModelChoices, offlineModelName, offlineSelectActions, offlineSelectedId,
} from "../../logics/configs/config_page_setter/offlineTranslation.js";

// The desktop owns downloads and the PLaMo license. VR can pick installed weights from GGUF models.
export function offlineModelPicker(translation) {
    const llamaWeights = translation.currentLlamaWeightTypeStatus.data ?? [];
    const selectedLlama = translation.currentSelectedLlamaModel.data;
    const plamoAccepted = translation.currentPlamoLicenseAccepted.data;
    const selected_id = offlineSelectedId(selectedLlama);
    const installed = offlineModelChoices(llamaWeights)
        .filter(choice => choice.status === "installed" && !needsPlamoConsent(choice.id, plamoAccepted));
    const capacities = new Map(llamaWeights.map(weight => [weight.id, weight.capacity]));
    const pending = [translation.currentSelectedLlamaModel, translation.currentLlamaWeightTypeStatus]
        .some(setting => setting.state === "pending");

    return {
        selected_id,
        value: offlineModelName(selected_id),
        pending,
        needs_consent: needsPlamoConsent(selected_id, plamoAccepted),
        options: installed.map(({ id }) => {
            const name = offlineModelName(id);
            const capacity = capacities.get(id);
            return { id, label: capacity ? `${name} (${capacity})` : name };
        }),
        select(id) {
            if (pending) return;
            for (const action of offlineSelectActions(id, installed, { selectedLlama, plamoAccepted })) {
                if (action.type === "set_llama") translation.setSelectedLlamaModel(action.id);
            }
        },
    };
}
