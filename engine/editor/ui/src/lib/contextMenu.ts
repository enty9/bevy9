export interface ViewportRect {
  left: number;
  top: number;
  right: number;
  bottom: number;
  width: number;
  height: number;
}

export type MenuPlacement = "below" | "above";

export interface MenuLayoutResult {
  left: number;
  top: number;
  width: number;
  maxHeight: number;
  /** Whether the menu opens below or above its anchor point. */
  placement: MenuPlacement;
  /** Fixed CSS bottom offset from the viewport bottom when `placement === "above"`. */
  bottom: number | null;
  /** Full available vertical space from the anchored edge to the opposite viewport margin. */
  availableHeight: number;
}

export interface ContextMenuItem {
  id: string;
  label: string;
  hint?: string;
  keywords?: string;
  disabled?: boolean;
  danger?: boolean;
  icon?: string;
  onSelect: () => void;
}

export interface ContextMenuSection {
  id: string;
  label?: string;
  items: ContextMenuItem[];
}

/**
 * Computes fixed viewport coordinates for a dropdown or context menu so it never
 * clips outside the viewport or gets hidden by ancestor `overflow: hidden` panels.
 */
export function clampMenuPosition(
  anchor: { x: number; y: number; alignRight?: boolean; anchorRect?: ViewportRect },
  menuSize: { width: number; estimatedHeight: number },
  viewport: { width: number; height: number },
  margin = 8,
): MenuLayoutResult {
  const safeW = Math.max(120, viewport.width);
  const safeH = Math.max(120, viewport.height);
  const effectiveMargin = Math.min(margin, Math.floor(Math.min(safeW, safeH) / 8));
  const maxUsableW = Math.max(80, safeW - effectiveMargin * 2);
  const maxUsableH = Math.max(60, safeH - effectiveMargin * 2);
  const width = Math.min(menuSize.width, maxUsableW);
  const estHeight = Math.max(60, menuSize.estimatedHeight);

  const roundedWidth = Math.round(width);

  const clampLeft = (rawLeft: number): number =>
    Math.round(
      Math.max(
        effectiveMargin,
        Math.min(rawLeft, safeW - effectiveMargin - roundedWidth),
      ),
    );

  const finalizeBelow = (rawLeft: number, rawTop: number): MenuLayoutResult => {
    const left = clampLeft(rawLeft);
    const top = Math.round(
      Math.max(effectiveMargin, Math.min(rawTop, safeH - effectiveMargin - 60)),
    );
    const available = Math.round(
      Math.max(60, Math.min(maxUsableH, safeH - effectiveMargin - top)),
    );
    return {
      left,
      top,
      width: roundedWidth,
      maxHeight: available,
      placement: "below",
      bottom: null,
      availableHeight: available,
    };
  };

  const finalizeAbove = (rawLeft: number, rawBottomEdge: number): MenuLayoutResult => {
    const left = clampLeft(rawLeft);
    const bottomEdge = Math.max(
      effectiveMargin + 60,
      Math.min(rawBottomEdge, safeH - effectiveMargin),
    );
    const bottom = Math.round(Math.max(effectiveMargin, safeH - bottomEdge));
    const availableAbove = Math.round(
      Math.max(60, Math.min(maxUsableH, safeH - effectiveMargin - bottom)),
    );
    const renderedHeight = Math.min(estHeight, availableAbove);
    const top = Math.round(Math.max(effectiveMargin, bottomEdge - renderedHeight));
    const maxHeight = Math.round(
      Math.max(60, Math.min(availableAbove, safeH - effectiveMargin - top)),
    );
    return {
      left,
      top,
      width: roundedWidth,
      maxHeight,
      placement: "above",
      bottom,
      availableHeight: availableAbove,
    };
  };

  let left: number;

  if (anchor.anchorRect) {
    const r = anchor.anchorRect;
    // Prefer opening directly below the trigger button, aligned to its left edge
    // unless alignRight fits better without clipping.
    left = anchor.alignRight ? r.right - width : r.left;
    if (left < effectiveMargin) {
      left = r.left;
    }
    if (left + width > safeW - effectiveMargin) {
      left = safeW - effectiveMargin - width;
    }
    left = Math.max(effectiveMargin, left);

    const spaceBelow = safeH - r.bottom - effectiveMargin - 4;
    const spaceAbove = r.top - effectiveMargin - 4;
    if (spaceBelow >= Math.min(estHeight, 220) || spaceBelow >= spaceAbove) {
      return finalizeBelow(left, r.bottom + 4);
    }
    return finalizeAbove(left, r.top - 4);
  }

  // Pointer-anchored right-click context menu.
  left = anchor.x;
  if (left + width > safeW - effectiveMargin) {
    left = Math.max(effectiveMargin, anchor.x - width);
  }
  left = Math.max(effectiveMargin, Math.min(left, safeW - effectiveMargin - width));

  const spaceBelow = safeH - anchor.y - effectiveMargin;
  const spaceAbove = anchor.y - effectiveMargin;
  if (spaceBelow >= estHeight || spaceBelow >= spaceAbove) {
    return finalizeBelow(left, anchor.y);
  }
  return finalizeAbove(left, anchor.y);
}

/**
 * Filters menu sections by a case-insensitive query while dropping empty groups.
 */
export function filterMenuSections(
  sections: ContextMenuSection[],
  query: string,
): ContextMenuSection[] {
  const needle = query.trim().toLowerCase();
  if (!needle) {
    return sections.filter((section) => section.items.length > 0);
  }
  const filtered: ContextMenuSection[] = [];
  for (const section of sections) {
    const groupText = (section.label ?? "").toLowerCase();
    const matched = section.items.filter((item) => {
      const hay = `${item.label} ${item.hint ?? ""} ${item.keywords ?? ""} ${groupText}`.toLowerCase();
      return hay.includes(needle);
    });
    if (matched.length > 0) {
      filtered.push({ ...section, items: matched });
    }
  }
  return filtered;
}

/**
 * Steps through a flat list of menu items, skipping disabled entries and wrapping cleanly.
 */
export function findNextEnabledIndex(
  items: ReadonlyArray<{ disabled?: boolean }>,
  currentIndex: number,
  delta: 1 | -1,
): number {
  const count = items.length;
  if (count === 0) {
    return -1;
  }
  const start =
    currentIndex < 0 || currentIndex >= count
      ? delta > 0
        ? -1
        : 0
      : currentIndex;
  for (let step = 1; step <= count; step++) {
    const idx = (start + delta * step + count * 2) % count;
    if (!items[idx]?.disabled) {
      return idx;
    }
  }
  return -1;
}
