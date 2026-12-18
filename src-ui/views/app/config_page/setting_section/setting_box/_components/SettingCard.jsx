import styles from "./SettingCard.module.scss";
import { LabelComponent } from "./label_component/LabelComponent";

export const SettingCard = ({ label, desc, id, children }) => (
    <div className={styles.card} data-setting-id={id} data-setting-label={label}>
        <LabelComponent label={label} desc={desc} />
        <div className={styles.control}>{children}</div>
    </div>
);
