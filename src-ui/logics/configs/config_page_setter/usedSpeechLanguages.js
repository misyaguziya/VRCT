// Languages the user uses in one preset tab (your languages first, then targets), limited to those
// speech.cpp has a model for. Disabled slots and duplicates are dropped.
export const usedSpeechLanguages = (yourLanguages, targetLanguages, selectableModels) => {
    const names = [yourLanguages, targetLanguages].flatMap(slots =>
        Object.values(slots ?? {}).filter(slot => slot?.enable).map(slot => slot.language));
    return [...new Set(names)].filter(name => Object.hasOwn(selectableModels ?? {}, name));
};
