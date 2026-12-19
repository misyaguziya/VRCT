import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { LANGUAGES, initialLanguage, translator } from "./i18n.js";
import languageCodes from "../../native/data/language_names.json";
import logo from "./assets/logo.svg";

const mb = (bytes) => `${Math.round(bytes / 1048576).toLocaleString()} MB`;
const LOCAL = "127.0.0.1";
const ALL = "0.0.0.0";
const loopback = (host) => host.startsWith("127.") || host === "::1";
const urlHost = (host) => (host.includes(":") ? `[${host}]` : host);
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
    return t("err_other", { why: m });
}

/// The badge's words and color: running is green only when every chosen model can answer
function serverState(status) {
    if (!status.running) return ["stopped", ""];
    const states = [status.asr, status.mt].map((f) => f.state).filter((s) => s !== "off");
    if (!states.length) return ["running_unselected", "warning"];
    if (states.includes("failed")) return ["running_failed", "error"];
    if (states.includes("missing")) return ["running_missing", "warning"];
    if (states.includes("starting")) return ["running_starting", "warning"];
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

function Card({ label, desc, descClass = "", children, stack = false }) {
    return (
        <div className={`card ${stack ? "stack" : ""}`}>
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

/// ① choose where to listen and start, ② enter the URLs and the API key in VRCT, ③ download the models
/// (② cannot be seen from here: it is the step left once ① and ③ are done)
function Steps({ status, t }) {
    const config = status.config;
    const chosen = [config.asr_model, config.mt_model].filter(Boolean);
    const downloaded = (id) => status.models.find((m) => m.id === id)?.download.state === "downloaded";
    const done = [status.running, false, chosen.length > 0 && chosen.every(downloaded)];
    const current = !done[0] ? 0 : !done[2] ? 2 : 1;
    return (
        <ol className="steps" aria-label={t("steps_label")}>
            {["step_listen", "step_enter", "step_download"].map((key, i) => (
                <li key={key} className={done[i] ? "done" : i === current ? "current" : ""} aria-current={i === current ? "step" : undefined}>
                    <span className="num">{done[i] ? "✓" : i + 1}</span>{t(key)}
                </li>
            ))}
        </ol>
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
            <div className="control">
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
                <button className="button primary" disabled={!changed || !host || !portOk(port)} onClick={() => save({ ...config, host, port: Number(port) })}>
                    {status.running ? t("save_restart") : t("save")}
                </button>
            </div>
        </Card>
    );
}

/// VRCT's CircularProgress (MUI) as the models tab shows it: 3rem, in steps of 10 %, the percent inside
function Progress({ value }) {
    const r = 13, length = 2 * Math.PI * r;
    return (
        <span className="progress_ring" role="progressbar" aria-valuenow={Math.round(value * 100)} aria-valuemin={0} aria-valuemax={100}>
            <svg viewBox="0 0 30 30"><circle cx="15" cy="15" r={r} strokeDasharray={`${(Math.floor(value * 10) / 10) * length} ${length}`} /></svg>
            <span className="progress_label">{Math.round(value * 100)}%</span>
        </span>
    );
}

/// One model of the list, as a row of VRCT's models tab: the choice, the name, the size, the state, download / cancel
function ModelRow({ model, chosen, choose, t }) {
    const download = model.download;
    const state = download.state === "downloading" ? "downloading" : download.state === "downloaded" ? (chosen ? "in_use" : "downloaded") : "not_downloaded";
    return (
        <li className={`model_row ${chosen ? "chosen" : ""}`}>
            <label className="radio">
                <input type="radio" name={model.kind} checked={chosen} onChange={choose} aria-label={model.id} />
            </label>
            <span className="model_name">{model.id}</span>
            <span className="model_size">{mb(model.size)}</span>
            <span className={state === "in_use" ? "in_use" : "model_status"}>{t(`model_${state}`)}</span>
            <span className="download_container">
                {download.state === "downloading" ? (
                    <>
                        <Progress value={download.progress} />
                        <button className="download_button" onClick={() => invoke("cancel_download", { id: model.id })}>{t("cancel")}</button>
                    </>
                ) : download.state !== "downloaded" && (
                    <button className="download_button primary" onClick={() => invoke("download", { id: model.id })}>{t("download")}</button>
                )}
            </span>
            {download.state === "failed" && <p className="model_error" role="alert">{t("dl_failed", { r: download.reason })}</p>}
        </li>
    );
}

/// The models of one feature as a list to choose from (OFF first), the feature's state above it
function ModelList({ kind, status, save, t, language }) {
    const config = status.config;
    const key = kind === "asr" ? "asr_model" : "mt_model";
    const feature = status[kind];
    const models = status.models.filter((m) => m.kind === kind);
    const selected = models.find((m) => m.id === config[key]);
    const state = feature.state === "failed" && feature.detail ? `${t("state_failed")}: ${feature.detail}` : t(`state_${feature.state}`);
    const stateClass = { ready: "ready", missing: "warning", starting: "warning", failed: "error" }[feature.state] ?? "";
    const choose = (id) => save({ ...config, [key]: id });
    return (
        <div className="card stack">
            <div className="model_head">
                <div className="label_component">
                    <span className="label">{t(kind === "asr" ? "transcription" : "translation")}</span>
                    <span className={`desc ${selected ? stateClass : ""}`}>{selected ? state : t("state_off")}</span>
                </div>
                {kind === "asr" && selected && (
                    <label className="inline_label">
                        <span>{t("asr_language")}</span>
                        <select value={config.asr_language} disabled={selected.languages.length < 2}
                                onChange={(e) => save({ ...config, asr_language: e.target.value })}>
                            {selected.languages.map((l) => <option key={l} value={l}>{languageName(l, language)}</option>)}
                        </select>
                    </label>
                )}
            </div>
            <ul className="model_list" aria-label={t(kind === "asr" ? "transcription" : "translation")}>
                <li className={`model_row ${selected ? "" : "chosen"}`}>
                    <label className="radio"><input type="radio" name={kind} checked={!selected} onChange={() => choose(null)} aria-label={t("off")} /></label>
                    <span className="model_name">{t("off")}</span>
                </li>
                {models.map((m) => <ModelRow key={m.id} model={m} chosen={m.id === config[key]} choose={() => choose(m.id)} t={t} />)}
            </ul>
        </div>
    );
}

function Urls({ host, config, t }) {
    const base = `http://${urlHost(host)}:${config.port}`;
    return (
        <div className="values">
            {config.asr_model && (
                <div className="value_row"><span className="name">{t("asr_url")}</span><code>{base}/asr/v1</code><CopyButton value={`${base}/asr/v1`} t={t} /></div>
            )}
            {config.mt_model && (
                <div className="value_row"><span className="name">{t("mt_url")}</span><code>{base}/mt/v1</code><CopyButton value={`${base}/mt/v1`} t={t} /></div>
            )}
        </div>
    );
}

export default function App() {
    const [language, setLanguage] = useState(initialLanguage);
    const [status, setStatus] = useState(null);
    const [error, setError] = useState(null);
    const [showKey, setShowKey] = useState(false);
    const t = translator(language);

    const refresh = () => invoke("status").then(setStatus).catch((e) => setError(String(e)));
    useEffect(() => {
        refresh();
        const timer = setInterval(refresh, 1000);
        return () => clearInterval(timer);
    }, []);
    useEffect(() => {
        localStorage.setItem("language", language);
        document.documentElement.lang = language;
        invoke("tray_labels", { show: t("tray_show"), quit: t("tray_quit") }).catch(() => {});
    }, [language]);

    const run = (command, args) => invoke(command, args).then(() => setError(null)).catch((e) => setError(String(e))).finally(refresh);
    const save = (config) => run("save_config", { config });
    if (!status) return <div className="app">{error && explain(error, t)}</div>;

    const config = status.config;
    // one set of URLs: the listen address, or the recommended LAN address when listening on every network
    const urlAddress = config.host === ALL ? status.addresses[0] ?? LOCAL : config.host;
    const others = config.host === ALL ? status.addresses.slice(1) : [];
    const urlNote = others.length ? t("other_ips", { ips: others.join(", ") }) : null;
    const problem = error || status.error;
    const [stateWord, stateClass] = serverState(status);

    return (
        <div className="app">
            <header className="topbar">
                <img className="logo" src={logo} alt="VRCT Server" />
                <span className="grow" />
                <span className={`state_badge ${stateClass}`}>
                    <span className="dot" />
                    <span>{t(stateWord)}</span>
                    {status.listen && <span className="where">{status.listen}</span>}
                </span>
                <button className={`button ${status.running ? "" : "primary"}`} onClick={() => run(status.running ? "stop" : "start")}>
                    {status.running ? t("stop") : t("start")}
                </button>
                <select aria-label="Language" value={language} onChange={(e) => setLanguage(e.target.value)}>
                    {Object.entries(LANGUAGES).map(([k, v]) => <option key={k} value={k}>{v}</option>)}
                </select>
            </header>

            <main className="scroll">
                <Steps status={status} t={t} />
                {problem && <div className="banner" role="alert">{explain(problem, t)}</div>}

                <Section title={t("section_server")}>
                    <ListenCard status={status} save={save} t={t} />
                </Section>

                <Section title={t("values")}>
                    <Card desc={urlNote} stack>
                        <Urls host={urlAddress} config={config} t={t} />
                    </Card>
                    <Card label={t("api_key")} desc={t("api_key_desc")}>
                        <div className="control">
                            <div className="value_row grow"><code>{showKey ? config.api_key : "●".repeat(16)}</code></div>
                            <button className="button small" onClick={() => setShowKey(!showKey)}>{showKey ? t("hide") : t("show")}</button>
                            <CopyButton value={config.api_key} t={t} />
                            <button className="button small" onClick={() => window.confirm(t("regen_confirm")) && run("new_key")}>{t("regenerate")}</button>
                        </div>
                    </Card>
                </Section>

                <Section title={t("section_models")}>
                    <ModelList kind="asr" status={status} save={save} t={t} language={language} />
                    <ModelList kind="mt" status={status} save={save} t={t} language={language} />
                    <Card label={t("device")} desc={t("device_note")}>
                        <div className="control radios">
                            {["auto", "cpu"].map((d) => (
                                <label key={d} className="radio">
                                    <input type="radio" name="device" checked={config.device === d} onChange={() => save({ ...config, device: d })} />
                                    {t(d === "auto" ? "gpu" : "cpu")}
                                </label>
                            ))}
                        </div>
                    </Card>
                </Section>

                <Section title={t("log")}>
                    <pre className="log">{status.log.slice().reverse().join("\n")}</pre>
                </Section>
            </main>
        </div>
    );
}
