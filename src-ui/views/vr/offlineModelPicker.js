import {
    offlineModelChoices, offlineModelName, offlineSelectActions, offlineSelectedId,
} from "../../logics/configs/config_page_setter/offlineTranslation.js";

// The desktop owns downloads. VR can pick installed weights from either backend.
export function offlineModelPicker(translation) {
    const llamaWeights = translation.currentLlamaWeightTypeStatus.data ?? [];
    const ct2Weights = translation.currentCTranslate2WeightTypeStatus.data ?? [];
    const selectedLlama = translation.currentSelectedLlamaModel.data;
    const selectedCt2 = translation.currentSelectedCTranslate2WeightType.data;
    const selected_id = offlineSelectedId(selectedLlama, selectedCt2);
    const installed = offlineModelChoices(llamaWeights, ct2Weights, selectedCt2)
        .filter(choice => choice.status === "installed");
    const capacities = new Map([...llamaWeights, ...ct2Weights].map(weight => [weight.id, weight.capacity]));
    const pending = [translation.currentSelectedLlamaModel, translation.currentSelectedCTranslate2WeightType,
        translation.currentLlamaWeightTypeStatus, translation.currentCTranslate2WeightTypeStatus]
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
            for (const action of offlineSelectActions(id, installed, { selectedLlama, selectedCt2 })) {
                if (action.type === "set_llama") translation.setSelectedLlamaModel(action.id);
                if (action.type === "set_ct2") translation.setSelectedCTranslate2WeightType(action.id);
            }
        },
    };
}
