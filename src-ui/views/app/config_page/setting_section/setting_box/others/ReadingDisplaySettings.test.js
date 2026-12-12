import test from "node:test";
import assert from "node:assert/strict";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { createStore, Provider } from "jotai";
import { build } from "vite";

test("both reading checkboxes stay disabled until the dictionary is ready, then remain unchecked", async () => {
    // Bundle the view and its store together so the test renders the same atoms the UI reads.
    const entry = "reading-display-test";
    const { output } = await build({
        logLevel: "silent",
        plugins: [{
            name: entry,
            resolveId(id) { if (id === entry) return "\0" + entry; },
            load(id) {
                if (id === "\0" + entry) return `
                    export { ReadingDisplaySettings } from "/src-ui/views/app/config_page/setting_section/setting_box/others/Others.jsx";
                    export { dynamicStoreRegistry } from "/src-ui/logics/store.js";
                `;
            },
        }],
        build: {
            ssr: true, write: false, sourcemap: false,
            rollupOptions: { input: entry, output: { inlineDynamicImports: true, paths: id => import.meta.resolve(id) } },
        },
    });
    const code = output.find(file => file.type === "chunk" && file.isEntry).code;
    const { ReadingDisplaySettings, dynamicStoreRegistry: atoms } =
        await import(`data:text/javascript;base64,${Buffer.from(code).toString("base64")}`);
    const store = createStore();
    store.set(atoms.Atom_ConvertMessageToRomaji, { state: "ok", data: false });
    store.set(atoms.Atom_ConvertMessageToHiragana, { state: "ok", data: false });

    for (const phase of ["unavailable", "downloading", "verifying", "failed", "offline", "cancelled", "missing", "ready"]) {
        store.set(atoms.Atom_SudachiDictionary, { state: "ok", data: { phase } });
        const html = renderToStaticMarkup(createElement(Provider, { store }, createElement(ReadingDisplaySettings)));
        assert.equal(html.includes("<button"), phase !== "ready", phase);
        const checkboxes = html.match(/<input type="checkbox"[^>]*>/g) ?? [];
        assert.equal(checkboxes.length, 2, phase);
        for (const input of checkboxes) {
            assert.equal(input.includes(" disabled="), phase !== "ready", phase);
            assert.equal(input.includes(" checked="), false, phase);
        }
    }
});
