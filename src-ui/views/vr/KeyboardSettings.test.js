import test from "node:test";
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { existsSync, mkdtempSync, rmSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import path from "node:path";
import { text } from "node:stream/consumers";
import { build } from "vite";

// 歯車の設定画面を VR と同じ大きさ (キーボードの領域 1200x560 からタイトルバー 56px を引いた分) で動かして、位置を測る。
// 動かすのは WebView2 と同じエンジンの Edge (窓なし、GPU なし)
const EDGE = `${process.env["ProgramFiles(x86)"]}/Microsoft/Edge/Application/msedge.exe`;

// ページで動くもの: 一覧を開く前と、押して開いた後の、行の幅・行からのはみ出し・つまみと数字の間・見えている選択肢を測って送る。
// 送り始めてすぐ閉じたときの位置 (closing) と、上へ戻して同じフレームで閉じて開いたとき (reopened) も
const PAGE = `
import { createElement } from "react";
import { createRoot } from "react-dom/client";
import "/src-ui/views/app/_index_css/root.css";
import styles from "/src-ui/views/vr/VrKeyboardWindow.module.scss";
import { KeyboardSettings } from "/src-ui/views/vr/KeyboardSettings.jsx";
const root = document.body.appendChild(document.createElement("div"));
root.style.cssText = "display: flex; width: 1200px; height: 504px";
createRoot(root).render(createElement("div", { className: styles.keyboard }, createElement(KeyboardSettings, { press: (handler) => handler })));
const box = (e) => e.getBoundingClientRect();
const until = async (ready) => {
    for (const end = performance.now() + 5000; !ready() && performance.now() < end;) await new Promise(requestAnimationFrame);
};
const read = () => {
    const list = document.querySelector("[role=dialog]").firstElementChild;
    const sliders = [...list.querySelectorAll("[role=slider]")];
    return {
        scroll: list.scrollHeight - list.clientHeight,
        width: box(list.firstElementChild).width,
        overlaps: [...list.children].filter(row => !row.querySelector("[role=listbox]"))
            .filter(row => [...row.querySelectorAll("*")].some(e => box(e).bottom > box(row).bottom + 0.5)).map(row => row.textContent),
        gaps: sliders.map(slider => {
            const value = document.createRange();
            value.selectNodeContents(slider.nextElementSibling);
            return box(value).left - box(slider.lastElementChild).right;
        }),
        values: sliders.map(slider => [slider.ariaValueNow, slider.ariaValueMax]),
        choices: [...list.querySelectorAll("[role=option]")].map(e => box(e).top >= box(list).top && box(e).bottom <= box(list).bottom + 0.5),
    };
};
(async () => {
    await until(() => document.querySelector("[role=dialog]"));
    const list = document.querySelector("[role=dialog]").firstElementChild;
    const press = () => document.querySelector("[aria-haspopup=listbox]").dispatchEvent(new MouseEvent("mousedown", { bubbles: true }));
    const closed = read(), closing = [];
    press();
    await until(() => list.scrollTop > 0);
    press();
    await until(() => { closing.push(list.scrollTop); return read().scroll === 0; });
    press();
    await until(() => read().choices.every(Boolean));
    const open = read();
    list.scrollTop = 0;
    press();
    await new Promise(queueMicrotask);
    press();
    await until(() => read().choices.every(Boolean));
    await fetch("/", { method: "POST", body: JSON.stringify({ closed, closing, open, reopened: read().choices }) });
})();`;

test("the gear panel keeps its rows apart at 100% and shows every choice when the shortcut list opens", { skip: !existsSync(EDGE) && "Edge is not installed" }, async () => {
    const dir = mkdtempSync(path.join(tmpdir(), "vrct-keyboard-settings-"));
    const server = createServer();
    let edge;
    try {
        const { output } = await build({
            logLevel: "error",
            // アプリの入口の代わりに、このページだけを組み立てる (CSS も JS の中に入る)
            plugins: [{ name: "page", config: ({ build }) => { build.rollupOptions = { input: "virtual:page", output: { format: "iife" } }; },
                resolveId: (id) => (id === "virtual:page" ? id : null), load: (id) => (id === "virtual:page" ? PAGE : null) }],
            build: { write: false, minify: false, sourcemap: false, copyPublicDir: false },
        });
        const script = output.find(file => file.type === "chunk").code;
        const measured = new Promise((resolve, reject) => {
            server.on("request", (request, response) => {
                if (request.method === "POST") text(request).then(JSON.parse).then(resolve, reject);
                response.setHeader("Content-Type", request.url === "/" ? "text/html" : "text/javascript");
                response.end(request.url === "/" ? '<!doctype html><meta charset="utf-8"><body><script src="page.js"></script></body>' : script);
            });
            setTimeout(() => reject(new Error("Edge did not lay out the page in 30 s")), 30000).unref();
        });
        await once(server.listen(0, "127.0.0.1"), "listening");
        // 部品の更新や、Windows のアカウントでの自動サインインはさせず、Edge が作る一時ファイルも dir の中に置いて一緒に消す
        edge = spawn(EDGE, ["--headless", "--disable-gpu", "--no-first-run", "--disable-background-networking", "--disable-component-update",
            "--disable-default-apps", "--disable-extensions", "--disable-sync", "--disable-features=msForceBrowserSignIn,msImplicitSignin",
            "--edge-skip-compat-layer-relaunch", `--user-data-dir=${path.join(dir, "profile")}`, "--window-size=1300,800",
            `http://127.0.0.1:${server.address().port}/`], { stdio: "ignore", env: { ...process.env, TEMP: dir, TMP: dir } });
        const { closed, closing, open, reopened } = await measured;
        assert.equal(closed.scroll, 0);
        assert.ok(open.scroll > 0, "the open list does not fit, so the panel scrolls");
        assert.equal(open.width, closed.width, "the scroll bar does not narrow the rows");
        assert.deepEqual([...closed.overlaps, ...open.overlaps], [], "nothing runs into the next row");
        assert.equal(closed.gaps.length, 2);
        assert.ok(closed.values.every(([now, max]) => now === max), `both sliders are at 100%: ${JSON.stringify(closed.values)}`);
        assert.ok(closed.gaps.every(gap => gap > 0), `the thumb is over the value at 100%: ${closed.gaps}`);
        assert.deepEqual(open.choices, [true, true, true, true], "every choice shows once the list is open");
        assert.ok(closing.every((top, i) => i === 0 || top <= closing[i - 1]), `closing the list stops the scroll: ${closing}`);
        assert.deepEqual(reopened, [true, true, true, true], "every choice shows when the list opens without a transition");
    } finally {
        server.close();
        if (edge?.kill()) await once(edge, "exit");
        rmSync(dir, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });
    }
});
