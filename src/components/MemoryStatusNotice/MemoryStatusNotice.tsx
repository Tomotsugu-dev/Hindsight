import { useState } from "react";
import { useTranslation } from "react-i18next";
import { relaunch } from "@tauri-apps/plugin-process";
import {
  ChevronDown,
  CircleArrowUp,
  Copy,
  Check,
  Minimize2,
  RefreshCw,
  RotateCw,
  TriangleAlert,
} from "lucide-react";
import type { MemoryFailure } from "../../api/hindsight";
import { logError } from "../../lib/logger";
import {
  setMemoryNoticeCollapsed,
  useMemoryNoticeCollapsed,
  useMemoryStatus,
} from "../../state/memoryStatus";
import { useUpdater } from "../../state/updater";
import { Button } from "../Button/Button";
import { IconButton } from "../Button/IconButton";
import { noticeKeys } from "./noticeText";
import styles from "./MemoryStatusNotice.module.css";

/**
 * The notice at the top of every page when the screen memory database is off at this start. It
 * says why, what still works, and what to do: update Hindsight when a newer version upgraded the
 * database, or restart it for the other reasons. The user can move it into the sidebar for this
 * start. Upgrading is shown only on the search and chat pages, not here.
 */
export function MemoryStatusNotice() {
  const status = useMemoryStatus();
  const collapsed = useMemoryNoticeCollapsed();
  if (status?.state !== "off" || collapsed) return null;
  return <OffNotice failure={status.failure} />;
}

function OffNotice({ failure }: { failure: MemoryFailure }) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  const [copied, setCopied] = useState(false);
  const [actionError, setActionError] = useState("");
  const keys = noticeKeys(failure);
  const newer = failure.kind === "newer";
  const Icon = newer ? CircleArrowUp : TriangleAlert;

  const restart = () => {
    setActionError("");
    relaunch().catch((e) => {
      logError("memoryStatus.restart", e);
      setActionError(t("components.memoryStatus.restartFailed", { msg: String(e) }));
    });
  };

  const copy = () => {
    const text = `screen memory: ${failure.step} failed (${failure.kind})\n${failure.detail}`;
    navigator.clipboard
      .writeText(text)
      .then(() => setCopied(true))
      .catch((e) => logError("memoryStatus.copy", e));
  };

  return (
    <div className={styles.wrap}>
      <section
        className={`${styles.notice} ${newer ? styles.newer : ""}`}
        role="status"
        aria-label={t(keys.title)}
      >
        <div className={styles.main}>
          <div className={styles.badge} aria-hidden>
            <Icon size={15} strokeWidth={2} />
          </div>
          <div className={styles.text}>
            <p className={styles.title}>{t(keys.title)}</p>
            <p className={styles.body}>{t(keys.body, keys.params)}</p>
            <p className={styles.effect}>{t("components.memoryStatus.effect")}</p>
            {newer ? <UpdateNote /> : null}
            {actionError ? <p className={styles.actionError}>{actionError}</p> : null}
          </div>
          <div className={styles.actions}>
            {newer ? (
              <UpdateButton />
            ) : (
              <Button variant="outline" size="sm" icon={RotateCw} onClick={restart}>
                {t("components.memoryStatus.restart")}
              </Button>
            )}
            <Button
              variant="ghost"
              size="sm"
              aria-expanded={open}
              onClick={() => {
                setOpen(!open);
                setCopied(false);
              }}
            >
              {t(open ? "components.memoryStatus.hideDetails" : "components.memoryStatus.details")}
              <ChevronDown
                size={13}
                strokeWidth={2}
                className={`${styles.chevron} ${open ? styles.chevronOpen : ""}`}
                aria-hidden
              />
            </Button>
            <IconButton
              size="sm"
              icon={Minimize2}
              label={t("components.memoryStatus.collapse")}
              onClick={() => setMemoryNoticeCollapsed(true)}
            />
          </div>
        </div>
        {open ? (
          <div className={styles.details}>
            <div className={styles.facts}>
              <span>
                {t("components.memoryStatus.stepLabel")}
                <strong>{t(keys.step)}</strong>
              </span>
              <span>
                {t("components.memoryStatus.reasonLabel")}
                <strong>{t(keys.reason)}</strong>
              </span>
            </div>
            <div className={styles.detailRow}>
              <code className={styles.detail} title={failure.detail}>
                {failure.detail}
              </code>
              <Button variant="outline" size="sm" icon={copied ? Check : Copy} onClick={copy}>
                {t(copied ? "components.memoryStatus.copied" : "components.memoryStatus.copy")}
              </Button>
            </div>
          </div>
        ) : null}
      </section>
    </div>
  );
}

/** Checks for an update. When one is found, the updater asks the user to install it. */
function UpdateButton() {
  const { t } = useTranslation();
  const { phase, checkNow } = useUpdater();
  const busy = phase === "checking" || phase === "installing";
  return (
    <Button
      variant="solid"
      tone="accent"
      size="sm"
      icon={RefreshCw}
      loading={busy}
      onClick={() => void checkNow()}
    >
      {t(busy ? "settings.about.update.checkingBtn" : "settings.about.update.checkBtn")}
    </Button>
  );
}

/** What the last update check found, under the text. */
function UpdateNote() {
  const { t } = useTranslation();
  const { phase } = useUpdater();
  if (phase === "uptodate") {
    return <p className={styles.effect}>{t("settings.about.update.status.uptodate")}</p>;
  }
  if (phase === "installing") {
    return <p className={styles.effect}>{t("settings.about.update.status.installing")}</p>;
  }
  if (phase === "error") {
    return <p className={styles.actionError}>{t("settings.about.update.status.error")}</p>;
  }
  return null;
}
