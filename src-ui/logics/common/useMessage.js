import {
    useStore_MessageLogs,
    useStore_MessageInputValue,
    store,
} from "@store";

import { useStdoutToPython } from "@useStdoutToPython";
import { useI18n } from "@useI18n";
import { transcriptionNotice } from "./transcriptionNotice.js";

const COOLDOWN = 2000; // 2 seconds

// Keep the resend text on the local entry and out of the VR panel's serialized log.
const submittedInput = Symbol("submittedMessage");
const messageInputFromHistory = entry => entry[submittedInput] ?? entry.messages.original.message;

export const useMessage = () => {
    const { currentMessageLogs, addMessageLogs, updateMessageLogs } = useStore_MessageLogs();
    const { currentMessageInputValue, updateMessageInputValue } = useStore_MessageInputValue();
    const { asyncStdoutToPython } = useStdoutToPython();
    const { i18n } = useI18n();

    const sendMessage = (message) => {
        const uuid = crypto.randomUUID();
        const send_message_object = {
            id: uuid,
            message: message,
        };
        asyncStdoutToPython("/run/send_message_box", send_message_object);

        addMessageLogs({
            id: uuid,
            category: "sent",
            status: "pending",
            created_at: generateTimeData(),
            [submittedInput]: message,
            messages: {
                original: { message: message, transliteration: [] },
                translations: [],
            },
        });
    };

    const resendMessage = entry => sendMessage(messageInputFromHistory(entry));

    const addSystemMessageLog = (message) => {
        const uuid = crypto.randomUUID();
        const date = generateTimeData();

        addMessageLogs({
            id: uuid,
            category: "system",
            status: "system",
            created_at: date,
            messages: {
                original: { message: message, transliteration: [] },
                translations: [],
            },
        });
    };

    const addSystemMessageLog_FromBackend = (payload) => {
        // The backend channel keeps this callback from startup, before the UI language is loaded.
        addSystemMessageLog(transcriptionNotice(payload, (key, options) => i18n.t(key, options)));
    };

    const updateSentMessageLogById = (payload) => {
        updateMessageLogs(updateItemById(payload.id, payload));
    };

    const addSentMessageLog = (payload, submittedMessage) => {
        const message_object = generateMessageObject(payload, "sent");
        if (typeof submittedMessage === "string") {
            message_object[submittedInput] = submittedMessage;
        }
        updateMessageLogs((current) => [...current.data, message_object]);
    };

    const addReceivedMessageLog = (payload) => {
        const message_object = generateMessageObject(payload, "received");
        updateMessageLogs((current) => [...current.data, message_object]);
    };

    const startTyping = () => {
        const now = Date.now();
        if (now - store.last_executed_time_startTyping >= 2000) {
            store.last_executed_time_startTyping = now;
            asyncStdoutToPython("/run/typing_message_box");
        }
    };

    const stopTyping = () => {
        asyncStdoutToPython("/run/stop_typing_message_box");
    };

    return {
        currentMessageLogs,
        sendMessage,
        resendMessage,
        messageInputFromHistory,
        addSystemMessageLog,
        addSystemMessageLog_FromBackend,
        updateSentMessageLogById,
        addSentMessageLog,
        addReceivedMessageLog,

        currentMessageInputValue,
        updateMessageInputValue,

        startTyping,
        stopTyping,
    };
};

const generateTimeData = () => {
    return new Date().toLocaleTimeString(
        "ja-JP",
        { hour12: false, hour: "2-digit", minute: "2-digit" }
    );
};

const generateMessageObject = (data, category, status = "ok") => {
    return {
        id: data.id ?? crypto.randomUUID(),
        created_at: generateTimeData(),
        category: category,
        status: status,
        source: data.source,
        messages: {
            original: data.original,
            translations: data.translations ?? [],
        },
    };
};

const updateItemById = (id, updated_data) => (current_items) => {
    return current_items.data.map(item => {
        if (item.id === id) {
            if (updated_data.messages) {
                return { ...item, ...updated_data, created_at: item.created_at };
            }
            const original = updated_data.original && updated_data.original.message !== item.messages.original.message
                ? updated_data.original : item.messages.original;
            return {
                ...item,
                status: "ok",
                messages: {
                    ...item.messages,
                    original,
                    translations: updated_data.translations ?? item.messages.translations,
                },
            };
        }
        return item;
    });
};
