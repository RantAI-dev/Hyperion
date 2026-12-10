import { type KeyboardEvent, useEffect, useRef } from "react";

/**
 * A row of tabs that switches what a page shows. The caller keeps the value in the URL. Arrow keys,
 * Home and End move between tabs (the WAI-ARIA tabs pattern), and the selected tab is scrolled into
 * view, so a deep link on a phone does not open on a tab hidden past the edge.
 */
export function Tabs<T extends string>({
  tabs,
  value,
  onChange,
  label,
}: {
  tabs: readonly (readonly [id: T, label: string])[];
  value: T;
  onChange: (next: T) => void;
  label: string;
}) {
  const list = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const selected = list.current?.querySelector<HTMLElement>(`[data-tab="${CSS.escape(value)}"]`);
    selected?.scrollIntoView({ block: "nearest", inline: "nearest" });
  }, [value]);

  const move = (event: KeyboardEvent<HTMLDivElement>) => {
    const index = tabs.findIndex(([id]) => id === value);
    const last = tabs.length - 1;
    const next =
      event.key === "ArrowRight"
        ? index === last
          ? 0
          : index + 1
        : event.key === "ArrowLeft"
          ? index === 0
            ? last
            : index - 1
          : event.key === "Home"
            ? 0
            : event.key === "End"
              ? last
              : null;
    const target = next === null ? undefined : tabs[next];
    if (!target) return;
    event.preventDefault();
    onChange(target[0]);
    list.current?.querySelectorAll<HTMLElement>('[role="tab"]')[next ?? 0]?.focus();
  };

  return (
    <div className="tabs" role="tablist" aria-label={label} ref={list} onKeyDown={move}>
      {tabs.map(([id, text]) => (
        <button
          key={id}
          type="button"
          role="tab"
          className="tab"
          data-tab={id}
          aria-selected={value === id}
          tabIndex={value === id ? 0 : -1}
          onClick={() => onChange(id)}
        >
          {text}
        </button>
      ))}
    </div>
  );
}
