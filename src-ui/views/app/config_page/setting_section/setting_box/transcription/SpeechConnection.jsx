import { useI18n } from "@useI18n";
import { useSaveButtonLogic, useTranscription } from "@logics_configs";
import { AuthKey, DropdownMenu, EntryWithSaveButton, SectionLabelComponent } from "../_components";
import { SettingCard } from "../_components/SettingCard";
import styles from "./Transcription.module.scss";

export const SpeechConnection = ({ provider, label }) => {
    const { t } = useI18n();
    const speech = useTranscription();
    const { id, base } = provider;
    const key = speech[`current${base}AuthKey`];
    const deleteKey = speech[`delete${base}AuthKey`];
    const auth = useSaveButtonLogic({ variable: key.data, state: key.state,
        setFunction: speech[`set${base}AuthKey`], deleteFunction: deleteKey });
    const url = speech.currentCustomWhisperURL;
    const urlEntry = useSaveButtonLogic({ variable: url.data, state: url.state, setFunction: speech.setCustomWhisperURL });
    const list = speech[`currentSelectable${base}ModelList`].data;
    const model = speech[`currentSelected${base}Model`];
    const tr = name => t(`config_page.transcription.select_transcription_engine.${name}`);

    return (
        <div className={styles.connection}>
            <SectionLabelComponent label={t("config_page.transcription.select_transcription_engine.connection", { engine: label })} />
            {id === "Custom_Whisper" && (
                <SettingCard label={tr("server_url")} desc={tr("server_url_desc")} id="custom_whisper_url">
                    <EntryWithSaveButton {...urlEntry} state={url.state} width="100%" label={tr("server_url")} />
                </SettingCard>
            )}
            <SettingCard label={tr("api_key")} desc={tr(`key_hint.${id}`)} id={`${id.toLowerCase()}_auth_key`}>
                <AuthKey {...auth} state={key.state} type="password" width="100%" label={tr("api_key")} />
                <button className={styles.action} disabled={!key.data || key.state === "pending"} onClick={() => deleteKey()}>
                    {t("config_page.models.delete")}
                </button>
            </SettingCard>
            <SettingCard label={tr("api_model")} desc={tr("api_model_desc")} id={`selected_${id.toLowerCase()}_model`}>
                <DropdownMenu label={tr("api_model")} dropdown_id={`select_${id}_model`}
                    selected_id={model.data || t("config_page.common.correct_auth_key_required")}
                    list={list} state={model.state} is_disabled={!Object.keys(list).length}
                    selectFunction={({ selected_id }) => speech[`setSelected${base}Model`](selected_id)} />
            </SettingCard>
            <p className={styles.warning}>{tr("api_warning")}</p>
        </div>
    );
};
