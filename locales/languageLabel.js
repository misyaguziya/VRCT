import languageTags from "../native/data/language_names.json" with { type: "json" };

const displayNames = new Map();

// Settings, IPC and the A–Z index use the canonical English key in every UI language.
export function languageLabel(name, locale, showKey = false) {
    if (!Object.hasOwn(languageTags, name) || !locale || locale.split("-")[0] === "en") return name;
    if (!displayNames.has(locale)) {
        displayNames.set(locale, new Intl.DisplayNames(locale, { type: "language", fallback: "none" }));
    }
    const label = displayNames.get(locale).of(languageTags[name]);
    if (!label || label === name) return name;
    return showKey ? `${name} · ${label}` : label;
}
