import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { LANGUAGES, initialLanguage, translator } from "./i18n.js";

const mb = (bytes) => `${Math.round(bytes / 1048576).toLocaleString()} MB`;

function CopyButton({ value, t }) {
    const [done, setDone] = useState(false);
    const copy = async () => {
        await navigator.clipboard.writeText(value);
        setDone(true);
        setTimeout(() => setDone(false), 1500);
    };
    return <button onClick={copy}>{done ? t("copied") : t("copy")}</button>;
}

function Feature({ kind, title, status, save, t }) {
    const config = status.config;
    const key = kind === "asr" ? "asr_model" : "mt_model";
    const feature = status[kind];
    const models = status.models.filter((m) => m.kind === kind);
    const selected = models.find((m) => m.id === config[key]);
    const download = selected?.download;
    const state = feature.state === "failed" && feature.detail ? `${t("state_failed")}: ${feature.detail}` : t(`state_${feature.state}`);
    return (
        <div className="feature">
            <div className="row">
                <span className="label">{title}</span>
                <select value={config[key] ?? ""} onChange={(e) => save({ ...config, [key]: e.target.value || null })}>
                    <option value="">{t("off")}</option>
                    {models.map((m) => (
                        <option key={m.id} value={m.id}>
                            {m.id} ({mb(m.size)}){m.download.state === "downloaded" ? " ✓" : ""}
                        </option>
                    ))}
                </select>
                {kind === "asr" && selected && (
                    <select value={config.asr_language} disabled={selected.languages.length < 2}
                            onChange={(e) => save({ ...config, asr_language: e.target.value })}>
                        {selected.languages.map((l) => <option key={l} value={l}>{l}</option>)}
                    </select>
                )}
            </div>
            {selected && (
                <div className="row sub">
                    <span className={`state ${feature.state}`}>{state}</span>
                    <span className="grow" />
                    {download.state === "downloading" && (
                        <>
                            <progress value={download.progress} max={1} />
                            <span>{t("dl_downloading", { p: Math.floor(download.progress * 100) })}</span>
                            <button onClick={() => invoke("cancel_download", { id: selected.id })}>{t("cancel")}</button>
                        </>
                    )}
                    {download.state === "downloaded" && <span>{t("dl_downloaded")}</span>}
                    {(download.state === "not_downloaded" || download.state === "failed") && (
                        <>
                            {download.state === "failed" && <span className="error">{t("dl_failed", { r: download.reason })}</span>}
                            <button className="primary" onClick={() => invoke("download", { id: selected.id })}>
                                {t("download")} ({mb(selected.size)})
                            </button>
                        </>
                    )}
                </div>
            )}
        </div>
    );
}

export default function App() {
    const [language, setLanguage] = useState(initialLanguage);
    const [status, setStatus] = useState(null);
    const [error, setError] = useState(null);
    const [showKey, setShowKey] = useState(false);
    const [port, setPort] = useState("");
    const t = translator(language);

    const refresh = () => invoke("status").then(setStatus).catch((e) => setError(String(e)));
    useEffect(() => {
        refresh();
        const timer = setInterval(refresh, 1000);
        return () => clearInterval(timer);
    }, []);
    useEffect(() => {
        localStorage.setItem("language", language);
        invoke("tray_labels", { show: t("tray_show"), quit: t("tray_quit") }).catch(() => {});
    }, [language]);
    useEffect(() => {
        if (status && port === "") setPort(String(status.config.port));
    }, [status]);

    const run = (command, args) => invoke(command, args).then(() => setError(null)).catch((e) => setError(String(e))).finally(refresh);
    const save = (config) => run("save_config", { config });
    if (!status) return <div className="app">{error}</div>;

    const config = status.config;
    const host = config.allow_lan && status.lan_address ? status.lan_address : "127.0.0.1";
    const base = `http://${host}:${config.port}`;
    const shown = (value) => (showKey ? value : "●".repeat(16));

    return (
        <div className="app">
            <header className="row">
                <h1>VRCT Server</h1>
                <span className="grow" />
                <select value={language} onChange={(e) => setLanguage(e.target.value)}>
                    {Object.entries(LANGUAGES).map(([k, v]) => <option key={k} value={k}>{v}</option>)}
                </select>
            </header>

            <section>
                <div className="row">
                    <button className={status.running ? "" : "primary"} onClick={() => run(status.running ? "stop" : "start")}>
                        {status.running ? t("stop") : t("start")}
                    </button>
                    <span className={`dot ${status.running ? "on" : ""}`} />
                    <span>{status.running ? t("running") : t("stopped")}</span>
                    {status.listen && <span className="muted">{t("listening")}: {status.listen}</span>}
                    <span className="grow" />
                    <span className="label">{t("port")}</span>
                    <input className="port" value={port} onChange={(e) => setPort(e.target.value)} />
                    <button disabled={port === String(config.port)} onClick={() => save({ ...config, port: Number(port) })}>{t("apply")}</button>
                </div>
                <label className="row">
                    <input type="checkbox" checked={config.allow_lan} onChange={(e) => save({ ...config, allow_lan: e.target.checked })} />
                    {t("lan")}
                </label>
                {config.allow_lan && <div className="note warning">{t("lan_note")}</div>}
                {(error || status.error) && <div className="note error">{error || status.error}</div>}
            </section>

            <section>
                <Feature kind="asr" title={t("transcription")} status={status} save={save} t={t} />
                <Feature kind="mt" title={t("translation")} status={status} save={save} t={t} />
                <div className="row">
                    <span className="label">{t("device")}</span>
                    {["auto", "cpu"].map((d) => (
                        <label key={d}>
                            <input type="radio" checked={config.device === d} onChange={() => save({ ...config, device: d })} />
                            {t(d === "auto" ? "gpu" : "cpu")}
                        </label>
                    ))}
                </div>
                <div className="note">{t("device_note")}</div>
            </section>

            <section>
                <h2>{t("values")}</h2>
                {!config.allow_lan && <div className="note">{t("lan_off_url", { port: config.port })}</div>}
                <div className="row value"><span className="label">{t("asr_url")}</span><code>{base}/asr/v1</code><CopyButton value={`${base}/asr/v1`} t={t} /></div>
                <div className="row value"><span className="label">{t("mt_url")}</span><code>{base}/mt/v1</code><CopyButton value={`${base}/mt/v1`} t={t} /></div>
                <div className="row value">
                    <span className="label">{t("api_key")}</span>
                    <code>{shown(config.api_key)}</code>
                    <button onClick={() => setShowKey(!showKey)}>{showKey ? t("hide") : t("show")}</button>
                    <CopyButton value={config.api_key} t={t} />
                    <button onClick={() => window.confirm(t("regen_confirm")) && run("new_key")}>{t("regenerate")}</button>
                </div>
                <div className="row value">
                    <span className="label">{t("model_names")}</span>
                    <code>{config.asr_model ?? "-"} / {config.mt_model ?? "-"}</code>
                </div>
            </section>

            <section className="log">
                <h2>{t("log")}</h2>
                <pre>{status.log.slice().reverse().join("\n")}</pre>
            </section>
        </div>
    );
}
