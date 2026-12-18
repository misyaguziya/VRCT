import clsx from "clsx";
import React, { useRef, forwardRef, useImperativeHandle } from "react";
import styles from "./_Entry.module.scss";

const _Entry = forwardRef((props, ref) => {
    const inputRef = useRef();

    useImperativeHandle(ref, () => ({
        focus: () => {
            inputRef.current.focus();
        },
        blur: () => {
            inputRef.current.blur();
        }
    }));
    const is_disabled = props.is_disabled || false;
    const input_class_names = clsx(styles.entry_input_area, {
        [styles.is_disabled]: is_disabled,
    });
    const input_wrapper_class_names = clsx(styles.entry_wrapper, {
        [styles.is_activated]: props.is_activated,
    });

    const handleKeyDown = (e) => {
        props.onKeyDown?.(e);
        if (
            e.key === "Enter" &&
            !e.nativeEvent.isComposing &&
            e.keyCode !== 229
        ) {
            props.onEnterPressed?.(e);
        }
    };

    return (
        <div
            className={styles.entry_container}
            style={{width: props.width || "100%" }}
        >
            <div className={input_wrapper_class_names}>
                <input
                    type={props.type || "text"}
                    aria-label={props["aria-label"]}
                    inputMode={props.inputMode}
                    ref={inputRef}
                    placeholder={props.placeholder ? props.placeholder : ""}
                    className={input_class_names}
                    value={props.ui_variable ?? ""}
                    onChange={(e) => props.onChange?.(e)}
                    onFocus={(e) => props.onFocus?.(e)}
                    onBlur={(e) => props.onBlur?.(e)}
                    onKeyDown={handleKeyDown}
                    onKeyUp={(e) => props.onKeyUp?.(e)}
                    onWheel={(e) => {
                        props.onWheel?.(e);
                        e.currentTarget.blur();
                    }}
                    readOnly={props.readOnly === true ? true : false}
                    disabled={is_disabled}
                />
            </div>
        </div>
    );
});

_Entry.displayName = "_Entry";

export { _Entry };