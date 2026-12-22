export const ui_configs = {
    brand_color_hex: "#48A495",
    mic_threshold_min: 0,
    mic_threshold_max: 2000,
    speaker_threshold_min: 0,
    speaker_threshold_max: 2000,
    // Shared overlay config (used by both small and large log)
    _overlay_log_config: {
        x_pos: { step: 0.05, min: -0.5, max: 0.5 },
        y_pos: { step: 0.05, min: -0.8, max: 0.8 },
        z_pos: { step: 0.05, min: -0.5, max: 1.5 },
        x_rotation: { min: -180, max: 180, step: 5 },
        y_rotation: { min: -180, max: 180, step: 5 },
        z_rotation: { min: -180, max: 180, step: 5 },
        ui_scaling: { step: 10, min: 40, max: 200 },
    },
    get overlay_small_log() { return this._overlay_log_config; },
    get overlay_large_log() { return this._overlay_log_config; },

    // Shared overlay default settings base
    _overlay_log_default_settings_base: {
        x_pos: 0.0,
        y_pos: 0.0,
        z_pos: 0.0,
        x_rotation: 0.0,
        y_rotation: 0.0,
        z_rotation: 0.0,
        display_duration: 5,
        fadeout_duration: 2,
        opacity: 1.0,
        ui_scaling: 1.0,
        locked: false,
    },
    get overlay_small_log_default_settings() {
        return { ...this._overlay_log_default_settings_base, tracker: "HMD" };
    },
    get overlay_large_log_default_settings() {
        return { ...this._overlay_log_default_settings_base, tracker: "LeftHand" };
    },

    // Shared message format parts base
    _default_message_format_parts: {
        message: {
            prefix: "",
            suffix: ""
        },
        separator: "\n",
        translation: {
            prefix: "",
            separator: "\n",
            suffix: ""
        },
        translation_first: false,
    },
    get send_message_format_parts() { return { ...this._default_message_format_parts }; },
    get received_message_format_parts() { return { ...this._default_message_format_parts }; },

    selectable_ui_languages: [
        {id: "en", label: "English"},
        {id: "ja", label: "日本語"},
        {id: "ko", label: "한국어"},
        {id: "zh-Hant", label: "繁體中文"},
        {id: "zh-Hans", label: "简体中文"},
    ]
};

export const translator_status = [
    { id: "CTranslate2", label: `AI\nCTranslate2`, is_available: false, is_default: true },
    { id: "Google", label: "Google", is_available: false },
    { id: "Bing", label: "Bing", is_available: false },
    { id: "Papago", label: "Papago", is_available: false },
    { id: "DeepL_API", label: `DeepL API`, is_available: false },
    { id: "Plamo_API", label: `Plamo API`, is_available: false },
    { id: "Gemini_API", label: `Gemini API`, is_available: false },
    { id: "OpenAI_API", label: `OpenAI API`, is_available: false },
    { id: "Groq_API", label: `Groq API`, is_available: false },
    { id: "OpenRouter_API", label: `OpenRouter API`, is_available: false },
    { id: "LMStudio", label: `LMStudio`, is_available: false },
    { id: "Ollama", label: `Ollama`, is_available: false },
    { id: "OpenAI_Compatible", label: `OpenAI Compatible`, is_available: false },
];

export const ctranslate2_weight_type_status = [
    { id: "m2m100_418M-ct2-int8", capacity: "418MB"},
    { id: "m2m100_1.2B-ct2-int8", capacity: "1.2GB"},
    { id: "nllb-200-distilled-600M-ct2-int8", capacity: "600MB", is_default: true},
    { id: "nllb-200-distilled-1.3B-ct2-int8", capacity: "1.3GB"},
    { id: "nllb-200-3.3B-ct2-int8", capacity: "3.3GB"},
].map(item => ({ is_default: false, ...item, is_downloaded: false, progress: null }));

export const whisper_weight_type_status = [
    { id: "tiny", capacity: "74.5MB"},
    { id: "base", capacity: "141MB", is_default: true},
    { id: "small", capacity: "463MB"},
    { id: "medium", capacity: "1.42GB"},
    { id: "large-v1", capacity: "2.87GB"},
    { id: "large-v2", capacity: "2.87GB"},
    { id: "large-v3", capacity: "2.87GB"},
    { id: "large-v3-turbo-int8", capacity: "794MB"},
    { id: "large-v3-turbo", capacity: "1.58GB"},
].map(item => ({ is_default: false, ...item, is_downloaded: false, progress: null }));

// GGUF offline translation (sizes 1024-based like the other lists)
export const llama_weight_type_status = [
    { id: "plamo-3-translate-0.8b", capacity: "547MB"},
    { id: "plamo-3-translate-2b", capacity: "1.68GB"},
    { id: "hy-mt3-1.8b", capacity: "1.26GB"},
    { id: "nllb-200-distilled-600m-q4_k_m", capacity: "431MB"},
].map(item => ({ is_default: false, ...item, is_downloaded: false, progress: null }));

export const speech_weight_type_status = [
    { id: "haas-ja-v1.0", capacity: "626MB"},
    { id: "cohere-transcribe-2.0", capacity: "2.29GB"},
    { id: "cohere-transcribe-2.0-q4k", capacity: "1.22GB"},
    { id: "cohere-transcribe-2.0-nano", capacity: "493MB"},
    { id: "kanaria-v1.0", capacity: "282MB"},
    { id: "klab-asr-v1.0", capacity: "653MB"},
    { id: "qwen3-asr-0.6b", capacity: "842MB"},
    { id: "parakeet-tdt-0.6b-v3", capacity: "1.26GB"},
    { id: "parakeet-tdt_ctc-0.6b-ja-dialogue", capacity: "661MB"},
].map(item => ({ is_default: false, ...item, is_downloaded: false, progress: null }));


export const deepl_auth_key_url = "https://www.deepl.com/ja/your-account/keys";
export const plamo_auth_key_url = "https://plamo.preferredai.jp/api";
export const gemini_auth_key_url = "https://aistudio.google.com/api-keys";
export const openai_auth_key_url = "https://platform.openai.com/api-keys";
export const groq_auth_key_url = "https://console.groq.com/keys";
export const openrouter_auth_key_url = "https://openrouter.ai/keys";



export const vrct_document_home_url = "https://misyaguziya.github.io/VRCT-Docs";
export const vrct_document_url_chunk_faq = "docs/faq";
export const vrct_document_url_chunk_ui_guide = "docs/ui-guide";

export const generateLocalizedDocumentUrl = (lang_code = "en") => {
    const supported_languages = ["en", "ja"];

    if (supported_languages.includes(lang_code) === false) {
        lang_code = "en";
    }

    const lang_path = (lang_code === "en") ? "" : `${lang_code}`;

    return {
        vrct_document_home_url: `${vrct_document_home_url}/${lang_path}`,
        vrct_document_faq_url: `${vrct_document_home_url}/${lang_path}/${vrct_document_url_chunk_faq}`,
        vrct_document_ui_guide_url: `${vrct_document_home_url}/${lang_path}/${vrct_document_url_chunk_ui_guide}`,
    };
};


export const supporters_data_url = "https://shiinasakamoto.github.io/vrct_supporters/assets/supporters/data.json";
export const supporters_images_url = "https://ShiinaSakamoto.github.io/vrct_supporters/assets/supporters";
