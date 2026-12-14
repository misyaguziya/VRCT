import { useI18n } from "@useI18n";
import { useStore_IsVrctAvailable } from "@store";
import { useNotificationStatus } from "@logics_common";
import { HomepageLinkButton } from "@common_components";

export const useIsVrctAvailable = () => {
    const { currentIsVrctAvailable, updateIsVrctAvailable } = useStore_IsVrctAvailable();
    const { showNotification_Success, showNotification_Error } = useNotificationStatus();

    const handleAiModelsAvailability = (is_ai_models_available) => {
        if (is_ai_models_available === false) {
            updateIsVrctAvailable(false);
            const ErrorComponent = () => {
                const { t } = useI18n();
                return (
                    <div>
                        <p>{t("common_error.models_missing")}</p>
                        <p>{t("common_error.manual_install")}</p>
                        <HomepageLinkButton
                            homepage_link="https://github.com/misyaguziya/VRCT/wiki/Manual-Installation-of-AI-Model-Weights"
                        />
                    </div>
                );
            };
            showNotification_Error(ErrorComponent, { hide_duration: null });
        }
    };

    return {
        currentIsVrctAvailable,
        updateIsVrctAvailable,

        handleAiModelsAvailability,
    };
};