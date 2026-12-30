import clsx from "clsx";
import { useI18n } from "@useI18n";
import styles from "./DownloadModelsContainer.module.scss";
import vrct_logo_for_dark_mode from "@images/vrct_logo_for_dark_mode.png";
import vrct_now_downloading from "@images/VRCT_now_downloading.png";
import { offlineModelName } from "@logics_configs/config_page_setter/offlineTranslation";
import { formatModelSize } from "@logics_configs/config_page_setter/modelInventory";

import { useStartupDownload } from "@logics_common";
import {
    useTranslation,
    useTranscription,
    useModels,
} from "@logics_configs";

export const DownloadModelsContainer = () => {
    const { t, i18n } = useI18n();
    const { currentLlamaWeightTypeStatus } = useTranslation();
    const { currentWhisperWeightTypeStatus } = useTranscription();

    const { currentStartupDownloadFailures, currentIsStartupDownloadSlow, openWithoutModels } = useStartupDownload();
    const isSlow = currentIsStartupDownloadSlow.data;
    const { catalog } = useModels();
    const downloadLabel = (model, name) => {
        const bytes = catalog?.find(entry => entry.id === model.id)?.size;
        const size = bytes ? formatModelSize(bytes, i18n.language) : model.capacity;
        return size ? `${name} (${t("common.download_size", { size })})` : name;
    };

    const downloadingLlama = currentLlamaWeightTypeStatus.data.filter(d => d.progress != null);
    const downloadingWhisper = currentWhisperWeightTypeStatus.data.filter(d => d.progress != null);

    if (currentStartupDownloadFailures.data.length > 0) return <DownloadFailed failures={currentStartupDownloadFailures.data} />;
    if (downloadingLlama.length === 0 && downloadingWhisper.length === 0 && !isSlow) return null;

    return (
        <div className={clsx(styles.container, { [styles.is_slow]: isSlow })}>
            <div className={styles.progress_container}>
                {downloadingLlama.map((model) => (
                    <DownloadModelsProgress key={model.id} progress={model.progress} type_label={downloadLabel(model, offlineModelName(model.id))} />
                ))}
                {downloadingWhisper.map((model) => (
                    <DownloadModelsProgress key={model.id} progress={model.progress} type_label={downloadLabel(model, `Whisper ${model.id}`)} />
                ))}
            </div>
            <div className={styles.labels_wrapper}>
                <img src={vrct_logo_for_dark_mode} className={styles.logo_img}/>
                <img
                    src={vrct_now_downloading}
                    className={styles.vrct_now_downloading_img}
                    alt="Now downloading AI models for initialization..."
                />
            </div>
            {isSlow && (
                <button type="button" className={clsx(styles.open_button, styles.slow_button)} onClick={openWithoutModels}>
                    {t("common.startup_download.open_without_models")}
                </button>
            )}
        </div>
    );
};


const DownloadFailed = ({ failures }) => {
    const { t, i18n } = useI18n();
    const { retryStartupDownload, openWithoutModels } = useStartupDownload();
    return (
        <div className={styles.container}>
            <div className={styles.failed}>
                <img src={vrct_logo_for_dark_mode} className={styles.failed_logo_img}/>
                <div className={styles.failures} role="alert">
                    {failures.map(({ weight_type, kind, reason, size }) => (
                        <div key={weight_type}>
                            <p className={styles.failed_model}>{kind === "whisper" ? `Whisper ${weight_type}` : offlineModelName(weight_type)}</p>
                            <p>{t([`config_page.models.error_${reason}`, "config_page.models.error_download"], { size: formatModelSize(size, i18n.language, "ceil") })}</p>
                        </div>
                    ))}
                </div>
                <div className={styles.failed_buttons}>
                    <button type="button" className={styles.open_button} onClick={openWithoutModels}>{t("common.startup_download.open_without_models")}</button>
                    <button type="button" className={styles.retry_button} onClick={retryStartupDownload}>{t("common.startup_download.retry")}</button>
                </div>
            </div>
        </div>
    );
};


const DownloadModelsProgress = (props) => {
    if (props.progress === null) return null;
    const circular_progress = Math.floor(props.progress / 5) * 5;

    const progress_color = generateGradientColor({
        value: circular_progress,
        colorStart: [242, 242, 242], // #f2f2f2
        colorEnd: [72, 164, 149], // #48a495
    });

    return(
        <div className={styles.progress_bar_container}>
            <div className={styles.progress_bar_wrapper}>
                <div
                    className={styles.progress_bar}
                    style={{
                        width: `${props.progress}%`,
                        backgroundColor: progress_color,
                    }}
                />
            </div>
            <p className={styles.progress_label}>{`${props.type_label}: ${Math.round(props.progress)}%`}</p>
        </div>
    );
};


const generateGradientColor = ({ value, colorStart, colorEnd }) => {
    const normalizedValue = Math.max(0, Math.min(100, value)) / 100;
    const interpolatedColor = colorStart.map((start, i) => {
        const end = colorEnd[i];
        return Math.round(start + (end - start) * normalizedValue);
    });
    const hexColor = `#${interpolatedColor.map(val => val.toString(16).padStart(2, '0')).join('')}`;
    return hexColor;
};
