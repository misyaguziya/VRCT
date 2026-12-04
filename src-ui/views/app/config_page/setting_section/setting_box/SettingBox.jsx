import { useStore_SelectedConfigTabId } from "@store";

import {
    Device,
    Appearance,
    Translation,
    Transcription,
    Models,
    Others,
    AdvancedSettings,
    Vr,
    Hotkeys,
    Supporters,
    AboutVrct,
    Updater,
    Ocr,
} from "@setting_box";

export const SettingBox = () => {
    const { currentSelectedConfigTabId } = useStore_SelectedConfigTabId();
    switch (currentSelectedConfigTabId.data) {
        case "device":
            return <Device />;
        case "appearance":
            return <Appearance />;
        case "translation":
            return <Translation />;
        case "transcription":
            return <Transcription />;
        case "models":
            return <Models />;
        case "others":
            return <Others />;
        case "vr":
            return <Vr />;
        case "hotkeys":
            return <Hotkeys />;
        case "advanced_settings":
            return <AdvancedSettings />;
        case "updater":
            return <Updater />;
        case "ocr":
            return <Ocr />;
        case "supporters":
            return <Supporters />;
        case "about_vrct":
            return <AboutVrct />;

        default:
            return null;
    }
};
