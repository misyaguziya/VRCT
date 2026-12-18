import { useI18n } from "@useI18n";
import { useState } from "react";
import { ErrorBoundary } from "react-error-boundary";

import CopySvg from "@images/copy.svg?react";
import CheckMarkSvg from "@images/check_mark.svg?react";
import ExternalLinkSvg from "@images/external_link.svg?react";

import { ContactsContainer } from "./contacts_container/ContactsContainer";

import {
    useWindow,
    useUpdateSoftware,
    useIsSoftwareUpdating,
    useSoftwareVersion,
    useComputeMode,
    useCopyToClipboard,
    UPDATE_SOFTWARE_ENDPOINTS,
} from "@logics_common";
import { CloseButton } from "@common_components";

import styles from "./AppErrorBoundary.module.scss";

const VRCT_STATUS_URL = "https://misyaguziya.github.io/VRCT-Docs/docs/faq/#vrct-status";

export const AppErrorBoundary = ({children}) => {
    const [errorInfo, setErrorInfo] = useState(null);

    return (
        <ErrorBoundary
            onError={(error, info) => setErrorInfo(info)}
            fallbackRender={({ error }) => (
                <ErrorContainer error={error} errorInfo={errorInfo} />
            )
        }>
            {children}
        </ErrorBoundary>
    );
};

const ErrorContainer = ({error, errorInfo}) => {
    const { t } = useI18n();
    const { asyncCloseApp } = useWindow();
    const { currentSoftwareVersion } = useSoftwareVersion();
    const { is_copied, copyToClipboard } = useCopyToClipboard({ show_error_notification: false });

    const formatted_stack = error ? formatStackTrace(error.stack) : "Unknown error";
    const app_version = currentSoftwareVersion?.data || "Unknown";

    const error_log_text = [
        `Version: ${app_version}`,
        `Date: ${new Date().toISOString().replace('T', ' ').split('.')[0]}`,
        "",
        "=== Error Stack ===",
        formatted_stack,
        "",
        "=== Component Stack ===",
        errorInfo?.componentStack ? formatStackTrace(errorInfo.componentStack) : "Not available",
    ].join("\n");

    const onCopyErrorLog = () => {
        copyToClipboard(error_log_text);
    };

    return (
        <div className={styles.container}>
            <div className={styles.drag_able_area} data-tauri-drag-region></div>
            <CloseButton variant="active_error" onClick={asyncCloseApp} />
            <div className={styles.wrapper}>
                <p className={styles.error_message}>{t("common_error.restart")}</p>
                <SafeActionButtons />
                {error ?
                    <div className={styles.error_detail_container}>
                        <div className={styles.error_stack_container}>
                            <p className={styles.error_stack}>
                                {error_log_text}
                            </p>
                        </div>
                        <button className={styles.copy_error_message_button} onClick={onCopyErrorLog}>
                            <p className={styles.copy_text}>{t("vr_panel.keyboard.copy")}</p>
                            {is_copied
                                ? <CheckMarkSvg className={styles.check_mark_svg}/>
                                : <CopySvg className={styles.copy_svg}/>
                            }
                        </button>
                    </div>
                : null}
                <ContactsContainer />
            </div>
        </div>
    );
};


const SafeActionButtons = () => {
    try {
        return <ActionButtons />;
    } catch {
        return null;
    }
};

const ActionButtons = () => {
    const { t } = useI18n();
    const { updateSoftware } = useUpdateSoftware();
    const { currentIsSoftwareUpdating, updateIsSoftwareUpdating } = useIsSoftwareUpdating();
    const { currentLatestSoftwareVersionInfo } = useSoftwareVersion();
    const { currentInstalledEdition } = useComputeMode();

    const is_update_available = currentLatestSoftwareVersionInfo?.data?.is_update_available === true;
    const is_updating = currentIsSoftwareUpdating?.data === true;
    // 導入済みの版が分かるまでは更新先を決められない
    const edition = currentInstalledEdition?.data;
    const is_edition_known = Object.hasOwn(UPDATE_SOFTWARE_ENDPOINTS, edition);

    const onClickUpdate = () => {
        try {
            if (updateSoftware(edition)) updateIsSoftwareUpdating(true);
        } catch (e) {
            console.error("[AppErrorBoundary] Update failed:", e);
        }
    };


    return (
        <div className={styles.action_buttons_container}>
            {is_update_available && (
                <button
                    className={styles.update_button}
                    onClick={onClickUpdate}
                    disabled={is_updating || !is_edition_known}
                >
                    {is_updating ? t("main_page.updating") : t("update_modal.install_latest_button")}
                </button>
            )}
            <a
                className={styles.status_link_button}
                href={VRCT_STATUS_URL}
                target="_blank"
                rel="noreferrer"
            >
                <span>{t("common.check_status")}</span>
                <ExternalLinkSvg className={styles.external_link_svg} />
            </a>
        </div>
    );
};

const formatStackTrace = (stack) => {
    if (!stack) return "";
    // フルパスの除去（例として window.location.origin や絶対パス部分を削除）
    const formatted = stack.replace(new RegExp(window.location.origin, "g"), "");

    return formatted;
};