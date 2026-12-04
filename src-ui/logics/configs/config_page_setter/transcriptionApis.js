export const transcriptionApis = [
    { id: "OpenAI_Whisper", base: "OpenAIWhisper" },
    { id: "Groq_Whisper", base: "GroqWhisper" },
    { id: "Deepgram", base: "Deepgram" },
    { id: "Custom_Whisper", base: "CustomWhisper" },
];

// The same provider names drive the settings hooks, IPC endpoints and connection editor.
export const transcriptionApiSettings = transcriptionApis.flatMap(({ id, base }) => {
    const endpoint = id.toLowerCase();
    return [
        { Base_Name: `${base}AuthKey`, base_endpoint_name: `${endpoint}_auth_key`,
            ui_template_id: "input", logics_template_id: "get_set_delete", default_value: "" },
        { Base_Name: `Selectable${base}ModelList`, base_endpoint_name: `selectable_${endpoint}_model_list`,
            ui_template_id: "list", logics_template_id: "get_list", default_value: [],
            response_transform: "arrayToObject", add_endpoint_run_array: ["from_backend"] },
        { Base_Name: `Selected${base}Model`, base_endpoint_name: `selected_${endpoint}_model`,
            ui_template_id: "select", logics_template_id: "get_set", default_value: "",
            add_endpoint_run_array: ["from_backend"] },
    ].map(setting => ({ Category: "Transcription", ...setting }));
});

export const speechConnectionEndpoints = new Map([
    ["/set/data/custom_whisper_url", "CustomWhisperURL"],
    ...transcriptionApis.flatMap(({ id, base }) =>
        ["set", "delete"].map(verb => [`/${verb}/data/${id.toLowerCase()}_auth_key`, `${base}AuthKey`])),
]);
