import { Fragment, useEffect, useLayoutEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { getVersion } from "@tauri-apps/api/app";
import { listen } from "@tauri-apps/api/event";
import { LANGUAGES, initialLanguage, translator } from "./i18n.js";
import languageCodes from "../../native/data/language_names.json";
import logo from "./assets/logo.svg";
import { PRIORITIES, ct2Label, filterModels } from "./models.js";
import { TOUR, placePopup, tourMove } from "./tour.js";
import { updateBanner } from "./update.js";
import { ArrowLeftIcon, ConfigurationIcon, OpenFolderIcon, TuneIcon } from "./icons.jsx";

const mb = (bytes) => `${Math.round(bytes / 1048576).toLocaleString()} MB`;
const LOCAL = "127.0.0.1";
const ALL = "0.0.0.0";
const loopback = (host) => host.startsWith("127.") || host === "::1";
const urlHost = (host) => (host.includes(":") ? `[${host}]` : host);

/// VRCT-TTS's useNavigationMotion: only the panel that comes in moves (from the side it lies on), and
/// moving again cancels the last animation
const useNavigationMotion = (position, axis = "x") => {
    const panel = useRef(null);
    const previous = useRef(position);

    useLayoutEffect(() => {
        const from = previous.current;
        previous.current = position;
        if (from === position || !panel.current || window.matchMedia("(prefers-reduced-motion: reduce)").matches) return;

        const vertical = axis === "y";
        const offset = Math.sign(position - from) * (vertical ? 8 : 16);
        const animation = panel.current.animate([
            { opacity: 0.55, transform: vertical ? `translateY(${offset}px)` : `translateX(${offset}px)` },
            { opacity: 1, transform: "none" },
        ], { duration: vertical ? 150 : 180, easing: "cubic-bezier(0.2, 0.8, 0.2, 1)" });
        return () => animation.cancel();
    }, [position, axis]);

    return panel;
};
const portOk = (port) => /^\d+$/.test(port) && Number(port) >= 1 && Number(port) <= 65535;

/// A transcription language ("Japanese") in the screen's language
function languageName(name, language) {
    const code = languageCodes[name];
    try {
        return code ? new Intl.DisplayNames([language], { type: "language" }).of(code) : name;
    } catch {
        return name;
    }
}

/// The server's errors (English, from vrct-server) in the screen's language
function explain(message, t) {
    const m = String(message);
    const host = m.match(/^host must be .*, not (.+)$/);
    if (host) return t("err_host", { host: host[1] });
    const listen = m.match(/^listen on (.+):(\d+): (.*)$/s);
    if (listen) {
        const [, host, port, why] = listen;
        if (why.includes("os error 10048")) return t("err_port_used", { port });
        if (why.includes("os error 10013")) return t("err_port_denied", { port });
        if (why.includes("os error 10049")) return t("err_host_gone", { host });
        return t("err_listen", { host, port, why });
    }
    if (/ is still answering a request/.test(m)) return t("err_delete_busy");
    if (/^delete .*: /s.test(m)) return t("err_delete");
    return t("err_other", { why: m });
}

const downloadedAny = (status) => status.models.some((m) => m.download.state === "downloaded");

/// The badge's words and color: running is green once there is a model VRCT can choose and none failed
function serverState(status) {
    if (!status.running) return ["stopped", ""];
    if (!downloadedAny(status)) return ["running_no_models", "warning"];
    const states = [status.asr.state, status.mt.state];
    if (states.includes("failed")) return ["running_failed", "error"];
    const loading = [status.asr, status.mt].filter((f) => f.state === "starting").map((f) => f.model);
    if (loading.length) return ["running_loading", "warning", { model: loading.join(", ") }];
    return ["running", "on"];
}

function CopyButton({ value, t }) {
    const [done, setDone] = useState(false);
    const copy = async () => {
        await navigator.clipboard.writeText(value);
        setDone(true);
        setTimeout(() => setDone(false), 1500);
    };
    return <button className="button small" onClick={copy}>{done ? t("copied") : t("copy")}</button>;
}

function Section({ title, children }) {
    return (
        <section>
            <div className="section_label"><h2>{title}</h2><div className="section_line" /></div>
            {children}
        </section>
    );
}

function Card({ label, desc, descClass = "", children, stack = false, tour }) {
    return (
        <div className={`card ${stack ? "stack" : ""}`} data-tour={tour}>
            {(label || desc) && (
                <div className="label_component">
                    {label && <span className="label">{label}</span>}
                    {desc && <span className={`desc ${descClass}`}>{desc}</span>}
                </div>
            )}
            {children}
        </div>
    );
}

/// The first-use guide (tour.js): the page dimmed around the step's part (as VRCT's modal dims the page), a ring
/// on it and a popup beside it with skip and next / done. The dimmed parts take the clicks, the part itself
/// stays usable (the start button, a model's download). Placed again every frame: the part moves with the
/// page's motion, scrolling and the window's size.
function Tour({ index, onNext, onSkip, t }) {
    const { key } = TOUR[index];
    const popup = useRef(null);
    const next = useRef(null);
    const [place, setPlace] = useState(null);
    useEffect(() => {
        document.querySelector(`[data-tour="${key}"]`)?.scrollIntoView({ block: "nearest" });
        next.current?.focus();
    }, [key]);
    useEffect(() => {
        let frame, scrolled = 0;
        const measure = () => {
            // CSS zoom on the page (the text size) scales the rects but not the px set here
            const z = document.documentElement.currentCSSZoom || 1;
            const scale = (r) => r && { left: r.left / z, top: r.top / z, right: r.right / z, bottom: r.bottom / z };
            const view = { width: document.documentElement.clientWidth / z, height: document.documentElement.clientHeight / z };
            const element = document.querySelector(`[data-tour="${key}"]`);
            const pad = 4;
            const r = scale(element?.getBoundingClientRect());
            const ring = r && { left: r.left - pad, top: r.top - pad, right: r.right + pad, bottom: r.bottom + pad };
            const b = popup.current?.getBoundingClientRect();
            const p = placePopup(ring, { width: (b?.width ?? 0) / z, height: (b?.height ?? 0) / z }, view);
            // no room beside the part where it is: bring it to the top of its page for the room under it, then
            // to the bottom for the room over it (once each)
            if (p.side === "over" && b && scrolled < 2) {
                element.scrollIntoView({ block: scrolled++ ? "end" : "start" });
            }
            const value = JSON.stringify({ ring, p, view });
            setPlace((old) => (old?.value === value ? old : { value, ring, p, view }));
            frame = requestAnimationFrame(measure);
        };
        measure();
        return () => cancelAnimationFrame(frame);
    }, [key]);
    const ring = place?.ring;
    const view = place?.view ?? { width: 0, height: 0 };
    const shade = ring ? [
        { left: 0, top: 0, width: view.width, height: Math.max(0, ring.top) },
        { left: 0, top: ring.bottom, width: view.width, height: Math.max(0, view.height - ring.bottom) },
        { left: 0, top: ring.top, width: Math.max(0, ring.left), height: ring.bottom - ring.top },
        { left: ring.right, top: ring.top, width: Math.max(0, view.width - ring.right), height: ring.bottom - ring.top },
    ] : [{ left: 0, top: 0, width: view.width, height: view.height }];
    const last = index === TOUR.length - 1;
    return (
        <div className="tour">
            {shade.map((s, i) => <div key={i} className="tour_shade" style={s} />)}
            {ring && <div className="tour_ring" style={{ left: ring.left, top: ring.top, width: ring.right - ring.left, height: ring.bottom - ring.top }} />}
            <div className="tour_box" ref={popup} role="dialog" aria-labelledby="tour_title" aria-describedby="tour_body"
                 style={{ left: place?.p.left ?? 0, top: place?.p.top ?? 0, visibility: place ? "visible" : "hidden" }}>
                <div className="tour_head">
                    <h3 id="tour_title">{t(`tour_${key}_title`)}</h3>
                    <span className="tour_count">{t("tour_count", { n: index + 1, total: TOUR.length })}</span>
                </div>
                <p id="tour_body" className="desc">{t(`tour_${key}`)}</p>
                <div className="modal_buttons">
                    <button className="button" onClick={onSkip}>{t("tour_skip")}</button>
                    <button className="button primary" ref={next} onClick={onNext}>{t(last ? "tour_done" : "tour_next")}</button>
                </div>
            </div>
        </div>
    );
}

/// The listen address (127.0.0.1, this PC's LAN addresses, 0.0.0.0, or one typed in) and the port, saved together
function ListenCard({ status, save, t }) {
    const config = status.config;
    const listed = [LOCAL, ...status.addresses, ALL];
    const [host, setHost] = useState(config.host);
    const [manual, setManual] = useState(!listed.includes(config.host));
    const [port, setPort] = useState(String(config.port));
    useEffect(() => setHost(config.host), [config.host]);
    useEffect(() => setPort(String(config.port)), [config.port]);
    const label = (h, i) => (h === LOCAL ? t("host_local") : h === ALL ? t("host_all") : t(i === 1 ? "host_lan_main" : "host_lan", { ip: h }));
    const choose = (value) => {
        setManual(value === "manual");
        if (value !== "manual") setHost(value);
    };
    const changed = host !== config.host || port !== String(config.port);
    const lan = !loopback(host);
    const desc = (
        <>
            {lan ? <span className="warning">{t("lan_note")} {t("firewall_note")}</span> : t("host_desc")}
            {!portOk(port) && <span className="error">{"\n"}{t("port_range")}</span>}
        </>
    );
    return (
        <Card label={t("listen")} desc={desc}>
            <div className="control" data-tour="listen">
                <select className="wide" aria-label={t("host")} value={manual ? "manual" : host} onChange={(e) => choose(e.target.value)}>
                    {listed.map((h, i) => <option key={h} value={h}>{label(h, i)}</option>)}
                    <option value="manual">{t("host_manual")}</option>
                </select>
                {manual && (
                    <input className="entry host" aria-label={t("host_manual")} value={host} placeholder="192.168.0.10"
                           onChange={(e) => setHost(e.target.value.trim())} />
                )}
                <label className="inline_label">
                    <span>{t("port")}</span>
                    <input className="entry port" inputMode="numeric" value={port} onChange={(e) => setPort(e.target.value.replace(/\D/g, ""))} />
                </label>
                <button className="button primary" disabled={!changed || !host || !portOk(port)} onClick={() => save({ host: host === config.host ? null : host, port: port === String(config.port) ? null : Number(port) })}>
                    {status.running ? t("save_restart") : t("save")}
                </button>
            </div>
        </Card>
    );
}

/// VRCT's CircularProgress (MUI) as the models tab shows it: 3rem, in steps of 10 %, the percent inside;
/// without a value it turns (deleting)
function Progress({ value }) {
    const r = 13, length = 2 * Math.PI * r;
    if (value == null) {
        return (
            <span className="progress_ring busy" role="progressbar">
                <svg viewBox="0 0 30 30"><circle cx="15" cy="15" r={r} strokeDasharray={`${length / 4} ${length}`} /></svg>
            </span>
        );
    }
    return (
        <span className="progress_ring" role="progressbar" aria-valuenow={Math.round(value * 100)} aria-valuemin={0} aria-valuemax={100}>
            <svg viewBox="0 0 30 30"><circle cx="15" cy="15" r={r} strokeDasharray={`${(Math.floor(value * 10) / 10) * length} ${length}`} /></svg>
            <span className="progress_label">{Math.round(value * 100)}%</span>
        </span>
    );
}

/// One model, as a row of VRCT's models tab: the name, the size, the state, download / cancel / delete
/// VRCT's language summary (modelLanguages.js createModelLanguageFormatter): the screen's language,
/// English and Japanese first, then "A・B and N more", or every name for the details
function formatLanguages({ source, target }, language, t, full = false) {
    const group = (names) => {
        if (!names.length) return "";
        const preferred = [language, "en", "ja"].map((code) => names.find((name) => languageCodes[name] === code));
        const ordered = [...new Set([...preferred.filter(Boolean), ...names])].map((name) => languageName(name, language));
        const separator = t("models.languages.separator");
        if (full) return ordered.join(separator);
        const names2 = ordered.slice(0, 2).join(separator);
        if (ordered.length === 1) return t("models.languages.only", { names: names2 });
        if (ordered.length === 2) return names2;
        return t("models.languages.more", { names: names2, count: ordered.length - 2 });
    };
    const input = group(source);
    return target ? t("models.languages.directions", { input, output: group(target) }) : input;
}

/// A link of the license details, opened in the browser
function LicenseLink({ url, children }) {
    return <a href={url} onClick={(e) => { e.preventDefault(); invoke("open_link", { url }).catch(() => {}); }}>{children}</a>;
}

/// The languages and license of a model (VRCT's ModelLicense)
function ModelLicense({ model, languages, t }) {
    const details = model.license_details;
    const hasSources = details?.sources?.length > 0;
    const panel = useRef(null);
    useEffect(() => {
        panel.current?.scrollIntoView({ block: "nearest" });
    }, []);
    return (
        <dl className="license_details" ref={panel}>
            {languages && <>
                <dt>{t("models.languages.label")}</dt>
                <dd>{languages}</dd>
            </>}
            <dt>{t("models.license.commercial_use")}</dt>
            <dd>{t(`models.license.usage.${model.commercial_use}`)}</dd>
            <dt>{t("models.license.name")}</dt>
            <dd>
                {model.license}
                <LicenseLink url={model.license_url}>{t("models.license.full_text")}</LicenseLink>
                {model.notice_url && !hasSources && <LicenseLink url={model.notice_url}>{t("models.license.notice")}</LicenseLink>}
            </dd>
            <dt>{t("models.license.author")}</dt>
            <dd>{model.author}</dd>
            {details?.changes && <>
                <dt>{t("models.license.changes")}</dt>
                <dd>{t(`models.license.change_text.${details.changes}`)}</dd>
            </>}
            {details?.redistribution && <>
                <dt>{t("models.license.redistribution")}</dt>
                <dd>{t(`models.license.redistribution_text.${details.redistribution}`)}</dd>
            </>}
            {hasSources && <>
                <dt>{t("models.license.sources")}</dt>
                <dd className="source_links">
                    {details.sources.map((source) => (
                        <LicenseLink key={source.url} url={source.url}>{t(`models.license.source_labels.${source.label}`)}</LicenseLink>
                    ))}
                    {model.notice_url && <LicenseLink url={model.notice_url}>NOTICE</LicenseLink>}
                </dd>
            </>}
        </dl>
    );
}

function ModelRow({ row, inUse, device, askDelete, expanded, toggle, t, language, tour }) {
    const { model, tag } = row;
    const download = model.download;
    const state = download.state === "downloaded" ? (inUse ? "in_use" : "downloaded")
        : ["downloading", "deleting"].includes(download.state) ? download.state : "not_downloaded";
    const languages = { source: model.languages, target: model.target_languages ?? undefined };
    return (
        <li className="model_row" data-tour={tour}>
            <div className="model_name">
                <button type="button" className="model_toggle" aria-expanded={expanded}
                        aria-label={t("models.license.for_model", { model: model.id })} onClick={toggle}>
                    {model.id}
                </button>
                {model.id.startsWith("plamo-") && <span className="license_tag">Built with PLaMo</span>}
                {model.license === "CC-BY-NC-4.0" && <span className="license_tag">{t("models.non_commercial")}</span>}
                {device && <span className="languages">{t(device)}</span>}
                <span className="languages">{formatLanguages(languages, language, t)}</span>
                {tag && <span className="languages">{t(tag)}</span>}
            </div>
            <span className="model_size">{mb(model.size)}</span>
            <span className={state === "in_use" ? "in_use" : "model_status"}>{t(`model_${state}`)}</span>
            <span className="download_container" role="group" aria-label={model.id}>
                {download.state === "downloading" ? (
                    <>
                        <Progress value={download.progress} />
                        <button className="download_button" onClick={() => invoke("cancel_download", { id: model.id })}>{t("cancel")}</button>
                    </>
                ) : download.state === "deleting" ? (
                    <Progress value={null} />
                ) : download.state === "downloaded" ? (
                    <button className="download_button" onClick={() => askDelete(model, inUse)}>{t("delete")}</button>
                ) : (
                    <button className="download_button primary" onClick={() => invoke("download", { id: model.id })}>{t("download")}</button>
                )}
            </span>
            {expanded && <ModelLicense model={model} languages={formatLanguages(languages, language, t, true)} t={t} />}
            {download.state === "failed" && <p className="model_error" role="alert">{t("dl_failed", { r: download.reason })}</p>}
        </li>
    );
}

/// The models of one feature (VRCT's models tab: a section label, then the rows). The one loaded is "in use".
function ModelList({ kind, status, priority, expandedId, setExpandedId, askDelete, t, language }) {
    const feature = status[kind];
    const loaded = ["ready", "starting"].includes(feature.state) ? feature.model : null;
    const rows = filterModels(status.models.filter((m) => m.kind === kind), priority);
    return (
        <Section title={t(kind === "asr" ? "transcription" : "translation")}>
            {rows.length === 0 ? <p className="hint">{t("models.empty_results")}</p> : (
                <ul className="model_list" aria-label={t(kind === "asr" ? "transcription" : "translation")}>
                    {rows.map((row, i) => (
                        <ModelRow key={row.model.id} tour={kind === "asr" && i === 0 ? "download" : undefined} row={row} inUse={row.model.id === loaded} device={ct2Label(row.model, status, kind)}
                                  askDelete={askDelete} t={t} language={language}
                                  expanded={expandedId === row.model.id}
                                  toggle={() => setExpandedId(expandedId === row.model.id ? null : row.model.id)} />
                    ))}
                </ul>
            )}
        </Section>
    );
}

/// VRCT's "Priority" radio buttons over the lists
function PriorityFilter({ value, onChange, t }) {
    const label = t("models.model_priority.label");
    return (
        <div className="filter">
            <span>{label}</span>
            <div className="radios" role="radiogroup" aria-label={label}>
                {PRIORITIES.map((p) => (
                    <label key={p} className="radio">
                        <input type="radio" name="model_priority" checked={value === p} onChange={() => onChange(p)} />
                        {t(`models.model_priority.${p}`)}
                    </label>
                ))}
            </div>
        </div>
    );
}

/// The confirmation before a deletion, as VRCT's modal (ModalController): the page dimmed behind a box
function ConfirmDelete({ target, onCancel, onDelete, t }) {
    useEffect(() => {
        const key = (e) => e.key === "Escape" && onCancel();
        window.addEventListener("keydown", key);
        return () => window.removeEventListener("keydown", key);
    }, [onCancel]);
    const { model, inUse } = target;
    return (
        <div className="modal" role="dialog" aria-modal="true" aria-labelledby="delete_title">
            <div className="modal_bg" onClick={onCancel} />
            <div className="modal_box">
                <h3 id="delete_title">{t("delete_title", { model: model.id })}</h3>
                <p className="desc">{t("delete_body", { size: mb(model.size) })}</p>
                {inUse && <p className="desc warning">{t(target.part ? "gpu_part_delete_in_use" : "delete_in_use")}</p>}
                <div className="modal_buttons">
                    <button className="button" autoFocus onClick={onCancel}>{t("keep")}</button>
                    <button className="button danger" onClick={onDelete}>{t("delete")}</button>
                </div>
            </div>
        </div>
    );
}

/// The settings page's tabs (VRCT's config page side menu)
const TABS = [["models", OpenFolderIcon], ["processing", TuneIcon]];

/// A GPU part of CTranslate2 (NVIDIA / AMD): downloaded here when wanted (not in the installer), as a model row
function GpuPart({ part, askDelete, t }) {
    const download = part.download;
    const vendor = part.id === "amd" ? "AMD" : "NVIDIA";
    const label = t(`gpu_part_${part.id}`);
    const desc = <>{t(`gpu_part_desc_${part.id}`)}{"\n"}<span className={part.reason === "on_gpu" ? "" : "warning"}>{t(`ct2_${part.reason}`, { gpu: vendor })}</span>
        {part.licenses.map(([key, url]) => <Fragment key={key}>{" "}<LicenseLink url={url}>{t(key)}</LicenseLink></Fragment>)}</>;
    return (
        <Card label={label} desc={desc}>
            <div className="control">
                <span className="model_size">{t("gpu_part_size", { download: mb(part.size), disk: mb(part.disk_size) })}</span>
                <span className="model_status">{t(`model_${download.state === "downloaded" ? "downloaded" : ["downloading", "deleting"].includes(download.state) ? download.state : "not_downloaded"}`)}</span>
                <span className="download_container" role="group" aria-label={label}>
                    {download.state === "downloading" ? (
                        <>
                            <Progress value={download.progress} />
                            <button className="download_button" onClick={() => invoke("cancel_download", { id: part.id })}>{t("cancel")}</button>
                        </>
                    ) : download.state === "deleting" ? (
                        <Progress value={null} />
                    ) : download.state === "downloaded" ? (
                        <button className="download_button" onClick={() => askDelete(part)}>{t("delete")}</button>
                    ) : (
                        <button className="download_button primary" onClick={() => invoke("download_gpu_part", { id: part.id })}>{t("download")}</button>
                    )}
                </span>
                {download.state === "failed" && <p className="model_error" role="alert">{t("dl_failed", { r: download.reason })}</p>}
            </div>
        </Card>
    );
}

/// What the server does with the models: the device, and the language when VRCT sends none
function Processing({ status, save, run, askDeletePart, t, language }) {
    const config = status.config;
    // the languages of the multi-language models (a one-language model always hears its own)
    const languages = [...new Set(status.models.filter((m) => m.kind === "asr" && m.languages.length > 1).flatMap((m) => m.languages))]
        .sort((a, b) => languageName(a, language).localeCompare(languageName(b, language), language));
    return (
        <>
            <Card label={t("device")} desc={t("device_note")}>
                <div className="control radios">
                    {["auto", "cpu"].map((d) => (
                        <label key={d} className="radio">
                            <input type="radio" name="device" checked={config.device === d} onChange={() => save({ device: d })} />
                            {t(d === "auto" ? "gpu" : "cpu")}
                        </label>
                    ))}
                </div>
            </Card>
            {status.gpu.parts.map((part) => <GpuPart key={part.id} part={part} askDelete={askDeletePart} t={t} />)}
            <Card label={t("asr_language")} desc={t("asr_language_desc")}>
                <div className="control">
                    <select value={config.asr_language} aria-label={t("asr_language")} onChange={(e) => save({ asr_language: e.target.value })}>
                        {languages.map((l) => <option key={l} value={l}>{languageName(l, language)}</option>)}
                    </select>
                </div>
            </Card>
            {config.steps_hidden && (
                <button className="text_button" onClick={() => run("set_steps_shown", { shown: true })}>{t("steps_show_again")}</button>
            )}
        </>
    );
}

// the update is checked once a start; "later" holds until the next start
let updateCheck;
let updateLater = false;

/// VRCT-TTS's UpdateBanner: a newer version, and on "update now" the download, the SHA-256 check, the
/// installer and the restart (update.rs)
function UpdateBanner({ t }) {
    const [info, setInfo] = useState(null);
    const [hidden, setHidden] = useState(updateLater);
    const [installing, setInstalling] = useState(false);
    const [progress, setProgress] = useState(null);
    const [error, setError] = useState(null);
    useEffect(() => {
        // a failed check (offline, GitHub's limit) is not shown
        (updateCheck ??= invoke("check_update").catch((e) => (console.warn("update check:", e), null))).then(setInfo);
        const off = listen("update_progress", (e) => setProgress(e.payload));
        return () => { off.then((f) => f()); };
    }, []);
    const banner = updateBanner({ info, hidden, installing, progress, error });
    if (!banner) return null;
    const install = async () => {
        setError(null);
        setProgress(null);
        setInstalling(true);
        try {
            await invoke("install_update");
        } catch (e) {
            setError(e);
            setInstalling(false);
        }
    };
    return (
        <div className="banner update" role="status">
            <div className="update_head">
                <span className="update_text">{t(...banner.text)}</span>
                {banner.actions && (
                    <span className="update_actions">
                        <button className="text_button" onClick={() => invoke("open_link", { url: info.url })}>{t("update_notes")}</button>
                        <button className="button small" onClick={() => { updateLater = true; setHidden(true); }}>{t("update_later")}</button>
                        <button className="button small primary" onClick={install}>{t("update_now")}</button>
                    </span>
                )}
            </div>
            {banner.progress && (
                <div className="update_progress">
                    <progress max={banner.progress.total} value={banner.progress.done} aria-label={t("update_installing")} />
                    <span>{mb(banner.progress.done)} / {mb(banner.progress.total)}</span>
                </div>
            )}
            {banner.error && <p className="model_error" role="alert">{t("update_failed", { r: banner.error })}</p>}
        </div>
    );
}

function Urls({ host, config, t }) {
    const base = `http://${urlHost(host)}:${config.port}`;
    return (
        <div className="values" data-tour="urls">
            <div className="value_row"><span className="name">{t("asr_url")}</span><code>{base}/asr/v1</code><CopyButton value={`${base}/asr/v1`} t={t} /></div>
            <div className="value_row"><span className="name">{t("mt_url")}</span><code>{base}/mt/v1</code><CopyButton value={`${base}/mt/v1`} t={t} /></div>
        </div>
    );
}

function ServerLog({ lines }) {
    const log = useRef(null);
    const follow = useRef(true);
    const text = lines.join("\n");
    useLayoutEffect(() => {
        if (follow.current) {
            log.current.scrollTop = log.current.scrollHeight;
        }
    }, [text]);
    const onScroll = ({ currentTarget }) => {
        const { scrollHeight, clientHeight, scrollTop } = currentTarget;
        follow.current = scrollHeight - clientHeight - scrollTop <= 24;
    };
    return <pre className="log" ref={log} onScroll={onScroll}>{text}</pre>;
}

// one after the other: of two changes of one setting the last stays
let lastSave = Promise.resolve();

export default function App() {
    const [language, setLanguage] = useState(initialLanguage);
    const [status, setStatus] = useState(null);
    const [error, setError] = useState(null);
    const [showKey, setShowKey] = useState(false);
    // VRCT-TTS's settings: the main page (0) and the settings page (1) swap, each coming in from its own side;
    // both stay mounted so the main page keeps its scroll
    const [settingsOpen, setSettingsOpen] = useState(false);
    const [tab, setTab] = useState("models");
    const mainRef = useNavigationMotion(settingsOpen ? 1 : 0);
    const configRef = useNavigationMotion(settingsOpen ? 1 : 0);
    const contentRef = useNavigationMotion(TABS.findIndex(([id]) => id === tab), "y");
    const [deleting, setDeleting] = useState(null);
    const [priority, setPriority] = useState("all");
    const [expandedId, setExpandedId] = useState(null);
    const [tourIndex, setTourIndex] = useState(0);
    const [version, setVersion] = useState("");
    const t = translator(language);

    const refresh = () => invoke("status").then(setStatus).catch((e) => setError(String(e)));
    useEffect(() => {
        refresh();
        const timer = setInterval(refresh, 1000);
        getVersion().then(setVersion).catch(() => {});
        return () => clearInterval(timer);
    }, []);
    useEffect(() => {
        localStorage.setItem("language", language);
        document.documentElement.lang = language;
        invoke("tray_labels", { show: t("tray_show"), quit: t("tray_quit") }).catch(() => {});
    }, [language]);

    const run = (command, args) => invoke(command, args).then(() => setError(null)).catch((e) => setError(String(e))).finally(refresh);
    // only what was changed here: the rest of this copy of the settings can be old
    const save = (change) => (lastSave = lastSave.then(() => run("save_config", { change })));
    // the guide: on the step's screen; closing it (skip / done) keeps it closed (shown again from the settings page)
    const tour = (action) => {
        const move = tourMove(tourIndex, action);
        if (move.hide) return run("set_steps_shown", { shown: false });
        setTourIndex(move.index);
        setSettingsOpen(move.settings);
        if (move.tab) setTab(move.tab);
    };
    const tourShown = status && !status.config.steps_hidden;
    useEffect(() => {
        if (tourShown) tour("restart");
    }, [tourShown]);
    if (!status) return <div className="app">{error && explain(error, t)}</div>;

    const config = status.config;
    // one set of URLs: the listen address, or the recommended LAN address when listening on every network
    const urlAddress = config.host === ALL ? status.addresses[0] ?? LOCAL : config.host;
    const others = config.host === ALL ? status.addresses.slice(1) : [];
    const urlNote = others.length ? t("other_ips", { ips: others.join(", ") }) : null;
    const problem = error || status.error;
    const [stateWord, stateClass, stateValues] = serverState(status);

    const remove = () => {
        const { model: { id }, part } = deleting;
        setDeleting(null);
        if (part) return run("delete_gpu_part", { id: part });
        run("delete_model", { id });
    };

    return (
        <div className="app">
            <div className={`page main_page ${settingsOpen ? "is_hidden" : ""}`} inert={settingsOpen ? "" : undefined} ref={mainRef}>
                <header className="topbar">
                    <img className="logo" src={logo} alt="VRCT-Server" />
                    {/* the buttons keep together and go to a second line when the window is narrow (VRCT-TTS's header) */}
                    <div className="topbar_right">
                    <button className={`button ${status.running ? "" : "primary"}`} data-tour="start" onClick={() => run(status.running ? "stop" : "start")}>
                        {status.running ? t("stop") : t("start")}
                    </button>
                    <select aria-label="Language" value={language} onChange={(e) => setLanguage(e.target.value)}>
                        {Object.entries(LANGUAGES).map(([k, v]) => <option key={k} value={k}>{v}</option>)}
                    </select>
                    {/* VRCT-TTS's settings button: the last one at the right of the header */}
                    <button className="ghost" onClick={() => setSettingsOpen(true)}>
                        <ConfigurationIcon />{t("open_settings")}
                    </button>
                    </div>
                </header>

                <main className="scroll">
                    <UpdateBanner t={t} />
                    {problem && <div className="banner" role="alert">{explain(problem, t)}</div>}

                    <Section title={t("section_server")}>
                        <ListenCard status={status} save={save} t={t} />
                    </Section>

                    <Section title={t("values")}>
                        <Card desc={urlNote} stack>
                            <Urls host={urlAddress} config={config} t={t} />
                        </Card>
                        <Card label={t("api_key")} desc={t("api_key_desc")} tour="key">
                            <div className="control">
                                <div className="value_row grow"><code>{showKey ? config.api_key : "●".repeat(16)}</code></div>
                                <button className="button small" onClick={() => setShowKey(!showKey)}>{showKey ? t("hide") : t("show")}</button>
                                <CopyButton value={config.api_key} t={t} />
                                <button className="button small" onClick={() => window.confirm(t("regen_confirm")) && run("new_key")}>{t("regenerate")}</button>
                            </div>
                        </Card>
                    </Section>

                    <Section title={t("log")}>
                        <ServerLog lines={status.log} />
                    </Section>
                </main>

                {/* the server's state at the bottom of the main page, as the owner asked */}
                <footer className="statusbar">
                    <span className={`state_badge ${stateClass}`} role="status">
                        <span className="dot" />
                        <span>{t(stateWord, stateValues)}</span>
                        {status.listen && <span className="where">{status.listen}</span>}
                    </span>
                    {/* the version running, for the owner to check */}
                    <span className="version">VRCT-Server {version}</span>
                </footer>
            </div>

            <div className={`page config_page ${settingsOpen ? "" : "is_hidden"}`} inert={settingsOpen ? undefined : ""} ref={configRef}>
                {/* VRCT-TTS's Settings: a sidebar with the way back on top, the page's heading over its content */}
                <aside className="sidebar">
                    <button className="ghost back" onClick={() => setSettingsOpen(false)}>
                        <ArrowLeftIcon />{t("go_back")}
                    </button>
                    <nav className="nav" aria-label={t("open_settings")}>
                        {TABS.map(([id, Icon]) => (
                            <button key={id} className="nav_item" aria-current={tab === id ? "page" : undefined} onClick={() => setTab(id)}>
                                <Icon /><span>{t(`tab_${id}`)}</span>
                            </button>
                        ))}
                    </nav>
                </aside>
                <main className="config_content" ref={contentRef}>
                    <h1 className="h1">{t(`tab_${tab}`)}</h1>
                    {problem && <div className="banner" role="alert">{explain(problem, t)}</div>}
                    {tab === "models" ? (
                        <>
                            <p className="lead">{t("models_lead")}</p>
                            <Card label={t("models_folder")} desc={t("models_folder_desc")} stack>
                                <div className="value_row"><code>{status.models_folder}</code></div>
                                {status.next_models_folder && <p className="desc model_folder_pending" role="status">
                                    {t("models_folder_pending", { path: status.next_models_folder })}
                                </p>}
                                <div className="control model_folder_actions">
                                    <button className="button small" onClick={() => run("choose_model_root", { title: t("models_folder_choose") })}>
                                        {t("models_folder_choose")}
                                    </button>
                                    <button className="button small" disabled={!config.model_root} onClick={() => run("reset_model_root")}>
                                        {t("models_folder_reset")}
                                    </button>
                                </div>
                            </Card>
                            <PriorityFilter value={priority} onChange={setPriority} t={t} />
                            {priority !== "all" && <p className="hint">{t(`models.hint_${priority}`)}</p>}
                            {["asr", "mt"].map((kind) => (
                                <ModelList key={kind} kind={kind} status={status} priority={priority} expandedId={expandedId} setExpandedId={setExpandedId}
                                           askDelete={(model, inUse) => setDeleting({ model, inUse })} t={t} language={language} />
                            ))}
                        </>
                    ) : (
                        <Processing status={status} save={save} run={run} t={t} language={language}
                                    askDeletePart={(part) => setDeleting({ model: { id: t(`gpu_part_${part.id}`), size: part.disk_size }, part: part.id,
                                                                           inUse: part.reason === "on_gpu" && [status.asr, status.mt].some((f) => f.device === "cuda") })} />
                    )}
                </main>
            </div>

            {tourShown && <Tour index={tourIndex} onNext={() => tour("next")} onSkip={() => tour("skip")} t={t} />}
            {deleting && <ConfirmDelete target={deleting} onCancel={() => setDeleting(null)} onDelete={remove} t={t} />}
        </div>
    );
}
