import { useMemo } from "react";
import { atom, useAtomValue } from "jotai";
import { useI18n } from "@useI18n";
import styles from "./TranslatorSelectorOpenButton.module.scss";
import { TranslatorSelector } from "./translator_selector/TranslatorSelector";
import { dynamicStoreRegistry, useStore_IsOpenedTranslatorSelector } from "@store";
import { useLanguageSettings } from "@logics_main";
import { selectedTranslationModel, translationEngineName } from "@logics_main/translationEngineLabel";
import WarningSvg from "@images/warning.svg?react";

export const TranslatorSelectorOpenButton = () => {
    const { t } = useI18n();
    const {
        currentSelectedYourLanguages,
        currentSelectedTargetLanguages,
        currentSelectedPresetTabNumber,
        currentTranslationEngines,
        currentSelectedTranslationEngines,
    } = useLanguageSettings();
    const preset = currentSelectedPresetTabNumber.data;
    const selectedId = currentSelectedTranslationEngines.data[preset];
    const modelAtom = useMemo(() => atom(get => selectedTranslationModel(
        selectedId, name => get(dynamicStoreRegistry[`Atom_${name}`]).data
    )), [selectedId]);
    const model = useAtomValue(modelAtom);
    const family = translationEngineName(selectedId, t);
    const label = t("main_page.translator");
    const yourLanguage = currentSelectedYourLanguages.data[preset]?.[1];
    const targets = Object.values(currentSelectedTargetLanguages.data[preset] ?? {});
    const sameLanguage = targets.some(target => target.enable
        && target.language === yourLanguage?.language && target.country === yourLanguage?.country);

    const { currentIsOpenedTranslatorSelector, updateIsOpenedTranslatorSelector } = useStore_IsOpenedTranslatorSelector();
    const open = currentIsOpenedTranslatorSelector.data;
    return (
        <div className={styles.container}>
            <button type="button" className={styles.translator_selector_button}
                aria-expanded={open} onClick={() => updateIsOpenedTranslatorSelector(!open)}
                aria-label={[label, family, model?.name].filter(Boolean).join(" · ")}
                title={[family, model?.id, model?.backend].filter(Boolean).join(" · ")}>
                <span className={styles.labels}>
                    <span className={model ? styles.family : styles.name}>{family || label}</span>
                    {model && <span className={styles.name}>{model.name}</span>}
                </span>
                {sameLanguage && <WarningSvg className={styles.warning_svg} aria-hidden="true" />}
                <span className={styles.caret} aria-hidden="true" />
            </button>
            {open && <TranslatorSelector
                selected_id={selectedId}
                translation_engines={currentTranslationEngines.data}
                is_selected_same_language={sameLanguage}
                model={model}
            />}
        </div>
    );
};
