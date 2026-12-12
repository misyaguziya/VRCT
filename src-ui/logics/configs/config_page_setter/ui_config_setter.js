import { transcriptionApiSettings } from "./transcriptionApis";
import { createAtomWithHook } from "@store";
import vr_layout from "../../../views/vr/vr_layout.json";

import {
    ctranslate2_weight_type_status,
    whisper_weight_type_status,
    speech_weight_type_status,
    llama_weight_type_status,
    ui_configs,
} from "@ui_configs";

import {
    useSettingsLogics,
    useConfigFunctions,
} from "./useSettingsLogics";


export const SETTINGS_ARRAY = [
    // Device
    {
        Category: "Device",
        Base_Name: "EnableAutoMicSelect",
        default_value: true,
        ui_template_id: "toggle",
        logics_template_id: "toggle_enable_disable",
        base_endpoint_name: "auto_mic_select",
    },
    {
        Category: "Device",
        Base_Name: "MicHostList",
        default_value: [],
        ui_template_id: "list",
        logics_template_id: "get_set",
        add_endpoint_run_array: ["from_backend"],
        base_endpoint_name: "selectable_mic_host_list",
        response_transform: "arrayToObject",
    },
    {
        Category: "Device",
        Base_Name: "MicDeviceList",
        default_value: [],
        ui_template_id: "list",
        logics_template_id: "get_set",
        add_endpoint_run_array: ["from_backend"],
        base_endpoint_name: "selectable_mic_device_list",
        response_transform: "arrayToObject",
    },
    {
        Category: "Device",
        Base_Name: "SelectedMicHost",
        default_value: "",
        ui_template_id: "select",
        logics_template_id: "get_set",
        add_endpoint_run_array: ["from_backend"],
        base_endpoint_name: "selected_mic_host",
    },
    {
        Category: "Device",
        Base_Name: "SelectedMicDevice",
        default_value: "",
        ui_template_id: "select",
        logics_template_id: "get_set",
        add_endpoint_run_array: ["from_backend"],
        base_endpoint_name: "selected_mic_device",
    },
    // UI上は感度設定のラジオボタン（VAD/自動/手動）の一部として扱われるが、
    // バックエンド側はリスト形式ではなく単独のON/OFFエンドポイント（/set/enable, /set/disable）のため例外的に"toggle"として定義
    {
        Category: "Device",
        Base_Name: "MicVadFilter",
        default_value: false,
        ui_template_id: "toggle",
        logics_template_id: "toggle_enable_disable",
        base_endpoint_name: "mic_vad_filter",
    },
    {
        Category: "Device",
        Base_Name: "EnableAutomaticMicThreshold",
        default_value: true,
        ui_template_id: "toggle",
        logics_template_id: "toggle_enable_disable",
        base_endpoint_name: "mic_automatic_threshold",
    },
    {
        Category: "Device",
        Base_Name: "MicThreshold",
        default_value: 0,
        ui_template_id: "slider",
        logics_template_id: "get_set",
        base_endpoint_name: "mic_threshold",
    },
    {
        Category: "Device",
        Base_Name: "EnableAutoSpeakerSelect",
        default_value: true,
        ui_template_id: "toggle",
        logics_template_id: "toggle_enable_disable",
        base_endpoint_name: "auto_speaker_select",
    },
    {
        Category: "Device",
        Base_Name: "SpeakerDeviceList",
        default_value: [],
        ui_template_id: "list",
        logics_template_id: "get_set",
        add_endpoint_run_array: ["from_backend"],
        base_endpoint_name: "selectable_speaker_device_list",
        response_transform: "arrayToObject",
    },
    {
        Category: "Device",
        Base_Name: "SpeakerSource",
        default_value: {},
        ui_template_id: "select",
        logics_template_id: "get_set",
        base_endpoint_name: "speaker_source",
    },
    {
        Category: "Device",
        Base_Name: "SelectedSpeakerDevice",
        default_value: "",
        ui_template_id: "select",
        logics_template_id: "get_set",
        add_endpoint_run_array: ["from_backend"],
        base_endpoint_name: "selected_speaker_device",
    },
    // UI上は感度設定のラジオボタン（VAD/自動/手動）の一部として扱われるが、
    // バックエンド側はリスト形式ではなく単独のON/OFFエンドポイント（/set/enable, /set/disable）のため例外的に"toggle"として定義
    {
        Category: "Device",
        Base_Name: "SpeakerVadFilter",
        default_value: false,
        ui_template_id: "toggle",
        logics_template_id: "toggle_enable_disable",
        base_endpoint_name: "speaker_vad_filter",
    },
    {
        Category: "Device",
        Base_Name: "EnableAutomaticSpeakerThreshold",
        default_value: true,
        ui_template_id: "toggle",
        logics_template_id: "toggle_enable_disable",
        base_endpoint_name: "speaker_automatic_threshold",
    },
    {
        Category: "Device",
        Base_Name: "SpeakerThreshold",
        default_value: 0,
        ui_template_id: "slider",
        logics_template_id: "get_set",
        base_endpoint_name: "speaker_threshold",
    },

    // Appearance
    {
        Category: "Appearance",
        Base_Name: "UiLanguage",
        default_value: "en",
        ui_template_id: "select",
        logics_template_id: "get_set",
        base_endpoint_name: "ui_language",
    },
    {
        Category: "Appearance",
        Base_Name: "UiScaling",
        default_value: 100,
        ui_template_id: "slider",
        logics_template_id: "get_set",
        base_endpoint_name: "ui_scaling",
    },
    {
        Category: "Appearance",
        Base_Name: "MessageLogUiScaling",
        default_value: 100,
        ui_template_id: "slider",
        logics_template_id: "get_set",
        base_endpoint_name: "textbox_ui_scaling",
    },
    {
        Category: "Appearance",
        Base_Name: "SendMessageButtonType",
        default_value: "primary",
        ui_template_id: "select",
        logics_template_id: "get_set",
        base_endpoint_name: "send_message_button_type",
    },
    {
        Category: "Appearance",
        Base_Name: "ShowResendButton",
        default_value: true,
        ui_template_id: "toggle",
        logics_template_id: "toggle_enable_disable",
        base_endpoint_name: "show_resend_button",
    },
    {
        Category: "Appearance",
        Base_Name: "SelectedFontFamily",
        default_value: "Yu Gothic UI",
        ui_template_id: "select",
        logics_template_id: "get_set",
        base_endpoint_name: "font_family",
    },
    {
        Category: "Appearance",
        Base_Name: "Transparency",
        default_value: 100,
        ui_template_id: "slider",
        logics_template_id: "get_set",
        base_endpoint_name: "transparency",
    },

    // Translation
    // CTranslate2/Whisper weights
    {
        Category: "Translation",
        Base_Name: "CTranslate2WeightTypeStatus",
        default_value: ctranslate2_weight_type_status,
        ui_template_id: "list",
        logics_template_id: "weight_download_status",
        base_endpoint_name: "ctranslate2_weight",
    },
    {
        Category: "Translation",
        Base_Name: "SelectedCTranslate2WeightType",
        default_value: "",
        ui_template_id: "select",
        logics_template_id: "get_set",
        base_endpoint_name: "selected_ctranslate2_weight_type",
    },
    // llama.cpp offline translation. An empty selection means CTranslate2.
    {
        Category: "Translation",
        Base_Name: "LlamaWeightTypeStatus",
        default_value: llama_weight_type_status,
        ui_template_id: "list",
        logics_template_id: "weight_download_status",
        base_endpoint_name: "llama_weight",
    },
    {
        Category: "Translation",
        Base_Name: "SelectedLlamaModel",
        default_value: "",
        ui_template_id: "select",
        logics_template_id: "get_set",
        base_endpoint_name: "selected_llama_model",
    },
    {
        Category: "Translation",
        Base_Name: "SelectableLlamaModels",
        default_value: [],
        ui_template_id: "list",
        logics_template_id: "get_only",
        base_endpoint_name: "selectable_llama_models",
    },
    {
        Category: "Translation",
        Base_Name: "LlamaServerState",
        default_value: { state: "stopped", reason: null },
        ui_template_id: "list",
        logics_template_id: "get_only",
        add_endpoint_run_array: ["from_backend"],
        base_endpoint_name: "llama_server_state",
    },
    {
        Category: "Translation",
        Base_Name: "SelectedTranslationComputeType",
        default_value: "",
        ui_template_id: "select",
        logics_template_id: "get_set",
        add_endpoint_run_array: ["from_backend"],
        base_endpoint_name: "selected_translation_compute_type",
    },
    {
        Category: "Translation",
        Base_Name: "SelectableTranslationComputeDeviceList",
        default_value: [],
        ui_template_id: "list",
        logics_template_id: "get_set",
        base_endpoint_name: "selectable_translation_compute_device_list",
        response_transform: "transformToIndexedArray",
    },
    {
        Category: "Translation",
        Base_Name: "SelectedTranslationComputeDevice",
        default_value: "",
        ui_template_id: "select",
        logics_template_id: "get_set",
        base_endpoint_name: "selected_translation_compute_device",
    },
    // DeepL
    {
        Category: "Translation",
        Base_Name: "DeepLAuthKey",
        default_value: "",
        ui_template_id: "input",
        logics_template_id: "get_set_delete",
        base_endpoint_name: "deepl_auth_key",
    },
    // Plamo
    {
        Category: "Translation",
        Base_Name: "PlamoAuthKey",
        default_value: "",
        ui_template_id: "input",
        logics_template_id: "get_set_delete",
        base_endpoint_name: "plamo_auth_key",
    },
    {
        Category: "Translation",
        Base_Name: "SelectablePlamoModelList",
        default_value: [],
        ui_template_id: "list",
        logics_template_id: "get_set",
        add_endpoint_run_array: ["from_backend"],
        base_endpoint_name: "selectable_plamo_model_list",
        response_transform: "arrayToObject",
    },
    {
        Category: "Translation",
        Base_Name: "SelectedPlamoModel",
        default_value: "",
        ui_template_id: "select",
        logics_template_id: "get_set",
        add_endpoint_run_array: ["from_backend"],
        base_endpoint_name: "selected_plamo_model",
    },
    // Gemini
    {
        Category: "Translation",
        Base_Name: "GeminiAuthKey",
        default_value: "",
        ui_template_id: "input",
        logics_template_id: "get_set_delete",
        base_endpoint_name: "gemini_auth_key",
    },
    {
        Category: "Translation",
        Base_Name: "SelectableGeminiModelList",
        default_value: [],
        ui_template_id: "list",
        logics_template_id: "get_set",
        add_endpoint_run_array: ["from_backend"],
        base_endpoint_name: "selectable_gemini_model_list",
        response_transform: "arrayToObject",
    },
    {
        Category: "Translation",
        Base_Name: "SelectedGeminiModel",
        default_value: "",
        ui_template_id: "select",
        logics_template_id: "get_set",
        add_endpoint_run_array: ["from_backend"],
        base_endpoint_name: "selected_gemini_model",
    },
    // OpenAI
    {
        Category: "Translation",
        Base_Name: "OpenAIAuthKey",
        default_value: "",
        ui_template_id: "input",
        logics_template_id: "get_set_delete",
        base_endpoint_name: "openai_auth_key",
    },
    {
        Category: "Translation",
        Base_Name: "SelectableOpenAIModelList",
        default_value: [],
        ui_template_id: "list",
        logics_template_id: "get_set",
        add_endpoint_run_array: ["from_backend"],
        base_endpoint_name: "selectable_openai_model_list",
        response_transform: "arrayToObject",
    },
    {
        Category: "Translation",
        Base_Name: "SelectedOpenAIModel",
        default_value: "",
        ui_template_id: "select",
        logics_template_id: "get_set",
        add_endpoint_run_array: ["from_backend"],
        base_endpoint_name: "selected_openai_model",
    },
    // Groq
    {
        Category: "Translation",
        Base_Name: "GroqAuthKey",
        default_value: "",
        ui_template_id: "input",
        logics_template_id: "get_set_delete",
        base_endpoint_name: "groq_auth_key",
    },
    {
        Category: "Translation",
        Base_Name: "SelectableGroqModelList",
        default_value: [],
        ui_template_id: "list",
        logics_template_id: "get_set",
        add_endpoint_run_array: ["from_backend"],
        base_endpoint_name: "selectable_groq_model_list",
        response_transform: "arrayToObject",
    },
    {
        Category: "Translation",
        Base_Name: "SelectedGroqModel",
        default_value: "",
        ui_template_id: "select",
        logics_template_id: "get_set",
        add_endpoint_run_array: ["from_backend"],
        base_endpoint_name: "selected_groq_model",
    },
    // Open Router
    {
        Category: "Translation",
        Base_Name: "OpenRouterAuthKey",
        default_value: "",
        ui_template_id: "input",
        logics_template_id: "get_set_delete",
        base_endpoint_name: "openrouter_auth_key",
    },
    {
        Category: "Translation",
        Base_Name: "SelectableOpenRouterModelList",
        default_value: [],
        ui_template_id: "list",
        logics_template_id: "get_set",
        add_endpoint_run_array: ["from_backend"],
        base_endpoint_name: "selectable_openrouter_model_list",
        response_transform: "arrayToObject",
    },
    {
        Category: "Translation",
        Base_Name: "SelectedOpenRouterModel",
        default_value: "",
        ui_template_id: "select",
        logics_template_id: "get_set",
        add_endpoint_run_array: ["from_backend"],
        base_endpoint_name: "selected_openrouter_model",
    },
    // LM Studio
    {
        Category: "Translation",
        Base_Name: "LMStudioURL",
        default_value: "",
        ui_template_id: "input",
        logics_template_id: "get_set",
        base_endpoint_name: "lmstudio_url",
    },
    {
        Category: "Translation",
        Base_Name: "SelectableLMStudioModelList",
        default_value: [],
        ui_template_id: "list",
        logics_template_id: "get_set",
        add_endpoint_run_array: ["from_backend"],
        base_endpoint_name: "selectable_lmstudio_model_list",
        response_transform: "arrayToObject",
    },
    {
        Category: "Translation",
        Base_Name: "SelectedLMStudioModel",
        default_value: "",
        ui_template_id: "select",
        logics_template_id: "get_set",
        add_endpoint_run_array: ["from_backend"],
        base_endpoint_name: "selected_lmstudio_model",
    },
    // OpenAI Compatible (URL + Auth Key)
    {
        Category: "Translation",
        Base_Name: "OpenAICompatibleURL",
        default_value: "https://api.openai.com/v1",
        ui_template_id: "input",
        logics_template_id: "get_set",
        base_endpoint_name: "openai_compatible_url",
    },
    {
        Category: "Translation",
        Base_Name: "OpenAICompatibleAuthKey",
        default_value: "",
        ui_template_id: "input",
        logics_template_id: "get_set_delete",
        base_endpoint_name: "openai_compatible_auth_key",
    },
    {
        Category: "Translation",
        Base_Name: "SelectableOpenAICompatibleModelList",
        default_value: [],
        ui_template_id: "list",
        logics_template_id: "get_set",
        add_endpoint_run_array: ["from_backend"],
        base_endpoint_name: "selectable_openai_compatible_model_list",
        response_transform: "arrayToObject",
    },
    {
        Category: "Translation",
        Base_Name: "SelectedOpenAICompatibleModel",
        default_value: "",
        ui_template_id: "select",
        logics_template_id: "get_set",
        add_endpoint_run_array: ["from_backend"],
        base_endpoint_name: "selected_openai_compatible_model",
    },
    // Ollama
    {
        Category: "Translation",
        Base_Name: "OllamaURL",
        default_value: "",
        ui_template_id: "input",
        logics_template_id: "get_set",
        base_endpoint_name: "ollama_url",
    },
    {
        Category: "Translation",
        Base_Name: "SelectableOllamaModelList",
        default_value: [],
        ui_template_id: "list",
        logics_template_id: "get_set",
        add_endpoint_run_array: ["from_backend"],
        base_endpoint_name: "selectable_ollama_model_list",
        response_transform: "arrayToObject",
    },
    {
        Category: "Translation",
        Base_Name: "SelectedOllamaModel",
        default_value: "",
        ui_template_id: "select",
        logics_template_id: "get_set",
        add_endpoint_run_array: ["from_backend"],
        base_endpoint_name: "selected_ollama_model",
    },

    // Transcription
    // Mic
    {
        Category: "Transcription",
        Base_Name: "MicRecordTimeout",
        default_value: 0,
        ui_template_id: "slider",
        logics_template_id: "get_set",
        base_endpoint_name: "mic_record_timeout",
    },
    {
        Category: "Transcription",
        Base_Name: "MicPhraseTimeout",
        default_value: 0,
        ui_template_id: "slider",
        logics_template_id: "get_set",
        base_endpoint_name: "mic_phrase_timeout",
    },
    {
        Category: "Transcription",
        Base_Name: "MicMaxWords",
        default_value: 0,
        ui_template_id: "slider",
        logics_template_id: "get_set",
        base_endpoint_name: "mic_max_phrases",
    },
    {
        Category: "Transcription",
        Base_Name: "MicWordFilterList",
        default_value: [],
        ui_template_id: "list",
        logics_template_id: "get_set",
        base_endpoint_name: "mic_word_filter",
    },
    // Speaker
    {
        Category: "Transcription",
        Base_Name: "SpeakerRecordTimeout",
        default_value: 0,
        ui_template_id: "slider",
        logics_template_id: "get_set",
        base_endpoint_name: "speaker_record_timeout",
    },
    {
        Category: "Transcription",
        Base_Name: "SpeakerPhraseTimeout",
        default_value: 0,
        ui_template_id: "slider",
        logics_template_id: "get_set",
        base_endpoint_name: "speaker_phrase_timeout",
    },
    {
        Category: "Transcription",
        Base_Name: "SpeakerMaxWords",
        default_value: 0,
        ui_template_id: "slider",
        logics_template_id: "get_set",
        base_endpoint_name: "speaker_max_phrases",
    },
    // Engines
    ...transcriptionApiSettings,
    {
        Category: "Transcription",
        Base_Name: "SelectableTranscriptionEngines",
        default_value: [],
        ui_template_id: "list",
        logics_template_id: "get_list",
        base_endpoint_name: "selectable_transcription_engines",
    },
    {
        Category: "Transcription",
        Base_Name: "CustomWhisperURL",
        default_value: "",
        ui_template_id: "input",
        logics_template_id: "get_set",
        base_endpoint_name: "custom_whisper_url",
    },
    {
        Category: "Transcription",
        Base_Name: "TranscriptionHintWords",
        default_value: [],
        ui_template_id: "list",
        logics_template_id: "get_set",
        base_endpoint_name: "transcription_hint_words",
    },
    {
        Category: "Transcription",
        Base_Name: "SelectedTranscriptionEngine",
        default_value: "",
        ui_template_id: "select",
        logics_template_id: "get_set",
        base_endpoint_name: "selected_transcription_engine",
    },
    {
        // each side's engine ("Whisper" = local transcription); SelectedTranscriptionEngine sets both
        Category: "Transcription",
        Base_Name: "MicTranscriptionEngine",
        default_value: "",
        ui_template_id: "select",
        logics_template_id: "get_set",
        add_endpoint_run_array: ["from_backend"],
        base_endpoint_name: "mic_transcription_engine",
    },
    {
        Category: "Transcription",
        Base_Name: "SpeakerTranscriptionEngine",
        default_value: "",
        ui_template_id: "select",
        logics_template_id: "get_set",
        add_endpoint_run_array: ["from_backend"],
        base_endpoint_name: "speaker_transcription_engine",
    },
    {
        Category: "Transcription",
        Base_Name: "WhisperWeightTypeStatus",
        default_value: whisper_weight_type_status,
        ui_template_id: "list",
        logics_template_id: "weight_download_status",
        base_endpoint_name: "whisper_weight",
    },
    {
        Category: "Transcription",
        Base_Name: "SelectedWhisperWeightType",
        default_value: "",
        ui_template_id: "select",
        logics_template_id: "get_set",
        base_endpoint_name: "selected_whisper_weight_type",
    },
    {
        Category: "Transcription",
        Base_Name: "SelectedTranscriptionComputeType",
        default_value: "",
        ui_template_id: "select",
        logics_template_id: "get_set",
        add_endpoint_run_array: ["from_backend"],
        base_endpoint_name: "selected_transcription_compute_type",
    },
    {
        Category: "Transcription",
        Base_Name: "SelectableTranscriptionComputeDeviceList",
        default_value: [],
        ui_template_id: "list",
        logics_template_id: "get_set",
        base_endpoint_name: "selectable_transcription_compute_device_list",
        response_transform: "transformToIndexedArray",
    },
    {
        Category: "Transcription",
        Base_Name: "SelectedTranscriptionComputeDevice",
        default_value: "",
        ui_template_id: "select",
        logics_template_id: "get_set",
        base_endpoint_name: "selected_transcription_compute_device",
    },
    // speech.cpp (local fast recognition per language)
    {
        Category: "Transcription",
        Base_Name: "SpeechWeightTypeStatus",
        default_value: speech_weight_type_status,
        ui_template_id: "list",
        logics_template_id: "weight_download_status",
        base_endpoint_name: "speech_weight",
    },
    // For local AI transcription, an empty speech model selects the shared Whisper weight.
    {
        Category: "Transcription",
        Base_Name: "MicSpeechModel",
        default_value: "",
        ui_template_id: "select",
        logics_template_id: "get_set",
        add_endpoint_run_array: ["from_backend"],
        base_endpoint_name: "mic_speech_model",
    },
    {
        Category: "Transcription",
        Base_Name: "SpeakerSpeechModel",
        default_value: "",
        ui_template_id: "select",
        logics_template_id: "get_set",
        add_endpoint_run_array: ["from_backend"],
        base_endpoint_name: "speaker_speech_model",
    },
    {
        // the engine a side uses when its speech.cpp model does not know its language ("" = none)
        Category: "Transcription",
        Base_Name: "TranscriptionFallbackEngine",
        default_value: "",
        ui_template_id: "select",
        logics_template_id: "get_set",
        base_endpoint_name: "transcription_fallback_engine",
    },
    {
        // what each side recognizes with now: {mic|speaker: {engine, model, language, route, fallback}}
        Category: "Transcription",
        Base_Name: "TranscriptionRoutes",
        default_value: {},
        ui_template_id: "list",
        logics_template_id: "get_only",
        add_endpoint_run_array: ["from_backend"],
        base_endpoint_name: "transcription_routes",
    },
    {
        Category: "Transcription",
        Base_Name: "SpeechServerState",
        default_value: { state: "stopped", reason: null },
        ui_template_id: "list",
        logics_template_id: "get_only",
        add_endpoint_run_array: ["from_backend"],
        base_endpoint_name: "speech_server_state",
    },
    // Advanced
    {
        Category: "Transcription",
        Base_Name: "MicAvgLogprob",
        default_value: 0,
        ui_template_id: "slider",
        logics_template_id: "get_set",
        base_endpoint_name: "mic_avg_logprob",
    },
    {
        Category: "Transcription",
        Base_Name: "MicNoSpeechProb",
        default_value: 0,
        ui_template_id: "slider",
        logics_template_id: "get_set",
        base_endpoint_name: "mic_no_speech_prob",
    },
    {
        Category: "Transcription",
        Base_Name: "SpeakerAvgLogprob",
        default_value: 0,
        ui_template_id: "slider",
        logics_template_id: "get_set",
        base_endpoint_name: "speaker_avg_logprob",
    },
    {
        Category: "Transcription",
        Base_Name: "SpeakerNoSpeechProb",
        default_value: 0,
        ui_template_id: "slider",
        logics_template_id: "get_set",
        base_endpoint_name: "speaker_no_speech_prob",
    },

    // OCR
    {
        Category: "Ocr",
        Base_Name: "OcrWindowTitle",
        default_value: "VRChat",
        ui_template_id: "input",
        logics_template_id: "get_set",
        base_endpoint_name: "ocr_window_title",
    },
    {
        Category: "Ocr",
        Base_Name: "SelectableOcrSourceLanguageList",
        default_value: [],
        ui_template_id: "list",
        logics_template_id: "get_set",
        base_endpoint_name: "selectable_ocr_source_languages",
        response_transform: "arrayToObject",
    },
    {
        Category: "Ocr",
        Base_Name: "OcrSourceLanguage",
        default_value: "auto",
        ui_template_id: "select",
        logics_template_id: "get_set",
        base_endpoint_name: "ocr_source_language",
    },
    {
        Category: "Ocr",
        Base_Name: "OcrPollIntervalMs",
        default_value: 750,
        ui_template_id: "slider",
        logics_template_id: "get_set",
        base_endpoint_name: "ocr_poll_interval_ms",
    },
    {
        Category: "Ocr",
        Base_Name: "OcrMinConfidence",
        default_value: 0.85,
        ui_template_id: "slider",
        logics_template_id: "get_set",
        base_endpoint_name: "ocr_min_confidence",
    },
    {
        Category: "Ocr",
        Base_Name: "OcrBubbleMinTextLength",
        default_value: 2,
        ui_template_id: "slider",
        logics_template_id: "get_set",
        base_endpoint_name: "ocr_bubble_min_text_length",
    },

    // Vr
    {
        Category: "Vr",
        Base_Name: "IsEnabledOverlaySmallLog",
        default_value: false,
        ui_template_id: "toggle",
        logics_template_id: "toggle_enable_disable",
        base_endpoint_name: "overlay_small_log",
    },
    {
        Category: "Vr",
        Base_Name: "OverlaySmallLogSettings",
        default_value: ui_configs.overlay_small_log_default_settings,
        ui_template_id: "object",
        logics_template_id: "get_set",
        add_endpoint_run_array: ["from_backend"],
        base_endpoint_name: "overlay_small_log_settings",
    },
    {
        Category: "Vr",
        Base_Name: "IsEnabledOverlayLargeLog",
        default_value: false,
        ui_template_id: "toggle",
        logics_template_id: "toggle_enable_disable",
        base_endpoint_name: "overlay_large_log",
    },
    {
        Category: "Vr",
        Base_Name: "OverlayLargeLogSettings",
        default_value: ui_configs.overlay_large_log_default_settings,
        ui_template_id: "object",
        logics_template_id: "get_set",
        add_endpoint_run_array: ["from_backend"],
        base_endpoint_name: "overlay_large_log_settings",
    },
    {
        Category: "Vr",
        Base_Name: "OverlayShowOnlyTranslatedMessages",
        default_value: false,
        ui_template_id: "toggle",
        logics_template_id: "toggle_enable_disable",
        base_endpoint_name: "overlay_show_only_translated_messages",
    },
    {
        // VR UI (手首のランチャーと各ウィンドウ)。字幕のオーバーレイとは別にON/OFFする
        Category: "Vr",
        Base_Name: "IsEnabledOverlayVrPanel",
        default_value: false,
        ui_template_id: "toggle",
        logics_template_id: "toggle_enable_disable",
        base_endpoint_name: "overlay_vr_panel",
    },
    {
        // VR UIのログウィンドウの固定先 (Playspace / LeftHand / RightHand / HMD)。操作バーで変える。
        // 掴みや呼び戻しで変わったときもバックエンドから届く
        Category: "Vr",
        Base_Name: "OverlayVrPanelAnchor",
        default_value: "Playspace",
        ui_template_id: "select",
        logics_template_id: "get_set",
        add_endpoint_run_array: ["from_backend"],
        base_endpoint_name: "overlay_vr_panel_anchor",
    },
    {
        // VR UIのログウィンドウのロック (掴めなくする。字幕の形ではレーザーも当たらない)。今の形の値。
        // 操作バーで変える。形を変えたときもバックエンドから届く
        Category: "Vr",
        Base_Name: "OverlayVrPanelLocked",
        default_value: false,
        ui_template_id: "toggle",
        logics_template_id: "toggle_enable_disable",
        add_endpoint_run_array: ["from_backend"],
        base_endpoint_name: "overlay_vr_panel_locked",
    },
    {
        // VR UIのログウィンドウの形 (history: 履歴 / multi_line: 字幕・複数行 / single_line: 字幕・1行)。操作バーで変える
        Category: "Vr",
        Base_Name: "OverlayVrPanelForm",
        default_value: "history",
        ui_template_id: "select",
        logics_template_id: "get_set",
        base_endpoint_name: "overlay_vr_panel_form",
    },
    {
        // 字幕の形ごとの位置・大きさ・表示秒・消える秒・不透明度・文字の大きさ (訳文の px)・ロック。
        // VR で動かしたときもバックエンドから届く
        Category: "Vr",
        Base_Name: "OverlayVrSubtitleSettings",
        default_value: {
            multi_line: { display_duration: 5, fadeout_duration: 2, opacity: 1.0, font_size: 27, tracker: "LeftHand", locked: false },
            single_line: { display_duration: 5, fadeout_duration: 2, opacity: 1.0, font_size: 28, tracker: "HMD", locked: false },
        },
        ui_template_id: "object",
        logics_template_id: "get_set",
        add_endpoint_run_array: ["from_backend"],
        base_endpoint_name: "overlay_vr_subtitle_settings",
    },
    {
        // VR UIのログの文字の大きさ (14〜28px)。操作バーの A−／A＋ で変える
        Category: "Vr",
        Base_Name: "OverlayVrPanelFontSize",
        default_value: 17,
        ui_template_id: "slider",
        logics_template_id: "get_set",
        base_endpoint_name: "overlay_vr_panel_font_size",
    },
    {
        // VR画面の並び (ログの大きさで変わる)。Python (models/overlay) が決めて知らせる。既定は vr_layout.json
        Category: "Vr",
        Base_Name: "VrPanelLayout",
        default_value: vr_layout,
        ui_template_id: "object",
        logics_template_id: "get_only",
        add_endpoint_run_array: ["from_backend"],
        base_endpoint_name: "vr_panel_layout",
    },
    {
        // VR UIのランチャーを付ける手 (LeftHand / RightHand)。VR設定で変える
        Category: "Vr",
        Base_Name: "OverlayVrLauncherHand",
        default_value: "LeftHand",
        ui_template_id: "select",
        logics_template_id: "get_set",
        add_endpoint_run_array: ["from_backend"], // 「ランチャーを初期に戻す」で左手に戻ったときも届く
        base_endpoint_name: "overlay_vr_launcher_hand",
    },
    {
        // VR UIのランチャーを手首を見たときだけ出す
        Category: "Vr",
        Base_Name: "OverlayVrLauncherAutoHide",
        default_value: true,
        ui_template_id: "toggle",
        logics_template_id: "toggle_enable_disable",
        base_endpoint_name: "overlay_vr_launcher_auto_hide",
    },
    {
        // VR UIのボタンを指したときの吹き出し (操作名と状態)
        Category: "Vr",
        Base_Name: "OverlayVrTooltip",
        default_value: true,
        ui_template_id: "toggle",
        logics_template_id: "toggle_enable_disable",
        base_endpoint_name: "overlay_vr_tooltip",
    },
    {
        // VRキーボードの表示 (辞書の準備・打った文字・変換の候補)。キーを押すたびの応答と、
        // 辞書の準備が進んだときにバックエンドから届く
        Category: "Vr",
        Base_Name: "KeyboardState",
        default_value: {
            status: "preparing", progress: 0, text: "", after: "", composition: null, candidates: [],
            highlighted: 0, converting: false, page: 0, last_page: false, syllable: null, length: 0,
        },
        ui_template_id: "object",
        logics_template_id: "get_only",
        add_endpoint_run_array: ["from_backend"],
        base_endpoint_name: "keyboard_state",
    },
    {
        // VRキーボードの言語 (ja / en / ko / zh)
        Category: "Vr",
        Base_Name: "KeyboardLanguage",
        default_value: "ja",
        ui_template_id: "select",
        logics_template_id: "get_set",
        base_endpoint_name: "keyboard_language",
    },
    {
        // VRキーボードで何も変換していないときに Enter で送る先 (vrct: 翻訳してチャットボックスへ / paste: VRChat の入力欄へ貼る)
        Category: "Vr",
        Base_Name: "KeyboardSendTo",
        default_value: "vrct",
        ui_template_id: "select",
        logics_template_id: "get_set",
        base_endpoint_name: "keyboard_send_to",
    },
    {
        // VRキーボードの中国語を簡体字にする (OFF: 繁体字)
        Category: "Vr",
        Base_Name: "IsEnabledKeyboardChineseSimplified",
        default_value: false,
        ui_template_id: "toggle",
        logics_template_id: "toggle_enable_disable",
        base_endpoint_name: "keyboard_chinese_simplified",
    },
    {
        // VRキーボードのキーの音
        Category: "Vr",
        Base_Name: "IsEnabledKeyboardKeySound",
        default_value: true,
        ui_template_id: "toggle",
        logics_template_id: "toggle_enable_disable",
        base_endpoint_name: "keyboard_key_sound",
    },
    {
        // VRキーボードのキーの音の大きさ (0〜100%)。VR設定ウィンドウのキーボードで変える
        Category: "Vr",
        Base_Name: "KeyboardKeySoundVolume",
        default_value: 100,
        ui_template_id: "slider",
        logics_template_id: "get_set",
        base_endpoint_name: "keyboard_key_sound_volume",
    },
    {
        // VRキーボードで打っている間、VRChat に入力中を出す
        Category: "Vr",
        Base_Name: "IsEnabledKeyboardTypingIndicator",
        default_value: true,
        ui_template_id: "toggle",
        logics_template_id: "toggle_enable_disable",
        base_endpoint_name: "keyboard_typing_indicator",
    },
    {
        // VRキーボードのマイク: 聞き取った文を送らずに入力欄へ入れる (保存しない。キーボードを閉じると OFF)
        Category: "Vr",
        Base_Name: "IsEnabledKeyboardDictation",
        default_value: false,
        ui_template_id: "toggle",
        logics_template_id: "toggle_enable_disable",
        base_endpoint_name: "keyboard_dictation",
    },
    {
        // VRキーボードの不透明度 (0.2〜1.0)。キーボードのタイトルバーで変える
        Category: "Vr",
        Base_Name: "KeyboardOpacity",
        default_value: 1.0,
        ui_template_id: "slider",
        logics_template_id: "get_set",
        base_endpoint_name: "keyboard_opacity",
    },
    {
        // VRキーボードのピン: 掴んでも動かない。キーボードのタイトルバーのピンで変える
        Category: "Vr",
        Base_Name: "KeyboardLocked",
        default_value: false,
        ui_template_id: "toggle",
        logics_template_id: "toggle_enable_disable",
        base_endpoint_name: "keyboard_locked",
    },
    {
        // VRのレーザーを、コントローラの先端の向きから何度上に向けるか (-30〜30)。VR設定ウィンドウのランチャーで変える
        Category: "Vr",
        Base_Name: "OverlayVrLaserPitch",
        default_value: 12,
        ui_template_id: "slider",
        logics_template_id: "get_set",
        base_endpoint_name: "overlay_vr_laser_pitch",
    },
    {
        // キーボードを開閉するコントローラのショートカット (off / stick_double / menu_long / menu_double)。VR設定ウィンドウのキーボードで変える
        Category: "Vr",
        Base_Name: "KeyboardShortcut",
        default_value: "off",
        ui_template_id: "select",
        logics_template_id: "get_set",
        base_endpoint_name: "keyboard_shortcut",
    },
    {
        // キーが反応するトリガーの深さ (0: SteamVR に任せる、5〜95: その % で押す)。VR キーボードの歯車で変える
        Category: "Vr",
        Base_Name: "KeyboardTriggerDepth",
        default_value: 0,
        ui_template_id: "slider",
        logics_template_id: "get_set",
        base_endpoint_name: "keyboard_trigger_depth",
    },
    {
        // VR UIのログウィンドウの不透明度 (0.2〜1.0)。今の形の値。形を変えたときもバックエンドから届く
        Category: "Vr",
        Base_Name: "OverlayVrPanelOpacity",
        default_value: 1.0,
        ui_template_id: "slider",
        logics_template_id: "get_set",
        add_endpoint_run_array: ["from_backend"],
        base_endpoint_name: "overlay_vr_panel_opacity",
    },
    {
        Category: "Vr",
        Base_Name: "VoiceTypingMode",
        default_value: false,
        ui_template_id: "toggle",
        logics_template_id: "toggle_enable_disable",
        base_endpoint_name: "clipboard",
    },

    // Others
    {
        Category: "Others",
        Base_Name: "EnableAutoClearMessageInputBox",
        default_value: false,
        ui_template_id: "toggle",
        logics_template_id: "toggle_enable_disable",
        base_endpoint_name: "auto_clear_message_box",
    },
    {
        Category: "Others",
        Base_Name: "EnableSendOnlyTranslatedMessages",
        default_value: false,
        ui_template_id: "toggle",
        logics_template_id: "toggle_enable_disable",
        base_endpoint_name: "send_only_translated_messages",
    },
    {
        Category: "Others",
        Base_Name: "EnableAutoExportMessageLogs",
        default_value: false,
        ui_template_id: "toggle",
        logics_template_id: "toggle_enable_disable",
        base_endpoint_name: "logger_feature",
    },
    {
        Category: "Others",
        Base_Name: "EnableVrcMicMuteSync",
        default_value: false,
        ui_template_id: "toggle",
        logics_template_id: "toggle_enable_disable",
        base_endpoint_name: "vrc_mic_mute_sync",
    },
    {
        Category: "Others",
        Base_Name: "EnableSendMessageToVrc",
        default_value: false,
        ui_template_id: "toggle",
        logics_template_id: "toggle_enable_disable",
        base_endpoint_name: "send_message_to_vrc",
    },
    {
        Category: "Others",
        Base_Name: "EnableNotificationVrcSfx",
        default_value: false,
        ui_template_id: "toggle",
        logics_template_id: "toggle_enable_disable",
        base_endpoint_name: "notification_vrc_sfx",
    },
    {
        Category: "Others",
        Base_Name: "EnableSendReceivedMessageToVrc",
        default_value: false,
        ui_template_id: "toggle",
        logics_template_id: "toggle_enable_disable",
        base_endpoint_name: "send_received_message_to_vrc",
    },
    {
        Category: "Others",
        Base_Name: "SendMessageFormatParts",
        default_value: [],
        ui_template_id: "list",
        logics_template_id: "get_set",
        base_endpoint_name: "send_message_format_parts",
    },
    {
        Category: "Others",
        Base_Name: "ReceivedMessageFormatParts",
        default_value: [],
        ui_template_id: "list",
        logics_template_id: "get_set",
        base_endpoint_name: "received_message_format_parts",
    },
    {
        Category: "Others",
        Base_Name: "SudachiDictionary",
        default_value: { phase: "unavailable" },
        ui_template_id: "list",
        logics_template_id: "get_only",
        base_endpoint_name: "sudachi_dictionary",
    },
    {
        Category: "Others",
        Base_Name: "ConvertMessageToRomaji",
        default_value: false,
        ui_template_id: "toggle",
        logics_template_id: "toggle_enable_disable",
        base_endpoint_name: "convert_message_to_romaji",
    },
    {
        Category: "Others",
        Base_Name: "ConvertMessageToHiragana",
        default_value: false,
        ui_template_id: "toggle",
        logics_template_id: "toggle_enable_disable",
        base_endpoint_name: "convert_message_to_hiragana",
    },
    {
        Category: "Others",
        Base_Name: "Telemetry",
        default_value: false,
        ui_template_id: "toggle",
        logics_template_id: "toggle_enable_disable",
        base_endpoint_name: "telemetry",
    },
    {
        Category: "Updater",
        Base_Name: "ReleaseChannel",
        default_value: "stable",
        ui_template_id: "select",
        logics_template_id: "get_set",
        base_endpoint_name: "release_channel",
    },

    // AdvancedSettings
    {
        Category: "AdvancedSettings",
        Base_Name: "OscIpAddress",
        default_value: "127.0.0.1",
        ui_template_id: "input",
        logics_template_id: "get_set",
        base_endpoint_name: "osc_ip_address",
    },
    {
        Category: "AdvancedSettings",
        Base_Name: "OscPort",
        default_value: 9000,
        ui_template_id: "input",
        logics_template_id: "get_set",
        base_endpoint_name: "osc_port",
    },
    {
        Category: "AdvancedSettings",
        Base_Name: "EnableWebsocket",
        default_value: false,
        ui_template_id: "toggle",
        logics_template_id: "toggle_enable_disable",
        base_endpoint_name: "websocket_server",
    },
    {
        Category: "AdvancedSettings",
        Base_Name: "WebsocketHost",
        default_value: "127.0.0.1",
        ui_template_id: "input",
        logics_template_id: "get_set",
        base_endpoint_name: "websocket_host",
    },
    {
        Category: "AdvancedSettings",
        Base_Name: "WebsocketPort",
        default_value: 9001,
        ui_template_id: "input",
        logics_template_id: "get_set",
        base_endpoint_name: "websocket_port",
    },
    {
        Category: "AdvancedSettings",
        Base_Name: "WebsocketAuthToken",
        default_value: "",
        ui_template_id: "input",
        logics_template_id: "get_only",
        base_endpoint_name: "websocket_auth_token",
    },
    {
        Category: "AdvancedSettings",
        Base_Name: "EnableObsBrowserSource",
        default_value: false,
        ui_template_id: "toggle",
        logics_template_id: "toggle_enable_disable",
        base_endpoint_name: "obs_browser_source",
    },
    {
        Category: "AdvancedSettings",
        Base_Name: "ObsBrowserSourcePort",
        default_value: 2232,
        ui_template_id: "input",
        logics_template_id: "get_set",
        base_endpoint_name: "obs_browser_source_port",
    },
    {
        Category: "AdvancedSettings",
        Base_Name: "ObsBrowserSourceMaxMessages",
        default_value: 14,
        ui_template_id: "input",
        logics_template_id: "get_set",
        base_endpoint_name: "obs_browser_source_max_messages",
    },
    {
        Category: "AdvancedSettings",
        Base_Name: "ObsBrowserSourceDisplayDuration",
        default_value: 60,
        ui_template_id: "input",
        logics_template_id: "get_set",
        base_endpoint_name: "obs_browser_source_display_duration",
    },
    {
        Category: "AdvancedSettings",
        Base_Name: "ObsBrowserSourceFadeoutDuration",
        default_value: 12,
        ui_template_id: "input",
        logics_template_id: "get_set",
        base_endpoint_name: "obs_browser_source_fadeout_duration",
    },
    {
        Category: "AdvancedSettings",
        Base_Name: "ObsBrowserSourceFontSize",
        default_value: 40,
        ui_template_id: "input",
        logics_template_id: "get_set",
        base_endpoint_name: "obs_browser_source_font_size",
    },
    {
        Category: "AdvancedSettings",
        Base_Name: "ObsBrowserSourceFontColor",
        default_value: "#FFFFFF",
        ui_template_id: "input",
        logics_template_id: "get_set",
        base_endpoint_name: "obs_browser_source_font_color",
    },
    {
        Category: "AdvancedSettings",
        Base_Name: "ObsBrowserSourceFontOutlineThickness",
        default_value: 3,
        ui_template_id: "input",
        logics_template_id: "get_set",
        base_endpoint_name: "obs_browser_source_font_outline_thickness",
    },
    {
        Category: "AdvancedSettings",
        Base_Name: "ObsBrowserSourceFontOutlineColor",
        default_value: "#000000",
        ui_template_id: "input",
        logics_template_id: "get_set",
        base_endpoint_name: "obs_browser_source_font_outline_color",
    },

];



for (const setting_data of SETTINGS_ARRAY) {
    createAtomWithHook(setting_data.default_value, setting_data.Base_Name);
}

const buildCategoryApiFromSettings = (settings, settingsArray, Category, extraFunctions = {}) => {
    const api = {};
    const filtered = settingsArray.filter((s) => s.Category === Category);
    const COMMON_PROPS = [ "current", "update", "get", "set", "toggle", "setSuccess", "delete", "deleteSuccess", "updateFromBackend" ];

    for (const s of filtered) {
        const base = s.Base_Name;

        COMMON_PROPS.forEach(prop => {
            const key = `${prop}${base}`;
            const settingValue = settings[key];

            if (settingValue !== undefined) {
                api[key] = settingValue;
            }
        });

        if (s.logics_template_id === "weight_download_status") {
            const updateDownloadProgressKey = `updateDownloadProgress${base}`;
            const updateDownloadedKey = `updateDownloaded${base}`;
            const pendingKey = `pending${base}`;
            const downloadedKey = `downloaded${base}`;
            const downloadKey = `download${base}`;

            if (typeof settings[updateDownloadProgressKey] === "function") api[updateDownloadProgressKey] = settings[updateDownloadProgressKey];
            if (typeof settings[updateDownloadedKey] === "function") api[updateDownloadedKey] = settings[updateDownloadedKey];
            if (typeof settings[pendingKey] === "function") api[pendingKey] = settings[pendingKey];
            if (typeof settings[downloadedKey] === "function") api[downloadedKey] = settings[downloadedKey];
            if (typeof settings[downloadKey] === "function") api[downloadKey] = settings[downloadKey];

            const updateFromBackendKey = `updateFromBackend${base}`;
            if (typeof settings[updateFromBackendKey] === "function") api[updateFromBackendKey] = settings[updateFromBackendKey];
        }
    }
    return { ...api, ...extraFunctions };
};

export const createCategoryHook = (Category) => {
    return () => {
        const { settings } = useSettingsLogics(SETTINGS_ARRAY, Category);
        const extraFunctions = useConfigFunctions(Category);
        const autoApi = buildCategoryApiFromSettings(settings, SETTINGS_ARRAY, Category, extraFunctions);
        return { ...autoApi };
    };
};
