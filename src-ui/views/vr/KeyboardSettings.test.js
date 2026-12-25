import test from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { createServer } from "vite";

// 歯車の設定画面を VR と同じ大きさ (キーボードの領域 1200x560 からタイトルバー 56px を引いた分) で並べて、位置を測る。
// 並べるのは WebView2 と同じエンジンの Edge (窓なし、GPU なし)
const EDGE = `${process.env["ProgramFiles(x86)"]}/Microsoft/Edge/Application/msedge.exe`;

// ページの中で動く。閉じたときと開いたときの、行の幅・行からのはみ出し・つまみと数字の間
const measure = (open_class) => {
    const list = document.querySelector("[role=dialog]").firstElementChild;
    const fold = document.querySelector("[aria-haspopup=listbox]").parentElement;
    const box = (e) => e.getBoundingClientRect();
    const read = () => ({
        scroll: list.scrollHeight - list.clientHeight,
        width: box(list.firstElementChild).width,
        overlaps: [...list.children].filter(row => row !== fold)
            .filter(row => [...row.querySelectorAll("*")].some(e => box(e).bottom > box(row).bottom + 0.5)).map(row => row.textContent),
        gaps: [...list.querySelectorAll("[role=slider]")].map(slider => {
            const value = document.createRange();
            value.selectNodeContents(slider.nextElementSibling);
            return box(value).left - box(slider.lastElementChild).right;
        }),
        values: [...list.querySelectorAll("[role=slider]")].map(slider => [slider.ariaValueNow, slider.ariaValueMax]),
    });
    const closed = read();
    fold.classList.add(open_class);
    document.body.textContent = JSON.stringify({ closed, open: read() });
};

test("the gear panel keeps its rows apart at 100% and when the shortcut list opens", { skip: !existsSync(EDGE) && "Edge is not installed" }, async () => {
    const dir = mkdtempSync(path.join(tmpdir(), "vrct-keyboard-settings-"));
    let vite;
    try {
        vite = await createServer({ logLevel: "error", appType: "custom", server: { middlewareMode: true, hmr: false, watch: null } });
        const css = async (file) => (await vite.ssrLoadModule(`${file}?inline`)).default;
        const { KeyboardSettings } = await vite.ssrLoadModule("/src-ui/views/vr/KeyboardSettings.jsx");
        const { default: styles } = await vite.ssrLoadModule("/src-ui/views/vr/VrKeyboardWindow.module.scss");
        const panel = renderToStaticMarkup(createElement(KeyboardSettings, { press: () => undefined, onClose: () => undefined }));
        const page = path.join(dir, "page.html");
        writeFileSync(page, `<!doctype html><meta charset="utf-8"><style>${await css("/src-ui/views/app/_index_css/root.css")}
            ${await css("/src-ui/views/vr/VrKeyboardWindow.module.scss")} * { transition: none !important; }</style>
            <body><div style="display: flex; width: 1200px; height: 504px"><div class="${styles.keyboard}">${panel}</div></div>
            <script>(${measure})(${JSON.stringify(styles.is_open)})</script></body>`);
        // 部品の更新や、Windows のアカウントでの自動サインインはさせず、Edge が作る一時ファイルも dir の中に置いて一緒に消す。
        // Edge は並べ終えてから閉じるまでが長いことがあるので、時間切れでも、並べた結果が出ていればそれを使う
        const { stdout: dom, error } = spawnSync(EDGE, ["--headless", "--disable-gpu", "--no-first-run", "--disable-background-networking", "--disable-component-update",
            "--disable-default-apps", "--disable-extensions", "--disable-sync", "--disable-features=msForceBrowserSignIn,msImplicitSignin", `--user-data-dir=${path.join(dir, "profile")}`,
            "--window-size=1300,800", "--dump-dom", pathToFileURL(page).href],
        { encoding: "utf8", timeout: 30000, stdio: ["ignore", "pipe", "ignore"], env: { ...process.env, TEMP: dir, TMP: dir } });
        const result = dom?.match(/<body>(\{.*\})/);
        assert.ok(result, `Edge did not lay out the page: ${error ?? "no result in its output"}`);
        const { closed, open } = JSON.parse(result[1]);
        assert.equal(closed.scroll, 0);
        assert.ok(open.scroll > 0, "the open list does not fit, so the panel scrolls");
        assert.equal(open.width, closed.width, "the scroll bar does not narrow the rows");
        assert.deepEqual([...closed.overlaps, ...open.overlaps], [], "nothing runs into the next row");
        assert.equal(closed.gaps.length, 2);
        assert.ok(closed.values.every(([now, max]) => now === max), `both sliders are at 100%: ${JSON.stringify(closed.values)}`);
        assert.ok(closed.gaps.every(gap => gap > 0), `the thumb is over the value at 100%: ${closed.gaps}`);
    } finally {
        try {
            await vite?.close();
        } finally {
            rmSync(dir, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });
        }
    }
});
