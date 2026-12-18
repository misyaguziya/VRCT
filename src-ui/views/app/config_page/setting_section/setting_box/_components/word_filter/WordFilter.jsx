import { useI18n } from "@useI18n";
import styles from "./WordFilter.module.scss";
import { _Entry } from "../_atoms/_entry/_Entry";
import { useState, useRef, useEffect, useCallback } from "react";
import { useStore_IsOpenedMicWordFilterList } from "@store";
import { useTranscription } from "@logics_configs";

export const WordFilter = () => {
    const { t } = useI18n();
    const { currentMicWordFilterList, updateMicWordFilterList, setMicWordFilterList } = useTranscription();
    const { currentIsOpenedMicWordFilterList, updateIsOpenedMicWordFilterList } = useStore_IsOpenedMicWordFilterList();

    return <WordListEditor current={currentMicWordFilterList} updateList={updateMicWordFilterList}
        setList={setMicWordFilterList} expanded={currentIsOpenedMicWordFilterList.data}
        onExpand={() => updateIsOpenedMicWordFilterList(true)} label={t("config_page.transcription.mic_word_filter.label")} />;
};

export const WordListEditor = ({ current, updateList, setList, expanded = true, onExpand, label, placeholder }) => {
    const { t } = useI18n();
    const [input_value, setInputValue] = useState("");
    const listSectionRef = useRef(null);
    const shouldScrollToBottomRef = useRef(false);

    const setListSectionRef = useCallback((node) => {
        listSectionRef.current = node;
        if (node) {
            node.scrollTop = node.scrollHeight;
            requestAnimationFrame(() => {
                if (listSectionRef.current) {
                    listSectionRef.current.scrollTop = listSectionRef.current.scrollHeight;
                }
            });
        }
    }, []);

    useEffect(() => {
        if (shouldScrollToBottomRef.current) {
            shouldScrollToBottomRef.current = false;
            requestAnimationFrame(() => {
                if (listSectionRef.current) {
                    listSectionRef.current.scrollTop = listSectionRef.current.scrollHeight;
                }
            });
        }
    }, [current.data, expanded]);

    const onChangeEntry = (e) => {
        setInputValue(e.target.value);
    };

    const handleEnterPressed = () => {
        if (!input_value || !input_value.trim()) return;
        addWords();
    };

    const addWords = () => {
        const words = input_value.split(",").map(word => word.trim()).filter(Boolean);
        const next = [...new Set([...current.data, ...words])];
        if (next.length > current.data.length) {
            shouldScrollToBottomRef.current = true;
            updateList(next);
            setList(next);
        }
        onExpand?.();
        setInputValue("");
    };

    const deleteAction = (word) => {
        const next = current.data.filter(item => item !== word);
        updateList(next);
        setList(next);
    };
    return (
        <div className={styles.container}>
            { expanded && current.data.length > 0 &&
                <div ref={setListSectionRef} className={styles.list_section_wrapper}>
                    {
                        current.data.map((item) => {
                            return <WordFilterItem value={item} key={item} deleteAction={deleteAction}/>;
                        })
                    }
                </div>
            }
            <div className={styles.entry_section_wrapper}>
                <_Entry width={placeholder ? "100%" : "30rem"} aria-label={label} placeholder={placeholder} onChange={onChangeEntry} onEnterPressed={handleEnterPressed} ui_variable={input_value}/>
                <button className={styles.add_button} onClick={addWords}>{t("config_page.transcription.mic_word_filter.add_button_label")}</button>
            </div>
        </div>
    );
};

import DeleteSvg from "@images/cancel.svg?react";
import clsx from "clsx";
const WordFilterItem = (props) => {
    const { t } = useI18n();
    const item_wrapper_class_names = clsx(styles["item_wrapper"]);
    const item_text_class_names = clsx(styles["item_text"]);

    return (
        <div className={item_wrapper_class_names}>
            <p className={item_text_class_names}>{props.value}</p>
            <button aria-label={t("config_page.transcription.mic_word_filter.remove_word", { word: props.value })} disabled={props.disabled} className={clsx(styles.action_button, styles.delete)} onClick={() => props.deleteAction(props.value)}>
                <DeleteSvg className={styles.delete_svg}/>
            </button>
        </div>
    );
};

import ArrowLeftSvg from "@images/arrow_left.svg?react";
export const WordFilterListToggleComponent = () => {
    const { t } = useI18n();
    const { currentIsOpenedMicWordFilterList, updateIsOpenedMicWordFilterList } = useStore_IsOpenedMicWordFilterList();
    const { currentMicWordFilterList } = useTranscription();

    const svg_class_names = clsx(styles["arrow_left_svg"], {
        [styles.to_down]: !currentIsOpenedMicWordFilterList.data,
        [styles.to_up]: currentIsOpenedMicWordFilterList.data
    });

    const OnclickFunction = () => {
        updateIsOpenedMicWordFilterList(!currentIsOpenedMicWordFilterList.data);
    };

    return (
        <div className={styles.toggle_button_container}>
            <p className={styles.words_count_text}>{t("config_page.transcription.mic_word_filter.count_desc", {count: currentMicWordFilterList.data.length} )}</p>
            <button className={styles.toggle_button_wrapper} onClick={OnclickFunction}>
                <ArrowLeftSvg className={svg_class_names}/>
            </button>
        </div>
    );
};