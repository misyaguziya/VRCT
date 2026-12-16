import { useMemo } from "react";
import { atom, useAtomValue } from "jotai";
import { dynamicStoreRegistry } from "@store";
import { selectedTranslationModel } from "./translationEngineLabel";

export function useSelectedTranslationModel(engineId) {
    const modelAtom = useMemo(() => atom(get => selectedTranslationModel(
        engineId, name => get(dynamicStoreRegistry[`Atom_${name}`]).data
    )), [engineId]);
    return useAtomValue(modelAtom);
}
