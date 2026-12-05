import { useLayoutEffect, useState } from "react";
import { Check, ChevronDown, type LucideIcon } from "lucide-react";
import { usePicker } from "../../hooks/usePicker";
import type { ControlSize } from "../Button/Button";
import { menuSize, placeMenu, type MenuPlacement } from "./menuPlacement";
import styles from "./SimplePicker.module.css";

export interface SimplePickerOption<T extends string> {
  value: T;
  label: string;
}

interface SimplePickerProps<T extends string> {
  value: T;
  options: SimplePickerOption<T>[];
  onChange: (next: T) => void;
  disabled?: boolean;
  /** 文字左边的图标。筛选用 ListFilter，排序用 ArrowUpDown，全软件统一 */
  icon?: LucideIcon;
  /** Next to buttons, use the buttons' size so the heights match */
  size?: ControlSize;
  /** 按钮的悬停提示，也是读屏软件读的名字 */
  title?: string;
  /** Other texts the button is also wide enough for. Pickers in one section pass each other's
   * labels, so they are as wide as each other */
  widthLabels?: string[];
}

/**
 * 通用下拉选择器，跟 DevicePicker 视觉完全一致（去掉了 tile / 设备图标）。
 * 用 string-typed value 做精确匹配，泛型 T 让调用方拿到 onChange 的精确类型。
 *
 * 展开/外点关闭/Esc 关闭抽到 [usePicker] hook。
 *
 * The button carries `data-part="select"` and `data-size`, and the menu `data-part="menu"`, for
 * themes.
 */
export function SimplePicker<T extends string>({
  value,
  options,
  onChange,
  disabled,
  icon: Icon,
  size = "sm",
  title,
  widthLabels = [],
}: SimplePickerProps<T>) {
  const { open, wrapRef, toggle, close } = usePicker();
  const current = options.find((o) => o.value === value);
  const [placement, setPlacement] = useState<MenuPlacement | null>(null);

  // 打开时按 trigger 在视口里的位置 + 估算菜单高度，决定向哪边展开、最多多高。
  // 避免靠底的 picker（如 AiModelsTab 的 ctxSize）或选项很多的 picker（如插件版本）
  // 撑出窗口被裁。useLayoutEffect 在 paint 前定位置，避免一帧闪现。
  useLayoutEffect(() => {
    if (!open || !wrapRef.current) return;
    // A theme can set --density on this page or part, so read it where the menu is drawn.
    // --size-density is only set in compact mode; otherwise sizes follow --density
    const style = getComputedStyle(wrapRef.current);
    const density = Number.parseFloat(style.getPropertyValue("--density")) || 1;
    const sizeDensity = Number.parseFloat(style.getPropertyValue("--size-density")) || density;
    const size = menuSize(options.length, density, sizeDensity);
    const p = placeMenu(
      wrapRef.current.getBoundingClientRect(),
      window.innerHeight,
      Math.min(size.height, size.maxHeight),
      size.gap,
    );
    setPlacement({ ...p, maxHeight: Math.min(p.maxHeight, size.maxHeight) });
  }, [open, options.length, wrapRef]);

  return (
    <div className={styles.wrap} ref={wrapRef}>
      <button
        type="button"
        className={`${styles.trigger} ${open ? styles.triggerOpen : ""}`}
        onClick={() => !disabled && toggle()}
        disabled={disabled}
        aria-haspopup="menu"
        aria-expanded={open}
        title={title}
        aria-label={title ? `${title}: ${current?.label ?? ""}` : undefined}
        data-part="select"
        data-size={size}
      >
        {Icon ? <Icon strokeWidth={2} className={styles.icon} aria-hidden /> : null}
        {/* 用 grid 让所有候选 label 占同一格，trigger 宽度跟着最宽的 label 走，
            切换不抖。隐藏的 measure span 只撑宽，可见的 label 居中显示。 */}
        <span className={styles.labelStack}>
          <span className={styles.label}>{current?.label ?? ""}</span>
          {[...new Set([...options.map((opt) => opt.label), ...widthLabels])].map((label) => (
            <span key={label} className={styles.labelMeasure} aria-hidden>
              {label}
            </span>
          ))}
        </span>
        <ChevronDown strokeWidth={2} className={`${styles.chev} ${open ? styles.chevOpen : ""}`} />
      </button>

      {open && (
        <div
          className={styles.menu}
          data-part="menu"
          data-direction={placement?.direction ?? "down"}
          style={{ maxHeight: placement?.maxHeight }}
        >
          {options.map((opt) => (
            <button
              key={opt.value}
              type="button"
              className={`${styles.item} ${opt.value === value ? styles.itemChecked : ""}`}
              onClick={() => {
                onChange(opt.value);
                close();
              }}
            >
              <span className={styles.itemLabel}>{opt.label}</span>
              {opt.value === value && <Check strokeWidth={2.25} className={styles.itemCheck} />}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}
