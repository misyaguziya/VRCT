import { useI18n } from "@useI18n";
import { useStore_SelectedConfigTabId } from "@store";
import { useRefreshModelListOnOpen } from "@logics_configs";
import { DropdownMenu } from "../dropdown_menu/DropdownMenu";
import styles from "./ModelSelector.module.scss";

export const OpenModelsTabButton = () => {
    const { t } = useI18n();
    const { updateSelectedConfigTabId } = useStore_SelectedConfigTabId();
    return (
        <button type="button" className={styles.open_models_tab} onClick={() => updateSelectedConfigTabId("models")}>
            {t("config_page.models.open_models_tab")}
            <span aria-hidden="true">→</span>
        </button>
    );
};

export const ModelSelector = ({ dropdown_id, label, weights, selected, selectFunction }) => {
    const { t } = useI18n();
    useRefreshModelListOnOpen();
    const installed = weights.filter(weight => weight.is_downloaded);
    const list = Object.fromEntries(installed.map(({ id }) => [id, id]));
    const downloading = weights.find(weight => weight.is_pending || weight.progress != null);
    const hasModels = installed.length > 0;
    return (
        <div className={styles.controls}>
            {hasModels ? (
                <DropdownMenu dropdown_id={dropdown_id} label={label} state={selected.state} list={list}
                    selected_id={list[selected.data] ?? ""}
                    placeholder={t("config_page.models.select_model")}
                    disabled_ids={installed.filter(weight => weight.is_deleting || weight.awaiting_idle).map(weight => weight.id)}
                    selectFunction={({ selected_id }) => selectFunction(selected_id)} />
            ) : (
                <p>{t("config_page.models.no_models")}</p>
            )}
            {downloading && (
                <p aria-live="polite">{t("config_page.models.downloading_model", {
                    model: downloading.id,
                    progress: downloading.progress == null ? "" : `${Math.round(downloading.progress)}%`,
                })}</p>
            )}
            <OpenModelsTabButton />
        </div>
    );
};
