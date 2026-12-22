import languageCodes from "../../../../native/data/language_names.json" with { type: "json" };
import transcription from "../../../../native/data/transcription_languages.json" with { type: "json" };

const whisperLanguages = Object.keys(transcription).filter(name =>
    Object.values(transcription[name]).some(region => region.Whisper));

// Keep distinct settings entries (including scripts) even when the provider codes coincide.
export const getModelLanguages = ({ kind, weight, model }, translationTables) => {
    if (kind === "whisper") return { source: whisperLanguages };
    if (kind === "speech") return { source: model?.languages ?? [] };
    const table = model?.family === "nllb-cpp" ? translationTables.CTranslate2[model.languages]
        : (kind === "llama" ? translationTables.LlamaCpp : translationTables.CTranslate2)[weight.id];
    const source = Object.keys(table?.source ?? {});
    const target = Object.keys(table?.target ?? {});
    const same = source.length === target.length && source.every(name => Object.hasOwn(table.target, name));
    return same ? { source } : { source, target };
};

export const createModelLanguageFormatter = (locale, t) => {
    const labels = new Intl.DisplayNames([locale], { type: "language", fallback: "none" });
    const prefix = "config_page.models.languages";
    const separator = t(`${prefix}.separator`);
    const displayName = name => (languageCodes[name] && labels.of(languageCodes[name])) || name;

    const formatGroup = (names, full) => {
        if (!names.length) return "";
        const preferred = [locale, "en", "ja"].map(code => names.find(name => languageCodes[name] === code));
        const ordered = [...new Set([...preferred.filter(Boolean), ...names])];
        if (full) return ordered.map(displayName).join(separator);
        const examples = ordered.slice(0, 2).map(displayName).join(separator);
        if (ordered.length === 1) return t(`${prefix}.only`, { names: examples });
        if (ordered.length === 2) return examples;
        return t(`${prefix}.more`, { names: examples, count: ordered.length - 2 });
    };

    return ({ source, target }, full = false) => {
        const input = formatGroup(source, full);
        if (!target) return input;
        return t(`${prefix}.directions`, { input, output: formatGroup(target, full) });
    };
};
