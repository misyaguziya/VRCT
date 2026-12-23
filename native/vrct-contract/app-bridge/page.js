// VRCT.exe のメイン画面の中で動く、橋の片側 (bridge.py が文書の始まりに入れる)。
// 画面と同じ @tauri-apps/api の invoke と Channel で、バックエンドのコマンドを呼ぶ
import { Channel, invoke } from "@tauri-apps/api/core";

const tell = (kind, value) => window.__toBridge(JSON.stringify([kind, value]));

// VRCT の画面は動かさない: 画面の要求と返事が照合に混ざり、起動の通知も先に受け取ってしまう
if (location.hostname === "tauri.localhost" && window.top === window) window.stop();

window.__bridge = {
    async connect() {
        const channel = new Channel((message) => tell("message", message));
        if (await invoke("connect_backend", { channel }) !== true) throw new Error("this VRCT.exe has no backend");
        return document.scripts.length; // 0: VRCT の画面は読まれていない
    },
    // 待たずに続けて送る (useStdoutToPython.js の write と同じ)
    send(requests) {
        for (const request of requests) {
            invoke("backend_request", { request }).catch((error) => tell("error", `${request.endpoint}: ${error}`));
        }
    },
    close() {
        invoke("plugin:window|close", { label: "main" }).catch((error) => tell("error", `close: ${error}`));
    },
};
