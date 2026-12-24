import { useI18n } from "@useI18n";
import { Channel, invoke } from "@tauri-apps/api/core";
import { Command } from "@tauri-apps/plugin-shell";
import { useEffect, useRef } from "react";

import { useStdoutToPython } from "@useStdoutToPython";
import { useReceiveRoutes } from "@useReceiveRoutes";
import { store, useStore_SelectableFontFamilyList } from "@store";
import { arrayToObject } from "@utils";

import {
    useNotificationStatus,
} from "@logics_common";

export const StartPythonController = () => {
    const { asyncStartPython } = useStartPython();
    const hasRunRef = useRef(false);
    const watchdogIntervalIdRef = useRef(null);
    const { asyncFetchFonts } = useAsyncFetchFonts();
    const { asyncStdoutToPython } = useStdoutToPython();

    useEffect(() => {
        if (hasRunRef.current) {
            return () => {
                if (watchdogIntervalIdRef.current !== null) {
                    clearInterval(watchdogIntervalIdRef.current);
                    watchdogIntervalIdRef.current = null;
                }
            };
        }

        // StrictMode で effect が再実行されても sidecar 起動を二重化しない。
        // 非同期処理の完了前に cleanup が走るため、interval ID は effect の
        // ローカル変数ではなく ref で保持する。
        hasRunRef.current = true;
        const startPython = async () => {
            try {
                await asyncStartPython();
                if (!store.is_backend_in_app && watchdogIntervalIdRef.current === null) {
                    watchdogIntervalIdRef.current = startFeedingToWatchDogController(asyncStdoutToPython);
                }
                asyncStdoutToPython("/get/data/ui_language");
                asyncStdoutToPython("/get/data/model_catalog");
                asyncFetchFonts();
            } catch (err) {
                console.error(err);
            }
        };
        startPython();

        return () => {
            if (watchdogIntervalIdRef.current !== null) {
                clearInterval(watchdogIntervalIdRef.current);
                watchdogIntervalIdRef.current = null;
            }
        };
    }, []);

    return null;
};

const useStartPython = () => {
    const { i18n } = useI18n();
    const { receiveRoutes } = useReceiveRoutes();
    const { showNotification_Success, showNotification_Error } = useNotificationStatus();

    const asyncStartPython = async () => {
        // バックエンドが VRCT.exe の中にある版: 返事と通知が、出た順のまま 1 本の Channel に届く
        const channel = new Channel((message) => {
            store.is_backend_in_app = true; // 最初の通知は、下の返事より先に届くことがある
            try {
                receiveRoutes(message);
            } catch (error) {
                console.log(error, message);
            }
        });
        store.is_backend_in_app = await invoke("connect_backend", { channel });
        if (store.is_backend_in_app) return invoke("wait_for_backend");

        const command = Command.sidecar("bin/VRCT-sidecar");
        command.on("error", error => console.error(`error: "${error}"`));
        command.stdout.on("data", (line) => {
            // Windows上のPython(CRLF)とTauriのread_line(\rまたは\nで区切る仕様)により、
            // バッファ境界等で改行単体('\n')が空行として渡ることがある。
            // JSON内の改行はエスケープされるためデータ欠落ではなく、パースエラーを防ぐため空行はスキップする。
            if (typeof line === "string" && line.trim() === "") {
                console.debug("Empty line received from sidecar stdout:", JSON.stringify(line));
                return;
            }

            let parsed_data = "";
            try {
                parsed_data = JSON.parse(line);
                receiveRoutes(parsed_data);
            } catch (error) {
                console.log(error, line);
            }
        });
        command.stderr.on("data", line => {
            // Python の warnings.warn() は既定で stderr に書き出される。良性の警告
            // (FutureWarning 等: 依存ライブラリの将来非互換の予告など) まで致命的な
            // エラー通知に昇格させると、実際にはクラッシュしていないのに
            // 「An error occurred」ダイアログが出てしまう。警告行はログに残すだけにする。
            if (typeof line === "string" && /\b[A-Za-z]*Warning: /.test(line)) {
                console.warn("stderr (warning, ignored)", line);
                return;
            }
            showNotification_Error(
                `${i18n.t("common_error.restart")} ${JSON.stringify(line)}`, { hide_duration: null }
            );
            console.error("stderr", line);
        });
        const backend_subprocess = await command.spawn();
        store.backend_subprocess = backend_subprocess;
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

const startFeedingToWatchDogController = (asyncStdoutToPython) => {
    return setInterval(() => {
        asyncStdoutToPython("/run/feed_watchdog");
    }, 20000); // 20000ミリ秒 = 20秒
};
