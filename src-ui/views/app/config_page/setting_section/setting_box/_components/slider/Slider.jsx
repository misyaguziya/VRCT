import React, { useRef, useState, useEffect, useCallback } from "react";
import styles from "./Slider.module.scss";
import clsx from "clsx";
import { useSliderLogic } from "@logics_configs";

export const Slider = (props) => {
    const location = props.valueLabelDisplayLocation || "top";
    const {
        ui_value,
        onChangeFunction,
        onChangeCommittedFunction,
        marks
    } = useSliderLogic({
        variable: props.variable,
        setterFunction: props.setterFunction,
        setter_timing: props.setter_timing,
        postUpdateAction: props.postUpdateAction,
        min: props.min,
        max: props.max,
        step: props.step,
        show_label_values: props.show_label_values,
        marks_step: props.marks_step,
    });

    const isVertical = props.orientation === "vertical";
    const min = props.min !== undefined ? Number(props.min) : 0;
    const max = props.max !== undefined ? Number(props.max) : 100;
    const step = props.step == null ? null : Number(props.step);

    const trackRef = useRef(null);
    const [isDragging, setIsDragging] = useState(false);
    const [isHovered, setIsHovered] = useState(false);

    const decimalPlaces = step && step.toString().includes('.')
        ? step.toString().split('.')[1].length
        : 0;

    const [localValue, setLocalValue] = useState(ui_value);

    // Sync localValue with ui_value (from store) only when NOT dragging
    useEffect(() => {
        if (!isDragging) {
            setLocalValue(ui_value);
        }
    }, [ui_value, isDragging]);

    const calculateValue = useCallback((clientX, clientY) => {
        if (!trackRef.current) return localValue;
        const rect = trackRef.current.getBoundingClientRect();
        let percentage;
        if (isVertical) {
            let y = clientY - rect.top;
            y = Math.max(0, Math.min(y, rect.height));
            percentage = 1 - (y / rect.height);
        } else {
            let x = clientX - rect.left;
            x = Math.max(0, Math.min(x, rect.width));
            percentage = x / rect.width;
        }

        let rawValue = percentage * (max - min) + min;
        if (step) {
            const steps = Math.round((rawValue - min) / step);
            // Use decimalPlaces + 2 for intermediate to avoid rounding issues, then final toFixed(decimalPlaces)
            rawValue = parseFloat((steps * step + min).toFixed(decimalPlaces + 2));
            rawValue = parseFloat(rawValue.toFixed(decimalPlaces));
        }
        return Math.max(min, Math.min(rawValue, max));
    }, [isVertical, max, min, step, localValue, decimalPlaces]);

    const handlePointerDown = (e) => {
        if (props.disabled || e.button !== 0) return; // Only left click
        setIsDragging(true);
        const newValue = calculateValue(e.clientX, e.clientY);
        setLocalValue(newValue);
        if (newValue !== ui_value) {
            onChangeFunction(newValue);
        }
        e.preventDefault();

        // Ensure thumb gets focus-like behavior manually, though we rely on drag state
    };

    useEffect(() => {
        if (!isDragging) return;

        const handlePointerMove = (e) => {
            const newValue = calculateValue(e.clientX, e.clientY);
            setLocalValue(newValue);
            if (newValue !== ui_value) {
                onChangeFunction(newValue);
            }
        };

        const handlePointerUp = (e) => {
            setIsDragging(false);
            const newValue = calculateValue(e.clientX, e.clientY);
            setLocalValue(newValue);
            if (onChangeCommittedFunction) {
                onChangeCommittedFunction(newValue);
            }
        };

        window.addEventListener("pointermove", handlePointerMove);
        window.addEventListener("pointerup", handlePointerUp);

        return () => {
            window.removeEventListener("pointermove", handlePointerMove);
            window.removeEventListener("pointerup", handlePointerUp);
        };
    }, [isDragging, calculateValue, onChangeFunction, onChangeCommittedFunction, ui_value]);

    const handleMouseEnter = () => {
        setIsHovered(true);
    };

    const handleMouseLeave = () => {
        setIsHovered(false);
    };

    const percentage = Math.max(0, Math.min((localValue - min) / (max - min), 1)) * 100;

    const valueLabelStr = (() => {
        let displayValue = localValue;
        if (typeof props.valueLabelFunction === "function") {
            displayValue = props.valueLabelFunction(localValue);
        }

        if (typeof props.valueLabelFormat === "function") {
            return props.valueLabelFormat(displayValue);
        } else if (typeof props.valueLabelFormat === "string") {
            return props.valueLabelFormat.replace("value", displayValue);
        }

        return displayValue;
    })();
    const valueLabelDisplay = props.valueLabelDisplay || "auto";
    const showValueLabel = valueLabelDisplay === "on" || (valueLabelDisplay === "auto" && (isHovered || isDragging));

    return (
        <div
            className={clsx(
                styles.container,
                props.className,
                {
                    [styles.with_value]: props.showCurrentValue,
                    [styles.no_padding]: props.no_padding || props.is_break_point,
                }
            )}
            onMouseEnter={handleMouseEnter}
            onMouseLeave={handleMouseLeave}
        >
            <div
                className={clsx(styles.sliderRoot, {
                    [styles.vertical]: isVertical,
                    [styles.horizontal]: !isVertical,
                    [styles.dragging]: isDragging
                })}
                role={props.ariaLabel ? "slider" : undefined}
                aria-label={props.ariaLabel}
                aria-valuemin={props.ariaLabel ? min : undefined}
                aria-valuemax={props.ariaLabel ? max : undefined}
                aria-valuenow={props.ariaLabel ? localValue : undefined}
                aria-valuetext={props.ariaLabel ? String(valueLabelStr) : undefined}
                aria-disabled={props.disabled}
                tabIndex={props.ariaLabel && !props.disabled ? 0 : undefined}
                onKeyDown={props.ariaLabel ? e => {
                    if (props.disabled) return;
                    const delta = step ?? 1;
                    const keys = { Home: min, End: max, ArrowRight: localValue + delta, ArrowUp: localValue + delta,
                        ArrowLeft: localValue - delta, ArrowDown: localValue - delta };
                    if (!(e.key in keys)) return;
                    e.preventDefault();
                    const value = Number(Math.max(min, Math.min(max, keys[e.key])).toFixed(decimalPlaces));
                    setLocalValue(value);
                    onChangeFunction(value);
                } : undefined}
                // commit once when the key is released, not on every key repeat
                onKeyUp={props.ariaLabel ? e => {
                    if (props.disabled || !["Home", "End", "ArrowRight", "ArrowUp", "ArrowLeft", "ArrowDown"].includes(e.key)) return;
                    onChangeCommittedFunction?.(localValue);
                } : undefined}
                ref={trackRef}
                onPointerDown={handlePointerDown}
            >
                <div className={styles.rail}></div>
                {props.track !== false && (
                    <div
                        className={styles.track}
                        style={{
                            ...(isVertical ? { bottom: "0%", height: `${percentage}%` } : { left: "0%", width: `${percentage}%` })
                        }}
                    ></div>
                )}

                {marks && marks.map((mark, i) => {
                    const markPercent = Math.max(0, Math.min((mark.value - min) / (max - min), 1)) * 100;
                    const isActive = mark.value <= localValue;
                    return (
                        <div
                            key={i}
                            className={clsx(styles.mark, { [styles.markActive]: isActive })}
                            style={{
                                ...(isVertical ? { bottom: `${markPercent}%` } : { left: `${markPercent}%` })
                            }}
                        >
                            {mark.label && (
                                <span className={clsx(styles.markLabel, { [styles.markLabelActive]: isActive })}>
                                    {mark.label}
                                </span>
                            )}
                        </div>
                    );
                })}

                <div
                    className={clsx(styles.thumb, { [styles.thumbActive]: isDragging })}
                    style={{
                        ...(isVertical ? { bottom: `${percentage}%` } : { left: `${percentage}%` })
                    }}
                >
                    <div className={clsx(styles.valueLabel, styles[`location-${location}`], {
                        [styles.valueLabelOpen]: showValueLabel && !props.showCurrentValue
                    })}>
                        <span className={styles.valueLabelLabel}>{valueLabelStr}</span>
                    </div>
                </div>
            </div>
            {props.showCurrentValue && <span className={styles.current_value}>{valueLabelStr}</span>}
        </div>
    );
};
