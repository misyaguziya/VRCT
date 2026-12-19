import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { LANGUAGES, initialLanguage, translator } from "./i18n.js";
import logo from "./assets/vrct_logo_for_dark_mode.png";

const mb = (bytes) => `${Math.round(bytes / 1048576).toLocaleString()} MB`;
const LOCAL = "127.0.0.1";
const ALL = "0.0.0.0";
const loopback = (host) => host.startsWith("127.") || host === "::1";
const urlHost = (host) => (host.includes(":") ? `[${host}]` : host);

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
            <div className="label_component">
                <span className="label">{label}</span>
                {desc && <span className={`desc ${descClass}`}>{desc}</span>}
            </div>
            {children}
        </div>
    );
}

/// 127.0.0.1, this PC's LAN addresses, 0.0.0.0, or one typed in
function HostCard({ status, save, t }) {
    const config = status.config;
    const listed = [LOCAL, ...status.addresses, ALL];
    const [manual, setManual] = useState(!listed.includes(config.host));
    const [text, setText] = useState(config.host);
    useEffect(() => setText(config.host), [config.host]);
    const label = (host, i) =>
        host === LOCAL ? t("host_local") : host === ALL ? t("host_all") : t(i === 1 ? "host_lan_main" : "host_lan", { ip: host });
    const choose = (value) => {
        if (value === "manual") return setManual(true);
        setManual(false);
        save({ ...config, host: value });
    };
    const desc = config.host === LOCAL ? t("host_desc") : t("lan_note");
    return (
        <Card label={t("host")} desc={desc} descClass={config.host === LOCAL ? "" : "warning"}>
            <div className="control">
                <select className="wide" aria-label={t("host")} value={manual ? "manual" : config.host} onChange={(e) => choose(e.target.value)}>
                    {listed.map((host, i) => <option key={host} value={host}>{label(host, i)}</option>)}
                    <option value="manual">{t("host_manual")}</option>
                </select>
                {manual && (
                    <>
                        <input className="entry host" aria-label={t("host_manual")} value={text} placeholder="192.168.0.10"
                               onChange={(e) => setText(e.target.value.trim())} />
                        <button className="button primary" disabled={text === config.host || !text} onClick={() => save({ ...config, host: text })}>
                            {t("save")}
                        </button>
                    </>
                )}
            </div>
        </Card>
    );
}

function PortCard({ status, save, t }) {
    const config = status.config;
    const [port, setPort] = useState(String(config.port));
    useEffect(() => setPort(String(config.port)), [config.port]);
    return (
        <Card label={t("port")} desc={t("port_desc")}>
            <div className="control">
                <input className="entry port" aria-label={t("port")} inputMode="numeric" value={port} onChange={(e) => setPort(e.target.value.replace(/\D/g, ""))} />
                <button className="button primary" disabled={port === String(config.port) || !port} onClick={() => save({ ...config, port: Number(port) })}>
                    {t("save")}
                </button>
            </div>
        </Card>
    );
}

function ModelCard({ kind, status, save, t }) {
    const config = status.config;
    const key = kind === "asr" ? "asr_model" : "mt_model";
    const feature = status[kind];
    const models = status.models.filter((m) => m.kind === kind);
    const selected = models.find((m) => m.id === config[key]);
    const download = selected?.download;
    const state = feature.state === "failed" && feature.detail ? `${t("state_failed")}: ${feature.detail}` : t(`state_${feature.state}`);
    const stateClass = { ready: "ready", missing: "warning", starting: "warning", failed: "error" }[feature.state] ?? "";
    const failed = download?.state === "failed" ? t("dl_failed", { r: download.reason }) : null;
    return (
        <Card label={t(kind === "asr" ? "transcription" : "translation")} desc={failed ?? (selected ? (download?.state === "downloaded" && feature.state !== "ready" ? `${state} (${t("dl_downloaded")})` : state) : t("state_off"))}
              descClass={failed ? "error" : stateClass}>
            <div className="control">
                <select className="wide" aria-label={t(kind === "asr" ? "transcription" : "translation")} value={config[key] ?? ""}
                        onChange={(e) => save({ ...config, [key]: e.target.value || null })}>
                    <option value="">{t("off")}</option>
                    {models.map((m) => (
                        <option key={m.id} value={m.id}>
                            {m.id} ({mb(m.size)}){m.download.state === "downloaded" ? " ✓" : ""}
                        </option>
                    ))}
                </select>
                {kind === "asr" && selected && (
                    <select aria-label={t("language")} value={config.asr_language} disabled={selected.languages.length < 2}
                            onChange={(e) => save({ ...config, asr_language: e.target.value })}>
                        {selected.languages.map((l) => <option key={l} value={l}>{l}</option>)}
                    </select>
                )}
                {download?.state === "downloading" && (
                    <>
                        <progress value={download.progress} max={1} />
                        <span className="progress_text">{t("dl_downloading", { p: Math.floor(download.progress * 100) })}</span>
                        <button className="button" onClick={() => invoke("cancel_download", { id: selected.id })}>{t("cancel")}</button>
                    </>
                )}
                {(download?.state === "not_downloaded" || download?.state === "failed") && (
                    <button className="button primary" onClick={() => invoke("download", { id: selected.id })}>
                        {t("download")} ({mb(selected.size)})
                    </button>
                )}
            </div>
        </Card>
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
    if (!status) return <div className="app">{error}</div>;

    const config = status.config;
    // this PC reaches 127.0.0.1 unless the server listens on one address only; other PCs need a LAN address
    const here = config.host === ALL || loopback(config.host) ? LOCAL : config.host;
    const there = loopback(config.host) ? null : config.host === ALL ? status.addresses[0] : config.host;
    const others = config.host === ALL ? status.addresses.slice(1) : [];
    const problem = error || status.error;

    return (
        <div className="app">
            <header className="topbar">
                <img className="logo" src={logo} alt="VRCT" />
                <span className="logo_suffix">Server</span>
                <span className="grow" />
                <span className={`state_badge ${status.running ? "on" : ""}`}>
                    <span className="dot" />
                    <span>{status.running ? t("running") : t("stopped")}</span>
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
                {problem && <div className="banner" role="alert">{problem}</div>}

                <Section title={t("section_server")}>
                    <HostCard status={status} save={save} t={t} />
                    <PortCard status={status} save={save} t={t} />
                </Section>

                <Section title={t("section_models")}>
                    <ModelCard kind="asr" status={status} save={save} t={t} />
                    <ModelCard kind="mt" status={status} save={save} t={t} />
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

                <Section title={t("values")}>
                    <Card label={t("from_this_pc")} stack>
                        <Urls host={here} config={config} t={t} />
                    </Card>
                    <Card label={t("from_other_pc")} desc={there ? (others.length ? t("other_ips", { ips: others.join(", ") }) : null) : t("other_off")} stack>
                        {there && <Urls host={there} config={config} t={t} />}
                    </Card>
                    <Card label={t("api_key")} desc={t("api_key_desc")}>
                        <div className="control">
                            <div className="value_row grow"><code>{showKey ? config.api_key : "●".repeat(16)}</code></div>
                            <button className="button small" onClick={() => setShowKey(!showKey)}>{showKey ? t("hide") : t("show")}</button>
                            <CopyButton value={config.api_key} t={t} />
                            <button className="button small" onClick={() => window.confirm(t("regen_confirm")) && run("new_key")}>{t("regenerate")}</button>
                        </div>
                    </Card>
                    <Card label={t("model_names")} desc={t("model_names_desc")}>
                        <div className="control">
                            <div className="value_row grow"><code>{config.asr_model ?? "-"} / {config.mt_model ?? "-"}</code></div>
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
