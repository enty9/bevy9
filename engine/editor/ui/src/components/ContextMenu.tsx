import {
  useEffect,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent as ReactKeyboardEvent,
  type ReactNode,
  type RefObject,
} from "react";
import { createPortal } from "react-dom";
import { Search } from "lucide-react";
import {
  clampMenuPosition,
  filterMenuSections,
  findNextEnabledIndex,
  type ContextMenuItem,
  type ContextMenuSection,
  type ViewportRect,
} from "../lib/contextMenu";
import { focusEditorWindow } from "../lib/tauriBridge";

export interface ContextMenuProps {
  open: boolean;
  x: number;
  y: number;
  anchorRect?: ViewportRect;
  triggerRef?: RefObject<HTMLElement | null>;
  alignRight?: boolean;
  width?: number;
  title?: string;
  searchable?: boolean;
  searchPlaceholder?: string;
  autoFocusSearch?: boolean;
  headerExtra?: ReactNode;
  sections: ContextMenuSection[];
  onClose: () => void;
  renderIcon?: (iconName?: string) => ReactNode;
}

export function ContextMenu({
  open,
  x,
  y,
  anchorRect,
  triggerRef,
  alignRight = false,
  width = 250,
  title,
  searchable = true,
  searchPlaceholder = "Filter actions...",
  autoFocusSearch = false,
  headerExtra,
  sections,
  onClose,
  renderIcon,
}: ContextMenuProps) {
  const menuRef = useRef<HTMLDivElement | null>(null);
  const searchRef = useRef<HTMLInputElement | null>(null);
  const onCloseRef = useRef(onClose);
  onCloseRef.current = onClose;
  const [query, setQuery] = useState("");
  const [activeIndex, setActiveIndex] = useState(0);
  const [resizeTick, setResizeTick] = useState(0);

  useEffect(() => {
    setQuery("");
    setActiveIndex(0);
  }, [open, x, y]);

  useEffect(() => {
    if (!open) {
      return;
    }
    focusEditorWindow();

    const rafId = window.requestAnimationFrame(() => {
      if (autoFocusSearch && searchable) {
        searchRef.current?.focus({ preventScroll: true });
      } else {
        menuRef.current?.focus({ preventScroll: true });
      }
    });

    const handleResize = () => {
      setResizeTick((n) => n + 1);
    };

    const handleOutsidePointer = (event: PointerEvent) => {
      if (
        menuRef.current &&
        event.target instanceof Node &&
        !menuRef.current.contains(event.target) &&
        !(triggerRef?.current && triggerRef.current.contains(event.target))
      ) {
        onCloseRef.current();
      }
    };

    const handleWindowKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        onCloseRef.current();
      }
    };

    let outsidePointerAttached = false;
    // Defer attaching the outside-pointer listener past the current input turn so the
    // right-click gesture that opened the menu can never immediately dismiss it.
    const outsideTimerId = window.setTimeout(() => {
      outsidePointerAttached = true;
      window.addEventListener("pointerdown", handleOutsidePointer, true);
    }, 0);

    window.addEventListener("resize", handleResize);
    window.addEventListener("keydown", handleWindowKeyDown, true);
    return () => {
      window.cancelAnimationFrame(rafId);
      window.clearTimeout(outsideTimerId);
      window.removeEventListener("resize", handleResize);
      if (outsidePointerAttached) {
        window.removeEventListener("pointerdown", handleOutsidePointer, true);
      }
      window.removeEventListener("keydown", handleWindowKeyDown, true);
    };
  }, [open, autoFocusSearch, searchable, triggerRef]);

  const filteredSections = useMemo(
    () => filterMenuSections(sections, query),
    [sections, query],
  );

  const flatItems = useMemo(() => {
    const out: ContextMenuItem[] = [];
    for (const section of filteredSections) {
      for (const item of section.items) {
        out.push(item);
      }
    }
    return out;
  }, [filteredSections]);

  useEffect(() => {
    if (!open) return;
    if (flatItems.length === 0) {
      setActiveIndex(-1);
      return;
    }
    setActiveIndex((prev) => {
      if (prev >= 0 && prev < flatItems.length && !flatItems[prev].disabled) {
        return prev;
      }
      return findNextEnabledIndex(flatItems, -1, 1);
    });
  }, [open, flatItems]);

  useEffect(() => {
    if (!open || activeIndex < 0) return;
    const activeEl = menuRef.current?.querySelector<HTMLElement>(".context-menu-item.active");
    activeEl?.scrollIntoView({ block: "nearest" });
  }, [open, activeIndex]);

  const layout = useMemo(() => {
    void resizeTick;
    const viewport =
      typeof window !== "undefined"
        ? { width: window.innerWidth, height: window.innerHeight }
        : { width: 1280, height: 720 };
    let itemCount = 0;
    let sectionCount = 0;
    for (const section of sections) {
      if (section.items.length > 0) {
        sectionCount += 1;
        itemCount += section.items.length;
      }
    }
    const estimatedHeight = Math.min(
      520,
      72 + itemCount * 28 + sectionCount * 22 + (headerExtra ? 32 : 0),
    );
    return clampMenuPosition(
      { x, y, alignRight, anchorRect },
      { width, estimatedHeight },
      viewport,
      8,
    );
  }, [open, x, y, alignRight, anchorRect, width, sections, headerExtra, resizeTick]);

  if (!open) {
    return null;
  }

  function handleMenuKeyDown(event: ReactKeyboardEvent<HTMLDivElement>) {
    const isSearchInput = event.target === searchRef.current;

    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      onClose();
      return;
    }

    const moveDown =
      event.key === "ArrowDown" ||
      (event.ctrlKey && event.code === "KeyN") ||
      (!isSearchInput && (event.key === "j" || event.code === "KeyJ"));
    const moveUp =
      event.key === "ArrowUp" ||
      (event.ctrlKey && event.code === "KeyP") ||
      (!isSearchInput && (event.key === "k" || event.code === "KeyK"));

    if (moveDown) {
      event.preventDefault();
      event.stopPropagation();
      setActiveIndex((prev) => findNextEnabledIndex(flatItems, prev, 1));
      return;
    }
    if (moveUp) {
      event.preventDefault();
      event.stopPropagation();
      setActiveIndex((prev) => findNextEnabledIndex(flatItems, prev, -1));
      return;
    }
    if (event.key === "Home") {
      event.preventDefault();
      event.stopPropagation();
      setActiveIndex(findNextEnabledIndex(flatItems, -1, 1));
      return;
    }
    if (event.key === "End" || (!isSearchInput && event.key === "G")) {
      event.preventDefault();
      event.stopPropagation();
      setActiveIndex(findNextEnabledIndex(flatItems, 0, -1));
      return;
    }
    if (event.key === "Enter") {
      event.preventDefault();
      event.stopPropagation();
      const target =
        activeIndex >= 0 && activeIndex < flatItems.length
          ? flatItems[activeIndex]
          : flatItems.find((item) => !item.disabled);
      if (target && !target.disabled) {
        onClose();
        target.onSelect();
      }
      return;
    }
    if (!isSearchInput && searchable && (event.key === "/" || event.code === "Slash")) {
      event.preventDefault();
      event.stopPropagation();
      searchRef.current?.focus({ preventScroll: true });
    }
  }

  let runningIndex = 0;

  return createPortal(
    <div
      ref={menuRef}
      role="menu"
      tabIndex={-1}
      className="popover-card context-menu-portal"
      style={{
        position: "fixed",
        left: `${layout.left}px`,
        top: layout.placement === "above" ? "auto" : `${layout.top}px`,
        bottom:
          layout.placement === "above" && layout.bottom !== null
            ? `${layout.bottom}px`
            : "auto",
        width: `${layout.width}px`,
        maxHeight: `${layout.placement === "above" ? layout.availableHeight : layout.maxHeight}px`,
      }}
      onContextMenu={(e) => {
        e.preventDefault();
        e.stopPropagation();
      }}
      onKeyDown={handleMenuKeyDown}
    >
      {title && <div className="context-menu-title">{title}</div>}

      {searchable && (
        <div className="context-menu-search">
          <Search size={12} className="muted" />
          <input
            ref={searchRef}
            type="text"
            className="context-menu-search-input"
            value={query}
            placeholder={searchPlaceholder}
            onChange={(e) => {
              setQuery(e.target.value);
              setActiveIndex(0);
            }}
          />
        </div>
      )}

      {headerExtra && <div className="context-menu-header-extra">{headerExtra}</div>}

      <div className="context-menu-scroll">
        {filteredSections.length === 0 ? (
          <div className="muted context-menu-empty">No matching actions</div>
        ) : (
          filteredSections.map((section) => (
            <div key={section.id} className="preset-group context-menu-section">
              {section.label && (
                <div className="preset-group-label">{section.label}</div>
              )}
              {section.items.map((item) => {
                const idx = runningIndex++;
                const isActive = idx === activeIndex;
                return (
                  <button
                    key={item.id}
                    type="button"
                    role="menuitem"
                    disabled={item.disabled}
                    className={`ghost-btn preset-btn context-menu-item ${
                      isActive ? "active" : ""
                    } ${item.danger ? "danger" : ""}`}
                    onMouseEnter={() => {
                      if (!item.disabled) setActiveIndex(idx);
                    }}
                    onClick={() => {
                      if (item.disabled) return;
                      onClose();
                      item.onSelect();
                    }}
                  >
                    <span className="context-menu-item-left">
                      {renderIcon?.(item.icon)}
                      <span className="truncate">{item.label}</span>
                    </span>
                    {item.hint && (
                      <span className="context-menu-hint">{item.hint}</span>
                    )}
                  </button>
                );
              })}
            </div>
          ))
        )}
      </div>
    </div>,
    document.body,
  );
}
