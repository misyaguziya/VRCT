import { useStore_NotificationStatus } from "@store";
import { useI18n } from "@useI18n";

export const useNotificationStatus = () => {
    const { currentNotificationStatus, updateNotificationStatus } = useStore_NotificationStatus();
    const { t } = useI18n();

    const showNotification = (status, message, options = {}) => {
        updateNotificationStatus({
            status,
            is_open: true,
            category_id: options.category_id ?? null,
            message,
            options,
        });
    };

    const showNotification_Warning = (message, options) => showNotification("warning", message, options);
    const showNotification_Error = (message, options) => showNotification("error", message, options);
    const showNotification_Success = (message, options) => showNotification("success", message, options);

    const showNotification_SaveSuccess = (options = {}) => {
        options = { hide_duration: 1000, to_hide_progress_bar: true, ...options };
        updateNotificationStatus({
            status: "success",
            is_open: true,
            category_id: "save_success",
            message: t("config_page.notifications.save_success"),
            options: options,
        });
    };

    // 前回の実行が終了処理を通らずに終わった (src-tauri/src/backend.rs が、次の起動で 1 回だけ送る)
    const showNotification_UncleanExit = () => showNotification_Warning(t("common_warning.unclean_exit"), { hide_duration: null });

    const closeNotification = () => {
        updateNotificationStatus((prev) => ({
            ...prev.data,
            is_open: false,
        }));
    };

    return {
        currentNotificationStatus,
        updateNotificationStatus,

        showNotification_Warning,
        showNotification_Error,
        showNotification_Success,
        showNotification_SaveSuccess,
        showNotification_UncleanExit,
        closeNotification,
    };
};