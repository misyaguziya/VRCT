import { useI18n } from "@useI18n";
import { CircularProgress } from "@common_components";
import styles from "./_DownloadButton.module.scss";

export const DownloadProgress = ({ id, progress, onCancel }) => {
    const { t } = useI18n();
    return (
        <div className={styles.download_container} role="group" aria-label={id} aria-busy="true">
            <div className={styles.progress_wrapper}>
                <CircularProgress
                    aria-label={id}
                    aria-valuenow={progress == null ? undefined : Math.round(progress)}
                    variant={progress == null || progress === 100 ? "indeterminate" : "determinate"}
                    value={progress == null ? undefined : Math.floor(progress / 10) * 10}
                    size="3rem"
                    sx={{ color: progress == null ? "var(--dark_600_color)" : "var(--primary_300_color)" }}
                />
                {progress != null && <p className={styles.progress_label}>{Math.round(progress)}%</p>}
            </div>
            <button type="button" className={styles.download_button} onClick={onCancel}>
                {t("config_page.models.cancel")}
            </button>
        </div>
    );
};

export const _DownloadButton = ({ option, status, selected, downloadStartFunction, cancel, remove, needsConsent }) => {
    const { t } = useI18n();
    const { id, progress } = option;
    const busy = option.awaiting_idle || option.is_deleting;
    const inUse = status?.in_use || selected.data === id;

    if (!busy && (progress != null || option.is_pending)) {
        return <DownloadProgress id={id} progress={progress} onCancel={() => cancel(id)} />;
    }

    const renderContent = () => {
        if (busy) {
            return <CircularProgress aria-label={id} size="3rem" sx={{ color: "var(--dark_600_color)" }} />;
        }

        return (
            <>
                {!option.is_downloaded && !needsConsent && (
                    <button type="button" className={`${styles.download_button} ${styles.primary}`} onClick={() => downloadStartFunction(id)}>
                        {t(status?.partial ? "config_page.models.resume" : "config_page.common.model_download_button_label")}
                    </button>
                )}
                {(option.is_downloaded || status?.partial) && (
                    <span title={inUse ? t("config_page.models.error_in_use") : undefined} tabIndex={inUse ? 0 : undefined}>
                        <button type="button" className={styles.download_button} disabled={!status || inUse || selected.state === "pending"}
                            onClick={() => remove(id)}>
                            {t("config_page.models.delete")}
                        </button>
                    </span>
                )}
            </>
        );
    };

    return <div className={styles.download_container} role="group" aria-label={id} aria-busy={Boolean(busy)}>{renderContent()}</div>;
};
