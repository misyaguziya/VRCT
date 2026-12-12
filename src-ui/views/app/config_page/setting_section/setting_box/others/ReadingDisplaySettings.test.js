import test from "node:test";
import assert from "node:assert/strict";
import { createElement } from "react";
import { act, create } from "react-test-renderer";
import { createStore, Provider } from "jotai";
import { build } from "vite";

async function loadView() {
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
                    export { dynamicStoreRegistry, store } from "/src-ui/logics/store.js";
                `;
            },
        }],
        build: {
            ssr: true, write: false, sourcemap: false,
            rollupOptions: { input: entry, output: { inlineDynamicImports: true, paths: id => import.meta.resolve(id) } },
        },
    });
    const code = output.find(file => file.type === "chunk" && file.isEntry).code;
    return import(`data:text/javascript;base64,${Buffer.from(code).toString("base64")}`);
}

const { ReadingDisplaySettings, dynamicStoreRegistry: atoms, store: bridge } = await loadView();

for (const [option, selectedAtom, index, initialPhase] of [
    ["romaji", atoms.Atom_ConvertMessageToRomaji, 0, "unavailable"],
    ["hiragana", atoms.Atom_ConvertMessageToHiragana, 1, "missing"],
]) {
    test(`selecting ${option} starts preparation and checks only that option on completion`, () => {
        const store = createStore();
        const endpoints = [];
        bridge.backend_subprocess = { write: async line => { endpoints.push(JSON.parse(line).endpoint); } };
        const update = (atom, data) => store.set(atom, { state: "ok", data });
        const dictionary = (phase, percent) => update(atoms.Atom_SudachiDictionary, { phase, percent, [option]: true });
        update(atoms.Atom_ConvertMessageToRomaji, false);
        update(atoms.Atom_ConvertMessageToHiragana, false);
        dictionary(initialPhase, 0);
        let view;
        act(() => { view = create(createElement(Provider, { store }, createElement(ReadingDisplaySettings))); });
        const boxes = () => view.root.findAllByType("input");
        const row = name => view.root.findByProps({ "data-setting-id": `convert_message_to_${name}` });
        const reasons = () => view.root.findAllByProps({ role: "status" });
        try {
            assert.equal(boxes().length, 2);
            assert.equal(reasons().length, initialPhase === "missing" ? 1 : 0);
            for (const box of boxes()) {
                assert.equal(box.props.disabled, false);
                assert.equal(box.props.checked, false);
            }
            act(() => boxes()[index].props.onChange());
            assert.deepEqual(endpoints, [`/set/enable/convert_message_to_${option}`]);
            for (const [phase, percent] of [["downloading", 37], ["verifying", 100]]) {
                act(() => {
                    update(selectedAtom, false); // response to the enable request
                    dictionary(phase, percent);
                });
                assert.equal(row(option).findByProps({ role: "progressbar" }).props["aria-valuenow"], percent);
                assert.equal(boxes().length, 1);
                assert.equal(boxes()[0].props.checked, false);
                assert.equal(boxes()[0].props.disabled, false);
            }
            act(() => row(option).findByType("button").props.onClick());
            assert.equal(endpoints.at(-1), "/run/cancel_sudachi_dictionary");
            for (const phase of ["cancelled", "offline", "failed"]) {
                act(() => dictionary(phase, 0));
                assert.deepEqual(boxes().map(box => box.props.checked), [false, false]);
                assert.equal(view.root.findAllByType("button").length, 0);
                assert.equal(reasons().length, phase === "cancelled" ? 0 : 1);
            }
            act(() => boxes()[index].props.onChange());
            act(() => {
                dictionary("downloading", 0);
                update(selectedAtom, false);
            });
            act(() => {
                update(selectedAtom, true); // verified reader's /get/data push
                dictionary("ready", 100);
            });
            assert.deepEqual(boxes().map(box => box.props.checked), [index === 0, index === 1]);
        } finally {
            act(() => view.unmount());
            bridge.backend_subprocess = null;
        }
    });
}
