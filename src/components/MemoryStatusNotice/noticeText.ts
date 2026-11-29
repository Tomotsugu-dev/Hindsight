import type { MemoryFailure } from "../../api/hindsight";

const BASE = "components.memoryStatus";

export interface NoticeKeys {
  title: string;
  /** What happened and what to do */
  body: string;
  params?: Record<string, string>;
  /** The names in the details */
  step: string;
  reason: string;
}

/** Picks the i18n keys that the off notice shows for `failure`. */
export function noticeKeys(failure: MemoryFailure): NoticeKeys {
  const names = {
    step: `${BASE}.step.${failure.step}`,
    reason: `${BASE}.reason.${failure.kind}`,
  };
  if (failure.kind === "newer") {
    const version = failure.appVersion;
    return {
      title: `${BASE}.newerTitle`,
      ...(version
        ? { body: `${BASE}.body.newer`, params: { version } }
        : { body: `${BASE}.body.newerUnknown` }),
      ...names,
    };
  }
  const body =
    failure.kind === "diskFull"
      ? failure.step === "open"
        ? "diskFullOpen"
        : "diskFullMigrate"
      : failure.kind === "other"
        ? "ioError"
        : failure.kind;
  return { title: `${BASE}.offTitle`, body: `${BASE}.body.${body}`, ...names };
}
