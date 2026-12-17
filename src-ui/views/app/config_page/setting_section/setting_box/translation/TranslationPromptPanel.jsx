import { useEffect, useId, useState } from "react";
import { useI18n } from "@useI18n";
import { useCopyToClipboard, useNotificationStatus } from "@logics_common";
import styles from "./Translation.module.scss";

export function TranslationPromptPanel({ panelRef, engine, settings, isSaving, save, restoreAfterSendError }) {
    const { t } = useI18n();
    const { copyToClipboard, is_copied } = useCopyToClipboard();
    const { showNotification_Error } = useNotificationStatus();
    const [draft, setDraft] = useState(null);
    const instructionsHintId = useId();
    const { prompt, instructions } = settings;
    const text = draft ?? instructions;
    const label = key => t(`config_page.translation.prompt.${key}`);

    useEffect(() => {
        setDraft(null);
    }, [instructions]);

    const saveInstructions = async () => {
        const sent = await save({ engine, instructions: text.trim() }).catch(() => false);
        if (sent === false) {
            restoreAfterSendError();
            showNotification_Error(label("save_error"));
        }
    };

    return (
        <details ref={panelRef} className={styles.prompt_panel} data-setting-id="prompt">
            <summary>{label("label")}</summary>
            <div className={styles.prompt_content}>
                <label className={styles.prompt_editor}>
                    {label("instructions")}
                    <textarea
                        className={styles.prompt_input}
                        rows={3}
                        placeholder={label("example")}
                        aria-describedby={instructionsHintId}
                        value={text}
                        onChange={event => setDraft(event.target.value)}
                        disabled={isSaving}
                    />
                </label>
                <div className={styles.prompt_footer}>
                    <p id={instructionsHintId} className={styles.desc}>{label("instructions_hint")}</p>
                    <button type="button" className={styles.prompt_save} onClick={saveInstructions}
                        disabled={isSaving || text.trim() === instructions}>
                        {t(isSaving ? "common.loading" : "config_page.common.save_button_label")}
                    </button>
                </div>
                <div className={styles.prompt_heading}>
                    <span>{label("template")}</span>
                    <button type="button" className={styles.prompt_copy} onClick={() => copyToClipboard(prompt)}>
                        {label(is_copied ? "copied" : "copy")}
                    </button>
                </div>
                <pre className={styles.prompt_template} tabIndex={0} aria-label={label("template")}>{prompt}</pre>
            </div>
        </details>
    );
}
