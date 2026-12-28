export function transcriptionNotice(payload, t) {
    const failure = payload.google_failure;
    if (!failure) return payload.message;

    const key = "common_error.google_transcription_stopped";
    const { reason, status } = failure;
    switch (reason) {
        case "http":
            if (Number.isInteger(status) && status >= 100 && status <= 999) {
                return t(`${key}.http`, { status });
            }
            break;
        case "timeout":
        case "connection":
        case "response":
            return t(`${key}.${reason}`);
    }
    return t(`${key}.request`);
}
