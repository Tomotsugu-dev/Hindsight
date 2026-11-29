import { useTranslation } from "react-i18next";
import { TriangleAlert } from "lucide-react";
import {
  setMemoryNoticeCollapsed,
  useMemoryNoticeCollapsed,
  useMemoryStatus,
} from "../../state/memoryStatus";
import styles from "./MemoryOffChip.module.css";

/**
 * Takes the place of the screen memory off notice after the user moves it into the sidebar. A
 * click brings the notice back at the top of the page.
 */
export function MemoryOffChip() {
  const { t } = useTranslation();
  const status = useMemoryStatus();
  const collapsed = useMemoryNoticeCollapsed();
  if (status?.state !== "off" || !collapsed) return null;

  const expand = () => {
    setMemoryNoticeCollapsed(false);
    // The notice is at the top of the content, which may be scrolled down
    document
      .querySelector<HTMLElement>('[data-part="content"]')
      ?.scrollTo({ top: 0, behavior: "smooth" });
  };

  const label = t("components.memoryStatus.chipAria");
  return (
    <div className={styles.wrap}>
      <button
        type="button"
        className={styles.chip}
        onClick={expand}
        aria-label={label}
        title={label}
      >
        <TriangleAlert size={12} strokeWidth={2.2} className={styles.icon} aria-hidden />
        <span className={styles.text}>{t("components.memoryStatus.chip")}</span>
      </button>
    </div>
  );
}
