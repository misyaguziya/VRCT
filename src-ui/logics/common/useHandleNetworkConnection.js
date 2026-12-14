import { useI18n } from "@useI18n";
import { useNotificationStatus } from "@logics_common";

export const useHandleNetworkConnection = () => {
    const { i18n } = useI18n();

    const { showNotification_Error } = useNotificationStatus();

    const handleNetworkConnection = (is_network_connected) => {
        if (!is_network_connected) {
            showNotification_Error(i18n.t("common_error.network_unavailable"), {
                hide_duration: 8000,
            });
        }
    };

    return {
        handleNetworkConnection,
    };
};