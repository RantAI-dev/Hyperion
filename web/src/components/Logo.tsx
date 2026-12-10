/** The mark: one plotted observation on a chart's grid, its interval drawn as a whisker. */
export function Logo({ size = 22 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 24 24" aria-hidden="true" focusable="false">
      <rect
        x="1.5"
        y="1.5"
        width="21"
        height="21"
        rx="4"
        fill="none"
        stroke="currentColor"
        strokeWidth="1.5"
      />
      <path
        d="M1.5 9h21M1.5 15h21M9 1.5v21M15 1.5v21"
        stroke="currentColor"
        strokeOpacity="0.35"
        strokeWidth="1"
      />
      <path d="M12 5.5v8" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" />
      <circle cx="12" cy="9.5" r="2.6" fill="currentColor" />
    </svg>
  );
}
