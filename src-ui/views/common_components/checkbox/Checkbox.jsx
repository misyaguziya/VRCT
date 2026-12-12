import clsx from "clsx";
import styles from "./Checkbox.module.scss";
export const Checkbox = ({
    label,
    variable,
    is_available = true,
    toggleFunction,
    size = "2.8rem",
    borderWidth = "0.2rem",
    padding = "1.8rem",
}) => {

    const wrapper_class_names = clsx(styles.checkbox_wrapper, {
        [styles.is_disabled]: !is_available,
        [styles.is_pending]: variable.state === "pending",
    });

    return (
        <div className={styles.checkbox_container}>
            <label
                className={wrapper_class_names}
                style={{
                    "--checkbox-size": size,
                    "--checkbox-border-width": borderWidth,
                    "--checkbox-padding": padding,
                }}
            >
                {variable.state === "pending" ? (
                    <span className={styles.loader}></span>
                ) : (
                    <input
                        type="checkbox"
                        aria-label={label}
                        checked={variable.data}
                        disabled={!is_available}
                        onClick={(e) => e.stopPropagation()}
                        onChange={() => {
                            if (toggleFunction) {
                                toggleFunction();
                            }
                        }}
                    />
                )}
                <span className={styles.cbx}>
                    <svg viewBox="0 0 12 12">
                        <polyline points="1.2 6.79411765 4.6 10.5 11.1 1.5" pathLength="1"></polyline>
                    </svg>
                </span>
            </label>
        </div>
    );
};
