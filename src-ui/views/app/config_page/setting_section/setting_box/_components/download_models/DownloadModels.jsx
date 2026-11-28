import { useEffect } from "react";
import { useI18n } from "@useI18n";
import { useIsOpenedConfigPage } from "@logics_common";
import { useModels } from "@logics_configs";
import { formatModelSize } from "@logics_configs/config_page_setter/modelInventory";
import { useStore_SelectedConfigTabId } from "@store";
import { RadioButton } from "../index";
import styles from "./DownloadModels.module.scss";
import { _DownloadButton } from "../_atoms/_download_button/_DownloadButton";

export const DownloadModels = (props) => {
    const { t, i18n } = useI18n();
    const { catalog, list, cancel, remove, refresh } = useModels();
    const { currentIsOpenedConfigPage } = useIsOpenedConfigPage();
    const { updateSelectedConfigTabId } = useStore_SelectedConfigTabId();
    useEffect(() => {
        if (currentIsOpenedConfigPage.data) refresh();
    }, [currentIsOpenedConfigPage.data, props.checked_variable.data]);

    const options = props.options.map(item => {
        const model = catalog.find(row => row.id === item.id);
        return {
            ...item,
            status: list.find(row => row.id === item.id),
            disabled: !item.is_downloaded || item.is_deleting || item.awaiting_idle,
            tag: model?.license === "CC-BY-NC-4.0" && t("config_page.models.non_commercial", { license: model.license }),
            errorMessage: item.error && t(`config_page.models.${item.error}`, {
                size: model ? formatModelSize(model.size, i18n.language) : item.capacity,
            }),
        };
    });

    return (
        <div className={styles.container}>
            <RadioButton
                {...props}
                options={options}
                column={true}
                ChildComponent={_DownloadButton}
                cancel={cancel}
                remove={remove}
            />
            <p className={styles.hint}>
                {t("config_page.models.source_hint")}{" "}
                <button className={styles.link} onClick={() => updateSelectedConfigTabId("advanced_settings")}>
                    {t("config_page.side_menu_labels.advanced_settings")}
                </button>
            </p>
        </div>
    );
};
