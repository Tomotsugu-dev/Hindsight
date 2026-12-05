import { Fragment, useEffect, useLayoutEffect, useRef, useState } from "react";
import { useLocation, useNavigate } from "react-router-dom";
import { useTranslation } from "react-i18next";
import { Cloud, CloudOff, Puzzle } from "lucide-react";
import { NAV_ITEMS, ROUTES } from "../../config/nav";
import type { NavGroup } from "../../types/nav";
import { NavItem } from "./NavItem";
import { StatusFooter } from "./StatusFooter";
import { MemoryOffChip } from "./MemoryOffChip";
import { useCaptureStatus } from "../../hooks/useCaptureStatus";
import { api, type AuthState } from "../../api/hindsight";
import { usePluginPages } from "../../state/pluginPages";
import { usePluginIcons } from "../../state/pluginIcons";
import { usePluginsSeen } from "../../state/pluginsSeen";
import { loadSyncStatus, setSyncPaused, useSyncPaused } from "../../state/syncPaused";
import { subscribeTheme } from "../../lib/theme";
import logoUrl from "../../assets/logo-small.svg";
import styles from "./Sidebar.module.css";

// 分组标题 i18n key 映射
const GROUP_TITLE_KEY: Record<NavGroup, string> = {
  primary: "nav.groups.primary",
  ai: "nav.groups.ai",
  data: "nav.groups.data",
  system: "nav.groups.system",
};

interface PillStyle {
  top: number;
  height: number;
  visible: boolean;
}

export function Sidebar() {
  const groups: NavGroup[] = ["primary", "ai", "data", "system"];
  const location = useLocation();
  const navigate = useNavigate();
  const { t, i18n } = useTranslation();
  const { status, toggle } = useCaptureStatus();
  const pluginsSeen = usePluginsSeen();
  // Only pages that open in the main window are here; the others open in their own window from the
  // settings
  const pluginPages = (usePluginPages() ?? []).filter((p) => p.opensIn === "main");
  const pluginKey = pluginPages.map((p) => p.id).join(",");
  const pluginIcons = usePluginIcons();

  // 云同步登录状态：周期性刷新 + 窗口聚焦时立刻刷一次
  const [auth, setAuth] = useState<AuthState | null>(null);
  const paused = useSyncPaused();
  useEffect(() => {
    const fetch = () => {
      api
        .authStatus()
        .then(setAuth)
        .catch(() => {});
      loadSyncStatus().catch(() => {});
    };
    fetch();
    const interval = window.setInterval(fetch, 60_000);
    const onFocus = () => fetch();
    window.addEventListener("focus", onFocus);
    return () => {
      window.clearInterval(interval);
      window.removeEventListener("focus", onFocus);
    };
  }, []);
  const signedIn = auth?.signedIn ?? false;
  // A pause only shows while signed in: signed out, there is no sync to pause.
  const syncPaused = signedIn && paused;
  // 同步行文案：登录后显示账号（Google 的邮箱，WebDAV 的用户名；缺省 fallback 已连接），
  // 未登录显示"未登录"
  const account = auth?.backend === "webdav" ? auth.webdavUser : auth?.email;
  const syncLabel = !signedIn
    ? t("sidebar.sync.signedOut")
    : syncPaused
      ? t("sidebar.sync.paused")
      : (account ?? t("sidebar.sync.connected"));
  const cloudTitle = !signedIn
    ? t("sidebar.sync.title")
    : syncPaused
      ? t("sidebar.sync.resume")
      : t("sidebar.sync.pause");
  // The cloud pauses or resumes background sync; signed out, it opens the Devices page.
  const onCloudClick = () => {
    if (!signedIn) {
      void navigate(ROUTES.devices);
      return;
    }
    setSyncPaused(!paused).catch(() => {});
  };

  const captureUI: "ok" | "idle" | "error" = !status
    ? "ok"
    : status.lastError
      ? "error"
      : status.running
        ? "ok"
        : "idle";

  const navRef = useRef<HTMLElement | null>(null);
  const [pill, setPill] = useState<PillStyle>({ top: 0, height: 0, visible: false });
  const [animated, setAnimated] = useState(false);
  // Counts theme and density changes. Both can change the space between items, which moves
  // the active item, so the pill is measured again
  const [lookVersion, setLookVersion] = useState(0);
  useEffect(() => subscribeTheme(() => setLookVersion((n) => n + 1)), []);

  useLayoutEffect(() => {
    const nav = navRef.current;
    if (!nav) return;

    const measure = () => {
      const active = nav.querySelector<HTMLElement>('[aria-current="page"]');
      if (!active) {
        setPill((p) => ({ ...p, visible: false }));
        return;
      }
      setPill({
        top: active.offsetTop,
        height: active.offsetHeight,
        visible: true,
      });
    };
    measure();

    // With reduced motion on, global.css turns every style change into a 1ms transition, so the
    // spacing read above can still be the old one. Read it again when those transitions end
    let current = true;
    const running = nav.getAnimations({ subtree: true });
    if (running.length > 0) {
      void Promise.allSettled(running.map((animation) => animation.finished)).then(() => {
        if (current) measure();
      });
    }
    return () => {
      current = false;
    };
    // The plugin group can show up above the active item after the first render
  }, [location.pathname, pluginKey, lookVersion]);

  useEffect(() => {
    if (pill.visible && !animated) {
      const id = requestAnimationFrame(() => setAnimated(true));
      return () => cancelAnimationFrame(id);
    }
  }, [pill.visible, animated]);

  // 侧栏宽度按"当前语言最长导航标签的真实文字宽"取最短适配——每种语言各自贴合，不截断、
  // 也不为最长语言留空白；以后加新语言也自动。scrollWidth 拿的是完整文字宽（即便 CSS
  // 省略号截断也准）；+86 = icon + gap + 各层 padding 的固定 chrome(82) 再留 4px 余量；
  // 下限 160 保证品牌 "Backglance" 不被挤掉（14px 系统字体约 75px，下限时留给它 86px）。
  useLayoutEffect(() => {
    const nav = navRef.current;
    if (!nav) return;
    const measure = () => {
      let maxLabel = 0;
      for (const el of nav.querySelectorAll<HTMLElement>("[data-sb-label]")) {
        // A badge such as "New" does not shrink, so the label gets only what is left
        const badge = el.parentElement?.querySelector<HTMLElement>("[data-sb-badge]");
        const gap = badge ? parseFloat(getComputedStyle(el.parentElement!).columnGap) || 0 : 0;
        maxLabel = Math.max(maxLabel, el.scrollWidth + (badge ? badge.offsetWidth + gap : 0));
      }
      if (maxLabel === 0) return;
      const width = Math.min(220, Math.max(160, Math.ceil(maxLabel) + 86));
      document.documentElement.style.setProperty("--sidebar-width", `${width}px`);
    };
    measure();
    // 首屏 Inter / CJK 字体异步加载，加载完字宽会变 → 再量一次
    void document.fonts?.ready.then(measure).catch(() => {});
  }, [i18n.language, pluginsSeen]);

  return (
    <aside className={styles.sidebar} data-part="sidebar">
      <div className={styles.brand} data-tauri-drag-region>
        <img className={styles.logoMark} src={logoUrl} alt="" aria-hidden draggable={false} />
        <span className={styles.logoText}>Backglance</span>
      </div>

      {/* Logo 下方独立一行：账户/云同步入口（沿用 footer .row 同款样式）。
          Two targets: the cloud pauses or resumes sync, the label opens the Devices page. */}
      <div className={styles.accountRow}>
        <button
          type="button"
          className={`${styles.iconWrap} ${styles.cloudButton}`}
          onClick={onCloudClick}
          aria-label={cloudTitle}
          aria-pressed={signedIn ? syncPaused : undefined}
          title={cloudTitle}
        >
          {signedIn ? (
            <Cloud
              size={18}
              strokeWidth={1.75}
              className={syncPaused ? styles.cloud : `${styles.cloud} ${styles.cloudOn}`}
              aria-hidden
            />
          ) : (
            <CloudOff size={18} strokeWidth={1.75} className={styles.cloud} aria-hidden />
          )}
        </button>
        <button
          type="button"
          className={`${styles.text} ${styles.accountLink} ${
            signedIn && !syncPaused ? styles.textOn : ""
          }`}
          onClick={() => navigate(ROUTES.devices)}
          aria-label={t("sidebar.sync.aria")}
          title={t("sidebar.sync.title")}
        >
          {syncLabel}
        </button>
      </div>

      <nav className={styles.nav} ref={navRef}>
        <div
          className={`${styles.pill} ${animated ? styles.pillAnimated : ""}`}
          style={{
            transform: `translate3d(0, ${pill.top}px, 0)`,
            height: pill.height,
            opacity: pill.visible ? 1 : 0,
          }}
          aria-hidden
        />

        {groups.map((group) => {
          const items = NAV_ITEMS.filter((item) => item.group === group);
          if (items.length === 0) return null;

          return (
            <Fragment key={group}>
              <div className={styles.section}>
                <div className={styles.sectionTitle}>{t(GROUP_TITLE_KEY[group])}</div>
                <div className={styles.sectionItems}>
                  {items.map((item) => (
                    <NavItem
                      key={item.path}
                      to={item.path}
                      label={t(item.labelKey)}
                      Icon={item.icon}
                      color={item.color}
                      end={item.end}
                      badge={
                        item.path === ROUTES.settings && !pluginsSeen
                          ? t("plugins.newBadge")
                          : undefined
                      }
                    />
                  ))}
                </div>
              </div>
              {/* Plugins go under 统计; the group is left out when no plugin has a place here */}
              {group === "primary" && pluginPages.length > 0 ? (
                <div className={styles.section}>
                  <div className={styles.sectionTitle}>{t("nav.groups.plugins")}</div>
                  <div className={styles.sectionItems}>
                    {pluginPages.map((page) => (
                      <NavItem
                        key={page.id}
                        to={`${ROUTES.plugin}/${page.id}`}
                        label={page.name}
                        Icon={Puzzle}
                        iconSrc={pluginIcons[page.id]}
                        color="#eab308"
                      />
                    ))}
                  </div>
                </div>
              ) : null}
            </Fragment>
          );
        })}
      </nav>

      <MemoryOffChip />
      <StatusFooter captureStatus={captureUI} onToggleCapture={toggle} />
    </aside>
  );
}
