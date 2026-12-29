import { useState } from "react";
import { useI18n } from "@useI18n";
import clsx from "clsx";
import styles from "./MessageContainer.module.scss";
import { MessageSubMenuContainer } from "./message_sub_menu_container/MessageSubMenuContainer";
import { useMessage } from "@logics_common";
import { useAppearance } from "@logics_configs";
import { store } from "@store";

export const MessageContainer = ({ entry }) => {
    const { messages, status, category, created_at, source } = entry;
    const { t } = useI18n();
    const {
        resendMessage,
        messageInputFromHistory,
        updateMessageInputValue,
    } = useMessage();
    const { currentShowResendButton } = useAppearance();
    const [is_hovered, setIsHovered] = useState(false);
    const [is_locked, setIsLocked] = useState(false);

    const resendFunction = () => {
        resendMessage(entry);
    };
    const editFunction = () => {
        updateMessageInputValue(messageInputFromHistory(entry));
    };

    const handleMouseEnter = () => {
        if (!is_locked) {
            setIsHovered(true);
        }
    };

    const handleMouseLeave = () => {
        setIsHovered(false);
        setIsLocked(false);
    };

    const lockHoverState = () => {
        setIsHovered(false);
        setIsLocked(true);
    };

    const is_translation_exist = messages.translations?.length > 0;
    const is_pending = status === "pending";
    const is_sent_message = category === "sent";
    const is_system_message = category === "system";
    const is_ocr_message = source === "ocr";
    const category_text = is_sent_message
        ? t("main_page.message_log.sent")
        : is_system_message
        ? t("main_page.message_log.system")
        : is_ocr_message
        ? t("main_page.message_log.received_ocr", { ocr: t("main_page.ocr") })
        : t("main_page.message_log.received");

    const message_type_class_name = clsx({
        [styles.sent_message]: is_sent_message,
        [styles.received_message]: !is_sent_message && !is_system_message,
        [styles.system_message]: is_system_message,
    });

    return (
        <div
            className={clsx(styles.container, message_type_class_name)}
            onMouseEnter={handleMouseEnter}
            onMouseLeave={handleMouseLeave}
        >
            <div className={clsx(styles.message_wrapper, message_type_class_name)}>
                <div className={clsx(styles.info_box, message_type_class_name)}>
                    <p className={styles.time}>{created_at}</p>
                    <p className={clsx(styles.category, message_type_class_name, { [styles.ocr_category]: is_ocr_message })}>{category_text}</p>
                    {is_sent_message && is_pending && <span className={styles.loader}></span>}
                </div>
                <div className={clsx(styles.message_box, message_type_class_name)}>
                    {is_system_message ? (
                        <p className={styles.message_main_system}>{messages.original.message}</p>
                    ) : is_translation_exist ? (
                        <WithTranslatedMessages messages={messages} />
                    ) : (
                        <OriginalMessage messages={messages} />
                    )}
                </div>
            </div>
            {/* VRパネルでは、レーザーの誤操作で過去のメッセージを再送しないよう出さない */}
            {currentShowResendButton.data && is_sent_message && is_hovered && !store.is_vr_panel ? (
                <MessageSubMenuContainer
                    setIsHovered={lockHoverState}
                    resendFunction={resendFunction}
                    editFunction={editFunction}
                />
            ) : null}
        </div>
    );
};

// className: 段落の見た目 (VR の字幕が大きさと色を変えるため)
export const MessageWithTransliteration = ({ item, className = styles.message_main }) => {
    // VR 画面では title の吹き出しを出さない: 撮った絵には入らず、デスクトップに窓として出る
    const title = hepburn => (store.is_vr_panel ? undefined : hepburn);
    const renderTokenNode = (token, key) => {
        const orig = token.orig ?? "";
        const hira = token.hira ?? "";
        const hepburn = token.hepburn ?? "";

        // Only hovered romaji if it exists. (No ruby cuz 'orig' and 'hira' are same.)
        if (hira && hira === orig && hepburn) {
            return (
                <span key={key} title={title(hepburn)} className={styles.with_hepburn}>
                    {orig}
                </span>
            );
        }

        // Ruby hiragana and hovered romaji.
        if (hira && hepburn) {
            return (
                <ruby key={key} title={title(hepburn)} className={styles.with_hepburn}>
                    {orig}
                    <rt>{hira}</rt>
                </ruby>
            );
        }

        // Ruby romaji or hiragana.
        if (hepburn || hira) {
            const ruby = hepburn ? hepburn : hira;
            if (ruby !== orig) {
                return (
                    <ruby key={key} className={styles.ruby}>
                        {orig}
                        <rt>{ruby}</rt>
                    </ruby>
                );
            };
        }

        // Nothing. Original only.
        return (
            <span key={key} className={styles.original_only}>
                {orig}
            </span>
        );
    };

    if (!item.transliteration?.length) {
        return <p className={className}>{item.message}</p>;
    }

    return (
        <p className={className}>
            {item.transliteration.map((token, idx) => renderTokenNode(token, idx))}
        </p>
    );
};

const OriginalMessage = ({ messages }) => {
    return (
        <>
            <MessageWithTransliteration item={messages.original} />
        </>
    );
};

const WithTranslatedMessages = ({ messages }) => {
    return (
        <>
            <p className={styles.message_second}>{messages.original.message}</p>
            {messages.translations.map((item, idx) => (
                <div key={idx}>
                    <MessageWithTransliteration item={item} />
                </div>
            ))}
        </>
    );
};
