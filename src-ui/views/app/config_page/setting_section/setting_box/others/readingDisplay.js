// Pure decisions for the reading display settings, kept outside the component so
// node:test can exercise them without a renderer.
export const CANCEL_ENDPOINT = "/run/cancel_sudachi_dictionary";

const DOWNLOADING_PHASES = ["downloading", "verifying"];
const NOTICE_PHASES = ["failed", "offline", "missing"];
const FAILURE_REASONS = ["disk_space", "write", "network"];

// Mirrors the toggle_enable_disable hook: enabling a reading option asks the
// backend to install the dictionary when it is not ready yet.
export const readingToggleEndpoint = (option, checked) =>
    `/set/${checked ? "disable" : "enable"}/convert_message_to_${option}`;

export const readingDisplay = (dictionary, selected) => {
    const { phase, percent, reason, romaji, hiragana } = dictionary ?? {};
    const downloading = DOWNLOADING_PHASES.includes(phase);

    return {
        notice: NOTICE_PHASES.includes(phase),
        error: phase === "failed" && FAILURE_REASONS.includes(reason) ? reason : phase,
        target: romaji && hiragana ? "both" : hiragana ? "hiragana" : "romaji",
        progress: percent,
        cancelEndpoint: downloading ? CANCEL_ENDPOINT : null,
        options: {
            romaji: { checked: Boolean(selected.romaji), downloading: downloading && Boolean(romaji) },
            hiragana: { checked: Boolean(selected.hiragana), downloading: downloading && Boolean(hiragana) },
        },
    };
};
