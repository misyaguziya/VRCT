import {
    offlineModelChoices, offlineModelName, offlineSelectActions, offlineSelectedId,
} from "../../logics/configs/config_page_setter/offlineTranslation.js";

// The desktop owns downloads. VR can pick installed weights from GGUF models.
export function offlineModelPicker(translation) {
    const llamaWeights = translation.currentLlamaWeightTypeStatus.data ?? [];
    const selectedLlama = translation.currentSelectedLlamaModel.data;
    const selected_id = offlineSelectedId(selectedLlama);
    const installed = offlineModelChoices(llamaWeights)
        .filter(choice => choice.status === "installed");
    const capacities = new Map(llamaWeights.map(weight => [weight.id, weight.capacity]));
    const pending = [translation.currentSelectedLlamaModel, translation.currentLlamaWeightTypeStatus]
        .some(setting => setting.state === "pending");

    return {
        selected_id,
        value: offlineModelName(selected_id),
        pending,
        options: installed.map(({ id }) => {
            const name = offlineModelName(id);
            const capacity = capacities.get(id);
            return { id, label: capacity ? `${name} (${capacity})` : name };
        }),
        select(id) {
            if (pending) return;
            for (const action of offlineSelectActions(id, installed, { selectedLlama })) {
                if (action.type === "set_llama") translation.setSelectedLlamaModel(action.id);
            }
        },
    };
}
