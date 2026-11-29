import { useTranslation } from "react-i18next";
import { LoaderCircle, type LucideIcon } from "lucide-react";
import { useMemoryNoticeCollapsed } from "../../state/memoryStatus";
import { Button } from "../Button/Button";
import { showMemoryNotice } from "./showNotice";
import styles from "./MemoryPageState.module.css";

/**
 * Takes the place of a page that needs screen memory while its database is upgrading. `body`
 * says what the page can do once the upgrade is done.
 */
export function MemoryUpgradingCard({ body }: { body: string }) {
  const { t } = useTranslation();
  return (
    <>
      <section className={styles.card} role="status" aria-live="polite">
        <div className={styles.badge} aria-hidden>
          <LoaderCircle size={16} strokeWidth={2.2} className={styles.spin} />
        </div>
        <div className={styles.text}>
          <p className={styles.title}>{t("components.memoryStatus.upgradingTitle")}</p>
          <p className={styles.body}>{body}</p>
        </div>
        <div className={styles.track} aria-hidden>
          <div className={styles.bar} />
        </div>
      </section>
      <p className={styles.note}>{t("components.memoryStatus.upgradingNote")}</p>
    </>
  );
}

/**
 * Takes the place of a page that needs screen memory while it is off. The notice at the top says
 * why; when the user has moved it into the sidebar, a button brings it back.
 */
export function MemoryOffState({ icon: Icon, title }: { icon: LucideIcon; title: string }) {
  const { t } = useTranslation();
  const collapsed = useMemoryNoticeCollapsed();
  return (
    <div className={styles.off}>
      <div className={styles.offIcon} aria-hidden>
        <Icon size={18} strokeWidth={1.9} />
      </div>
      <p className={styles.offTitle}>{title}</p>
      {collapsed ? (
        <Button variant="ghost" tone="accent" size="sm" onClick={showMemoryNotice}>
          {t("components.memoryStatus.showNotice")}
        </Button>
      ) : (
        <p className={styles.offHint}>{t("components.memoryStatus.offHint")}</p>
      )}
    </div>
  );
}
