import styles from "./TranslatorSelector.module.scss";
import { useI18n } from "@useI18n";
import { useStore_IsOpenedTranslatorSelector } from "@store";
import { useLanguageSettings } from "@logics_main";
import { translationEngineName } from "@logics_main/translationEngineLabel";
import { isPlamoModel } from "@logics_configs/config_page_setter/offlineTranslation";

export const TranslatorSelector = ({ selected_id, translation_engines, is_selected_same_language, model }) => {
    const { t } = useI18n();
    const { canChangeLanguageSettings, isLanguageSettingsBusy, setSelectedTranslationEngines } = useLanguageSettings();
    const { updateIsOpenedTranslatorSelector } = useStore_IsOpenedTranslatorSelector();

    const selectTranslator = id => {
        if (!canChangeLanguageSettings()) return;
        if (id !== selected_id) setSelectedTranslationEngines(id);
        updateIsOpenedTranslatorSelector(false);
    };

    return (
        <div className={styles.container}>
            <div className={styles.detail}>
                <span>{t("main_page.translator")}</span>
                <strong>{translationEngineName(selected_id, t)}</strong>
                {model && (model.backend
                    ? <span className={styles.model} title={model.backend}>{model.name}</span>
                    : <code>{model.name}</code>)}
                {model?.backend === "llama.cpp" && isPlamoModel(model.id) && <small>Built with PLaMo</small>}
            </div>
            {is_selected_same_language &&
                <p className={styles.is_selected_same_language_text}>
                    {t("main_page.translator_selector.is_selected_same_language", {
                        your_language: t("main_page.your_language"),
                        target_language: t("main_page.target_language"),
                        ctranslate2: translationEngineName("CTranslate2", t),
                    })}
                </p>
            }
            <div className={styles.wrapper}>
                {translation_engines.map(({ id, is_available, is_default }) => (
                    <button key={id} type="button" className={styles.box}
                        aria-pressed={id === selected_id} disabled={!is_available || isLanguageSettingsBusy}
                        onClick={() => selectTranslator(id)}>
                        {translationEngineName(id, t)}
                        {is_default && <span className={styles.label_default}>{t("common.default_label")}</span>}
                    </button>
                ))}
            </div>
        </div>
    );
};
