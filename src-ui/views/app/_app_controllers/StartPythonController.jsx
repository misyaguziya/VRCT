import { Channel, invoke } from "@tauri-apps/api/core";
import { useEffect, useRef } from "react";

import { useStdoutToPython } from "@useStdoutToPython";
import { useReceiveRoutes } from "@useReceiveRoutes";
import { useStore_SelectableFontFamilyList } from "@store";
import { arrayToObject } from "@utils";

export const StartPythonController = () => {
    const { asyncStartPython } = useStartPython();
    const hasRunRef = useRef(false);
    const { asyncFetchFonts } = useAsyncFetchFonts();
    const { asyncStdoutToPython } = useStdoutToPython();

    useEffect(() => {
        // StrictMode で effect が再実行されても起動処理を二重に行わない。
        if (hasRunRef.current) return;
        hasRunRef.current = true;
        const startPython = async () => {
            try {
                await asyncStartPython();
                asyncStdoutToPython("/get/data/ui_language");
                asyncStdoutToPython("/get/data/model_catalog");
                asyncFetchFonts();
            } catch (err) {
                console.error(err);
            }
        };
        startPython();
    }, []);

    return null;
};

const useStartPython = () => {
    const { receiveRoutes } = useReceiveRoutes();

    const asyncStartPython = async () => {
        // 返事と通知が、出た順のまま 1 本の Channel に届く
        const channel = new Channel((message) => {
            try {
                receiveRoutes(message);
            } catch (error) {
                if (message?.endpoint === "/run/keyboard_sent" && typeof message.result?.submitted_message === "string") {
                    console.log(error, message.endpoint);
                } else {
                    console.log(error, message);
                }
            }
        });
        await invoke("connect_backend", { channel });
        return invoke("wait_for_backend");
    };

    return { asyncStartPython };
};

const useAsyncFetchFonts = () => {
    const { updateSelectableFontFamilyList } = useStore_SelectableFontFamilyList();
    const asyncFetchFonts = async () => {
        try {
            let fonts = await invoke("get_font_list");
            fonts = fonts.sort((a, b) => a.localeCompare(b, undefined, { sensitivity: "base" }));
            updateSelectableFontFamilyList(arrayToObject(fonts));
        } catch (error) {
            console.error("Error fetching fonts:", error);
        }
    };
    return { asyncFetchFonts };
};
