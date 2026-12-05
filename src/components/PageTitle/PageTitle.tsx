import type { CSSProperties, ReactNode } from "react";
import { useLocation } from "react-router-dom";
import { navItemForPath } from "../../config/nav";
import styles from "./PageTitle.module.css";

interface PageTitleProps {
  /** The page's own style for the heading */
  className?: string;
  children: ReactNode;
}

/**
 * A page's heading, with the icon and color of the sidebar item highlighted on this page in
 * front of it, so the color shows which page this is.
 *
 * Pages that no sidebar item belongs to, such as plugin pages, show only the heading.
 */
export function PageTitle({ className, children }: PageTitleProps) {
  const { pathname } = useLocation();
  const item = navItemForPath(pathname);
  const Icon = item?.icon;

  return (
    <div className={styles.row}>
      {item && Icon ? (
        <span
          className={styles.icon}
          data-part="page-icon"
          style={{ "--page-color": item.color } as CSSProperties}
          aria-hidden
        >
          <Icon size={20} strokeWidth={1.85} />
        </span>
      ) : null}
      <h1 className={className}>{children}</h1>
    </div>
  );
}
