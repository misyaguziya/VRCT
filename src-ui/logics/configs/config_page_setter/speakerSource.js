const APPLICATION = " [Application]";
const LOOPBACK = " [Loopback]";

export const isSpeakerApp = (id) => Boolean(id?.endsWith(APPLICATION));

export const speakerLabel = (id = "") => id.replace(/ \[(Application|Loopback)\]$/, "");

export const speakerOptions = (list, kind) => Object.fromEntries(
    Object.keys(list ?? {}).filter(id => id.endsWith(kind === "app" ? APPLICATION : LOOPBACK))
        .map(id => [id, speakerLabel(id)])
);
