import { useEffect, useMemo, useRef, useState } from "react";
import { useI18n } from "@useI18n";
import { useModels, useRefreshModelListOnOpen, useTranscription, useTranslation } from "@logics_configs";
import { formatModelSize, getInstalledModelBytes, getModelStatus } from "@logics_configs/config_page_setter/modelInventory";
import { filterModels } from "@logics_configs/config_page_setter/modelFilters";
import { createModelLanguageFormatter, getModelLanguages } from "@logics_configs/config_page_setter/modelLanguages";
import { localModelName, localModelSides } from "@logics_configs/config_page_setter/localTranscription";
import { isPlamoModel, offlineModelName } from "@logics_configs/config_page_setter/offlineTranslation";
import translationLanguages from "@root/native/data/translation_settings/languages/languages.yml";
import { EntryWithSaveButton, LabelComponent, RadioButton, SectionLabelComponent } from "../_components";
import { _DownloadButton } from "../_components/_atoms/_download_button/_DownloadButton";
import { TemplatesContainerWrapper } from "../_templates/Templates";
import styles from "./Models.module.scss";

const noSelection = { data: undefined, state: "ok" };
const prefix = "config_page.models";

export const Models = () => {
    const { t, i18n } = useI18n();
    const { catalog, list, cancel, remove, source, saveSource } = useModels();
    const whisper = useTranscription();
    const translation = useTranslation();
    useRefreshModelListOnOpen();
    const [purpose, setPurpose] = useState("recognition");
    const [priority, setPriority] = useState("all");
    const [expandedId, setExpandedId] = useState(null);
    const formatLanguages = useMemo(() => createModelLanguageFormatter(i18n.language, t), [i18n.language, t]);
    const assigned = localModelSides(whisper.currentTranscriptionRoutes.data);
    const weights = {
        whisper: whisper.currentWhisperWeightTypeStatus.data,
        speech: whisper.currentSpeechWeightTypeStatus.data,
        llama: translation.currentLlamaWeightTypeStatus.data,
        ct2: translation.currentCTranslate2WeightTypeStatus.data,
    };
    const { rows, total } = filterModels(weights, catalog, purpose, priority);
    const translationSelection = translation.currentSelectedLlamaModel.data
        ? translation.currentSelectedLlamaModel : translation.currentSelectedCTranslate2WeightType;
    const selected = purpose === "recognition" ? noSelection : translationSelection;

    const startDownload = (kind, id) => {
        const [pending, download] = {
            whisper: [whisper.pendingWhisperWeightTypeStatus, whisper.downloadWhisperWeightTypeStatus],
            speech: [whisper.pendingSpeechWeightTypeStatus, whisper.downloadSpeechWeightTypeStatus],
            llama: [translation.pendingLlamaWeightTypeStatus, translation.downloadLlamaWeightTypeStatus],
            ct2: [translation.pendingCTranslate2WeightTypeStatus, translation.downloadCTranslate2WeightTypeStatus],
        }[kind];
        pending(id);
        download(id);
    };

    return (
        <div className={styles.container}>
            <p className={styles.lead}>{t(`${prefix}.lead`)}</p>
            <div className={styles.filters}>
                <ModelFilter id="model_purpose" options={["recognition", "translation"]} value={purpose} onChange={setPurpose} />
                <ModelFilter id="model_priority" options={["all", "recommended", "light", "quality"]} value={priority} onChange={setPriority} />
            </div>
            <section>
                <div role="status">
                    <SectionLabelComponent label={t(`${prefix}.results_${purpose}`, { count: rows.length, total })} />
                </div>
                {rows.length === 0
                    ? <p className={styles.hint}>{t(`${prefix}.empty_results`)}</p>
                    : priority !== "all" && <p className={styles.hint}>{t(`${prefix}.hint_${priority}`)}</p>}
                <ul className={styles.model_list}>
                    {rows.map(row => (
                        <ModelRow key={row.weight.id} row={row} status={list.find(item => item.id === row.weight.id)}
                            assigned={purpose === "recognition" && assigned[row.weight.id]} selected={selected}
                            formatLanguages={formatLanguages} expanded={expandedId === row.weight.id}
                            toggle={() => setExpandedId(expandedId === row.weight.id ? null : row.weight.id)}
                            startDownload={startDownload} cancel={cancel} remove={remove} />
                    ))}
                </ul>
            </section>
            <p className={styles.total} data-setting-id="total_size">
                {t(`${prefix}.total_size`, { size: formatModelSize(getInstalledModelBytes(list), i18n.language) })}
            </p>
            <ModelSource source={source} saveSource={saveSource} />
        </div>
    );
};

const ModelFilter = ({ id, options, value, onChange }) => {
    const { t } = useI18n();
    const label = t(`${prefix}.${id}.label`);
    return (
        <div className={styles.filter} data-setting-id={id}>
            <span>{label}</span>
            <RadioButton name={id} label={label} checked_variable={{ data: value, state: "ok" }}
                options={options.map(key => ({ id: key, label: t(`${prefix}.${id}.${key}`) }))} selectFunction={onChange} />
        </div>
    );
};

const ModelRow = ({ row, status, assigned, selected, formatLanguages, expanded, toggle, startDownload, cancel, remove }) => {
    const { t, i18n } = useI18n();
    const { weight, model, kind, traits } = row;
    const size = model ? formatModelSize(model.size, i18n.language) : weight.capacity;
    const state = getModelStatus(weight, status, selected.data);
    const name = kind === "whisper" ? localModelName(`whisper:${weight.id}`)
        : kind === "speech" ? localModelName(weight.id) : offlineModelName(weight.id);
    const languages = getModelLanguages(row, translationLanguages);
    const summary = formatLanguages(languages);
    const tag = traits.recommended ? "default_model" : traits.quality ? "model_priority.quality"
        : traits.light ? "model_priority.light" : null;

    return (
        <li className={styles.row}>
            <div className={styles.model_name}>
                {model?.license_url ? (
                    <button type="button" className={styles.model_toggle} aria-expanded={expanded}
                        aria-label={t(`${prefix}.license.for_model`, { model: name })} onClick={toggle}>
                        {name}
                    </button>
                ) : name}
                {isPlamoModel(weight.id) && <span className={styles.license}>Built with PLaMo</span>}
                {model?.license === "CC-BY-NC-4.0" && (
                    <span className={styles.license}>{t(`${prefix}.non_commercial`)}</span>
                )}
                {summary && <span className={styles.languages}>{summary}</span>}
                {tag && <span className={styles.languages}>{t(`${prefix}.${tag}`)}</span>}
                {assigned && (
                    <span className={styles.languages}>{t(`${prefix}.assigned_to`, {
                        sides: assigned.map(side => t(`config_page.transcription.select_transcription_engine.sides.${side}`)).join(", "),
                    })}</span>
                )}
            </div>
            <span className={styles.size}>{size}</span>
            <span className={state === "in_use" ? styles.in_use : styles.status}>{t(`${prefix}.${state}`)}</span>
            <_DownloadButton option={weight} status={status} selected={selected}
                downloadStartFunction={id => startDownload(kind, id)} cancel={cancel} remove={remove} />
            {expanded && model && <ModelLicense model={model} languages={formatLanguages(languages, true)} />}
            {weight.error && <p className={styles.error} role="alert">{t(`${prefix}.${weight.error}`, { size })}</p>}
        </li>
    );
};

const ModelLicense = ({ model, languages }) => {
    const { t } = useI18n();
    const details = model.license_details;
    const hasSources = details?.sources?.length > 0;
    const panel = useRef(null);
    useEffect(() => {
        panel.current?.scrollIntoView({ block: "nearest" });
    }, []);
    return (
        <dl className={styles.license_details} ref={panel}>
            {languages && <>
                <dt>{t(`${prefix}.languages.label`)}</dt>
                <dd>{languages}</dd>
            </>}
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
