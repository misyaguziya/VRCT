const GOOGLE_STOPPED = "common_error.google_transcription_stopped";

export function transcriptionNotice(payload, t) {
    const failure = payload.google_failure;
    if (!failure) return payload.message;

    const message = googleStopMessage(failure, t);
    if (payload.error_code === "CLEANUP_TIMEOUT") {
        return `${message} ${t(`${GOOGLE_STOPPED}.cleanup_timeout`)}`;
    }
    return message;
}

function googleStopMessage(failure, t) {
    const { reason, status } = failure;
    switch (reason) {
        case "http":
            if (Number.isInteger(status) && status >= 100 && status <= 999) {
                return t(`${GOOGLE_STOPPED}.http`, { status });
            }
            break;
        case "timeout":
        case "connection":
        case "redirect":
        case "response":
            return t(`${GOOGLE_STOPPED}.${reason}`);
    }
    return t(`${GOOGLE_STOPPED}.request`);
}
