import { useAppearance } from "@logics_configs";
import { useI18n } from "@useI18n";
import clsx from "clsx";
import styles from "./StartUpProgressContainer.module.scss";

import { useInitProgress } from "@logics_common";
import chat_white_square from "@images/chato_white_square.png";
import vrct_explanation from "@images/vrchat_chatbox_trasnlator_transcription.png";

export const StartUpProgressContainer = () => {
    const { t } = useI18n();
    const { currentUiLanguage } = useAppearance();
    const { currentInitProgress } = useInitProgress();

    const progress = currentInitProgress.data;
    return (
        <div className={styles.container}>
            <div className={styles.progress_bar_wrapper}>
                {[...Array(4)].map((_, index) => (
                    <div
                        key={index}
                        className={clsx(styles.progress_bar, {
                            [styles.progressed]: index < progress && progress !== 0,
                        })}
                    >
                        {index === 3
                            ?
                            <div className={styles.chato_box}>
                            <img src={chat_white_square} className={styles.chato_img}/>
                            </div>
                            : null
                        }
                    </div>
                ))}
            </div>
            <div className={styles.labels_wrapper}>
                {currentUiLanguage.state === "ok" &&
                    <p className={styles.starting_label}>{t("common.starting", { lng: currentUiLanguage.data })}</p>}
                <img src={vrct_explanation} className={styles.vrct_explanation_img}/>
            </div>
        </div>
    );
};
