import { useEffect, useState } from "react";
import { useIsOpenedConfigPage } from "@logics_common";
import { isSpeakerApp, speakerLabel, speakerOptions } from "./speakerSource";

export const useSpeakerSource = (d, t) => {
    const { currentIsOpenedConfigPage } = useIsOpenedConfigPage();
    const [choosingApp, setChoosingApp] = useState(false);
    const open = currentIsOpenedConfigPage.data;
    const memory = d.currentSpeakerSource.data;
    const active = d.currentSelectedSpeakerDevice.data;
    const auto = d.currentEnableAutoSpeakerSelect.data === true;
    const activeKind = !auto && isSpeakerApp(active) ? "app" : "device";
    const kind = choosingApp ? "app" : activeKind;
    const isApp = kind === "app";
    const listReady = d.currentSpeakerDeviceList.state === "ok";
    const options = listReady ? speakerOptions(d.currentSpeakerDeviceList.data, kind) : {};
    const id = activeKind === kind ? active : "";
    const tr = (key, args) => t(`config_page.device.speaker_device.${key}`, args);
    const busy = [d.currentSpeakerSource, d.currentEnableAutoSpeakerSelect, d.currentSelectedSpeakerDevice]
        .some(v => v.state !== "ok");

    useEffect(() => {
        if (open) d.getSpeakerDeviceList();
        else setChoosingApp(false);
    }, [open]); // eslint-disable-line react-hooks/exhaustive-deps
    useEffect(() => {
        if (activeKind === "app") setChoosingApp(false);
    }, [activeKind]);

    const submit = (request) => {
        if (busy) return;
        setChoosingApp(false);
        d.setSpeakerSource(request);
    };
    const changeKind = (next) => {
        if (busy) return;
        if (next === activeKind) setChoosingApp(false);
        else if (next === "app" && !memory.app) setChoosingApp(true);
        else submit({ kind: next });
    };

    const missing = isApp && id && listReady && !Object.hasOwn(options, id);
    const empty = listReady && !Object.keys(options).length;
    return {
        kind, isApp, auto, busy, options, listReady, id, missing,
        sourceLabel: tr("label"),
        kinds: [{ id: "device", label: t("config_page.device.label_device"), desc: tr("deviceHelp") },
                { id: "app", label: tr("app"), desc: tr("appHelp") }],
        targetLabel: tr(isApp ? "selectedApp" : "selectedDevice"),
        value: (id !== "NoDevice" && speakerLabel(id)) || tr(isApp ? "chooseApp" : "chooseDevice"),
        hint: missing ? tr("missing") : empty ? tr(isApp ? "empty" : "noDevice") : "",
        keep: choosingApp && active && active !== "NoDevice" ? tr("keep", { name: speakerLabel(active) }) : "",
        autoHelp: tr("autoHelp"),
        changeKind, refresh: d.getSpeakerDeviceList,
        select: target => submit({ kind, target }),
        toggleAuto: () => submit({ kind: "device", auto: !auto }),
    };
};
