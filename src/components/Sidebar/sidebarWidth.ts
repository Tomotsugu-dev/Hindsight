import type { SidebarStyle } from "../../lib/theme";

/** Icons only: wide enough for the macOS window buttons, which sit over the top of the sidebar. */
const ICONS_ONLY_WIDTH = 72;

/** Item and sidebar padding around a label, plus 4 px to spare. */
const LABEL_ROOM = 52;

/** An item's icon and the gap after it. */
const ICON_ROOM = 34;

/** Leaves room for the product name next to the logo. */
const MIN_WIDTH = 160;

/** Keeps a long plugin name from making the sidebar very wide. */
const MAX_WIDTH = 220;

/**
 * Returns the sidebar width in px for the given style and longest label width.
 *
 * With labels, the sidebar fits its longest label in the current language, so no label is cut off
 * and no language gets empty space.
 */
export function sidebarWidth(style: SidebarStyle, longestLabel: number): number {
  if (style === "icons") return ICONS_ONLY_WIDTH;
  const room = style === "text" ? LABEL_ROOM : LABEL_ROOM + ICON_ROOM;
  return Math.min(MAX_WIDTH, Math.max(MIN_WIDTH, Math.ceil(longestLabel) + room));
}
