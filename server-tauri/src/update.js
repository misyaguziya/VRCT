// The update banner, as VRCT-TTS's UpdateBanner (update.rs): checked once a start; "later" hides it until the next start

/// What the banner shows: null for nothing (no newer version, the check failed, or "later"), otherwise
/// its line, whether its buttons show, the download's progress and the install's error
export function updateBanner({ info, hidden, installing, progress, error }) {
    if (!info || hidden) return null;
    return {
        text: installing ? ["update_installing"] : ["update_available", { version: info.version }],
        actions: !installing,
        progress: installing && progress?.total > 0 ? progress : null,
        error: error ? String(error) : null,
    };
}
