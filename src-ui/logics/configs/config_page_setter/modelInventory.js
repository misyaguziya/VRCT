// 1024-based like the existing model lists (Whisper base = 141MB), so both screens show the same number
export const formatModelSize = (bytes, locale) => {
    const gb = bytes >= 1024 ** 3;
    return new Intl.NumberFormat(locale, { style: "unit", unit: gb ? "gigabyte" : "megabyte",
        maximumFractionDigits: gb ? 2 : 1 }).format(bytes / (gb ? 1024 ** 3 : 1024 ** 2));
};

export const formatModelLanguages = (languages, t) => languages.length <= 5
    ? languages.join(", ")
    : t("config_page.models.multilingual", { count: languages.length });

export const reconcileWeights = (weights, rows) => {
    const previous = new Map(weights.map(weight => [weight.id, weight]));
    return rows.map(row => {
        const weight = previous.get(row.id) ?? { id: row.id };
        return {
            ...weight,
            is_downloaded: row.installed,
            is_pending: row.downloading,
            progress: row.downloading ? weight.progress ?? null : null,
            awaiting_idle: row.downloading && Boolean(weight.awaiting_idle),
        };
    });
};

// Rows carry family: whisper / speech (speech.cpp) / llama (llama.cpp) / m2m100 and nllb (CTranslate2). Unknown families are ignored.
export const splitModelRows = rows => ({
    llama: rows.filter(row => row.family === "llama"),
    whisper: rows.filter(row => row.family === "whisper"),
    speech: rows.filter(row => row.family === "speech"),
    ctranslate2: rows.filter(row => row.family === "m2m100" || row.family === "nllb"),
});

export const getInstalledModelBytes = rows =>
    rows.reduce((total, row) => total + (row.bytes ?? 0), 0);

export const getModelStatus = (weight, status, selectedId) => {
    if (weight.is_pending || weight.progress != null) return "downloading";
    if (weight.is_downloaded) return weight.id === selectedId || status?.in_use ? "in_use" : "downloaded";
    return status?.partial ? "partially_downloaded" : "not_downloaded";
};
