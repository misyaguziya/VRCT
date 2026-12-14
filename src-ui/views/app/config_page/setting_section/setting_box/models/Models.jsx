import { useEffect, useRef, useState } from "react";
import { useI18n } from "@useI18n";
import { useModels, useRefreshModelListOnOpen, useTranscription, useTranslation } from "@logics_configs";
import { formatModelLanguages, formatModelSize, getInstalledModelBytes, getModelStatus } from "@logics_configs/config_page_setter/modelInventory";
import { localModelName, localModelSides } from "@logics_configs/config_page_setter/localTranscription";
import { isPlamoModel, offlineModelName } from "@logics_configs/config_page_setter/offlineTranslation";
import { EntryWithSaveButton, LabelComponent, SectionLabelComponent } from "../_components";
import { _DownloadButton } from "../_components/_atoms/_download_button/_DownloadButton";
import { TemplatesContainerWrapper } from "../_templates/Templates";
import styles from "./Models.module.scss";

// Each side selects its own local AI transcription model. The row's in_use flag marks active models,
// and the routes identify the sides using them.
const noSelection = { data: undefined, state: "ok" };

export const Models = () => {
    const { t, i18n } = useI18n();
    const { catalog, list, cancel, remove, source, saveSource } = useModels();
    const whisper = useTranscription();
    const translation = useTranslation();
    useRefreshModelListOnOpen();
    const [expandedId, setExpandedId] = useState(null);
    const toggleLicense = id => setExpandedId(current => current === id ? null : id);
    const rowProps = { catalog, list, cancel, remove, expandedId, toggleLicense };
    const assigned = Object.fromEntries(Object.entries(localModelSides(whisper.currentTranscriptionRoutes.data))
        .map(([id, sides]) => [id, sides.map(side => t(`config_page.transcription.select_transcription_engine.sides.${side}`))]));

    return (
        <div className={styles.container}>
            <p className={styles.lead}>{t("config_page.models.lead")}</p>
            <ModelSection {...rowProps} settingId="whisper_models"
                weights={whisper.currentWhisperWeightTypeStatus.data} selected={noSelection} assigned={assigned}
                downloadStartFunction={id => {
                    whisper.pendingWhisperWeightTypeStatus(id);
                    whisper.downloadWhisperWeightTypeStatus(id);
                }} />
            <ModelSection {...rowProps} settingId="speech_models"
                weights={whisper.currentSpeechWeightTypeStatus.data} selected={noSelection} assigned={assigned}
                modelName={localModelName}
                downloadStartFunction={id => {
                    whisper.pendingSpeechWeightTypeStatus(id);
                    whisper.downloadSpeechWeightTypeStatus(id);
                }} />
            {/* llama.cpp and CTranslate2 in one list; the one in use is the llama.cpp model when one is selected */}
            <ModelSection {...rowProps} settingId="offline_translation_models"
                weights={[...translation.currentLlamaWeightTypeStatus.data, ...translation.currentCTranslate2WeightTypeStatus.data]}
                selected={translation.currentSelectedLlamaModel.data ? translation.currentSelectedLlamaModel : translation.currentSelectedCTranslate2WeightType}
                downloadStartFunction={id => {
                    if (translation.currentLlamaWeightTypeStatus.data.some(weight => weight.id === id)) {
                        translation.pendingLlamaWeightTypeStatus(id);
                        translation.downloadLlamaWeightTypeStatus(id);
                        return;
                    }
                    translation.pendingCTranslate2WeightTypeStatus(id);
                    translation.downloadCTranslate2WeightTypeStatus(id);
                }} />
            <p className={styles.total} data-setting-id="total_size">
                {t("config_page.models.total_size", { size: formatModelSize(getInstalledModelBytes(list), i18n.language) })}
            </p>
            <ModelSource source={source} saveSource={saveSource} />
        </div>
    );
};

// A row's name: the speech.cpp models use the local model menus' short names (localTranscription's map);
// the other lists keep the names their selectors show, falling back to the id.
const ModelSection = ({ settingId, weights, selected, assigned, modelName = offlineModelName, catalog, list, downloadStartFunction, cancel, remove, expandedId, toggleLicense }) => {
    const { t, i18n } = useI18n();
    const label = t(`config_page.models.${settingId}`);
    return (
        <section data-setting-id={settingId} aria-label={label}>
            <SectionLabelComponent label={label} />
            <ul className={styles.model_list}>
                {weights.map(weight => {
                    const model = catalog.find(item => item.id === weight.id);
                    const status = list.find(item => item.id === weight.id);
                    const size = model ? formatModelSize(model.size, i18n.language) : weight.capacity;
                    const state = getModelStatus(weight, status, selected.data);
                    const name = modelName(weight.id);
                    const expanded = expandedId === weight.id;
                    return (
                        <li key={weight.id} className={styles.row}>
                            <div className={styles.model_name}>
                                {model?.license_url ? (
                                    <button type="button" className={styles.model_toggle} aria-expanded={expanded}
                                        aria-label={t("config_page.models.license.for_model", { model: name })}
                                        onClick={() => toggleLicense(weight.id)}>
                                        {name}
                                    </button>
                                ) : name}
                                {isPlamoModel(weight.id) && <span className={styles.license}>Built with PLaMo</span>}
                                {model?.license === "CC-BY-NC-4.0" && (
                                    <span className={styles.license}>{t("config_page.models.non_commercial")}</span>
                                )}
                                {model?.languages?.length > 0 && (
                                    <span className={styles.languages}>{formatModelLanguages(model.languages, t)}</span>
                                )}
                                {assigned?.[weight.id] && (
                                    <span className={styles.languages}>{t("config_page.models.assigned_to", { sides: assigned[weight.id].join(", ") })}</span>
                                )}
                            </div>
                            <span className={styles.size}>{size}</span>
                            <span className={state === "in_use" ? styles.in_use : styles.status}>
                                {t(`config_page.models.${state}`)}
                            </span>
                            <_DownloadButton option={weight} status={status} selected={selected}
                                downloadStartFunction={downloadStartFunction} cancel={cancel} remove={remove} />
                            {expanded && model && <ModelLicense model={model} />}
                            {weight.error && (
                                <p className={styles.error} role="alert">{t(`config_page.models.${weight.error}`, { size })}</p>
                            )}
                        </li>
                    );
                })}
            </ul>
        </section>
    );
};

const ModelLicense = ({ model }) => {
    const { t } = useI18n();
    const details = model.license_details;
    const hasSources = details?.sources?.length > 0;
    const panel = useRef(null);
    useEffect(() => {
        panel.current?.scrollIntoView({ block: "nearest" });
    }, []);
    return (
        <dl className={styles.license_details} ref={panel}>
            <dt>{t("config_page.models.license.commercial_use")}</dt>
            <dd>{t(`config_page.models.license.usage.${model.commercial_use}`)}</dd>
            <dt>{t("config_page.models.license.name")}</dt>
            <dd>
                {model.license}
                <a href={model.license_url} target="_blank" rel="noreferrer">{t("config_page.models.license.full_text")}</a>
                {model.notice_url && !hasSources && <a href={model.notice_url} target="_blank" rel="noreferrer">{t("config_page.models.license.notice")}</a>}
            </dd>
            <dt>{t("config_page.models.license.author")}</dt>
            <dd>{model.author}</dd>
            {details?.changes && <>
                <dt>{t("config_page.models.license.changes")}</dt>
                <dd>{t(`config_page.models.license.change_text.${details.changes}`)}</dd>
            </>}
            {details?.redistribution && <>
                <dt>{t("config_page.models.license.redistribution")}</dt>
                <dd>{t(`config_page.models.license.redistribution_text.${details.redistribution}`)}</dd>
            </>}
            {hasSources && <>
                <dt>{t("config_page.models.license.sources")}</dt>
                <dd className={styles.source_links}>
                    {details.sources.map(source => <a key={source.url} href={source.url} target="_blank" rel="noreferrer">
                        {t(`config_page.models.license.source_labels.${source.label}`)}
                    </a>)}
                    {model.notice_url && <a href={model.notice_url} target="_blank" rel="noreferrer">NOTICE</a>}
                </dd>
            </>}
        </dl>
    );
};

const ModelSource = ({ source, saveSource }) => {
    const { t } = useI18n();
    const [draft, setDraft] = useState(source.value);
    useEffect(() => {
        if (source.state === "ok") setDraft(source.value);
    }, [source]);

    const busy = source.state === "loading" || source.state === "pending";
    const label = t("config_page.models.hf_endpoint.label");
    return (
        <TemplatesContainerWrapper setting_id="hf_endpoint" label={label}>
            <LabelComponent label={label} desc={t("config_page.models.hf_endpoint.desc")} />
            <div className={styles.source_controls}>
                <EntryWithSaveButton variable={draft} state={busy ? "pending" : "ok"} label={t("config_page.models.hf_endpoint.url")}
                    width="100%" onChangeFunction={setDraft} saveFunction={() => saveSource(draft)} />
                <button type="button" className={styles.mirror} disabled={busy} onClick={() => setDraft("https://hf-mirror.com")}>
                    {t("config_page.models.hf_endpoint.mirror")}
                </button>
                {["source_invalid", "error_request"].includes(source.state) && (
                    <p className={styles.error} role="alert">{t(`config_page.models.${source.state}`)}</p>
                )}
            </div>
        </TemplatesContainerWrapper>
    );
};
