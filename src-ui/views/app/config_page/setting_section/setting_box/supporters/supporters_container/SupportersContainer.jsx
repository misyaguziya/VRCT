import { useI18n } from "@useI18n";
import styles from "./SupportersContainer.module.scss";
import { SupportersWrapper } from "./supporters_wrapper/SupportersWrapper";
import { useSupporters } from "@logics_configs";
import { supporters_images_url } from "@ui_configs";
import vrct_supporters_title from "@images/supporters/vrct_supporters_title.png";

export const SupportersContainer = () => {
    const { t } = useI18n();
    const { currentSupportersData } = useSupporters();

    if (currentSupportersData.state === "error")
        return <div>{t("common_error.supporters_unavailable")}</div>;

    if (currentSupportersData.state === "pending" || currentSupportersData.data === null)
        return <div>{t("common.loading")}</div>;

    const supporters_settings = currentSupportersData.data.supporters_settings;
    const last_updated_local_date = new Date(supporters_settings.last_updated_utc_date).toLocaleString();

    return (
        <div className={styles.supporters_container}>
            <div className={styles.vrct_supporters_title_wrapper}>
                <img className={styles.vrct_supporters_title} src={vrct_supporters_title}/>
                <img className={styles.calc_period} src={`${supporters_images_url}/calc_period_label.png`}/>
                <p className={styles.last_updated_local_date}>{`Last updated date: ${last_updated_local_date}`}</p>
            </div>
            <SupportersWrapper />
        </div>
    );
};