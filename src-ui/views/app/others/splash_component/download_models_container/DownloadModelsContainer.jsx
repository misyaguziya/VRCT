import { useI18n } from "@useI18n";
import styles from "./DownloadModelsContainer.module.scss";
import vrct_logo_for_dark_mode from "@images/vrct_logo_for_dark_mode.png";
import vrct_now_downloading from "@images/VRCT_now_downloading.png";
import { offlineModelName } from "@logics_configs/config_page_setter/offlineTranslation";
import { formatModelSize } from "@logics_configs/config_page_setter/modelInventory";

import {
    useTranslation,
    useTranscription,
    useModels,
} from "@logics_configs";

export const DownloadModelsContainer = () => {
    const { t, i18n } = useI18n();
    const { currentCTranslate2WeightTypeStatus } = useTranslation();
    const { currentWhisperWeightTypeStatus } = useTranscription();

    const { catalog } = useModels();
    const downloadLabel = (model, name) => {
        const bytes = catalog?.find(entry => entry.id === model.id)?.size;
        const size = bytes ? formatModelSize(bytes, i18n.language) : model.capacity;
        return size ? `${name} (${t("common.download_size", { size })})` : name;
    };

    const downloadingCTranslate2 = currentCTranslate2WeightTypeStatus.data.filter(d => d.progress !== null);
    const downloadingWhisper = currentWhisperWeightTypeStatus.data.filter(d => d.progress !== null);

    if (downloadingCTranslate2.length === 0 && downloadingWhisper.length === 0) return null;

    return (
        <div className={styles.container}>
            <div className={styles.progress_container}>
                {downloadingCTranslate2.map((model) => (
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
