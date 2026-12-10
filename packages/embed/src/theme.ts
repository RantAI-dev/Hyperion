import { css } from "lit";

/**
 * The components sit inside someone else's product, so they inherit the host's font and take every
 * colour from a `--hyperion-*` custom property the host can set on the element or any ancestor.
 * The defaults follow the host's colour scheme through `light-dark()`.
 */
export const theme = css`
  :host {
    --_ink: var(--hyperion-ink, light-dark(oklch(0.24 0.02 245), oklch(0.93 0.01 245)));
    --_ink-2: var(--hyperion-ink-muted, light-dark(oklch(0.45 0.02 245), oklch(0.75 0.015 245)));
    --_line: var(--hyperion-line, light-dark(oklch(0.9 0.01 245), oklch(0.34 0.02 245)));
    --_surface: var(--hyperion-surface, light-dark(oklch(0.995 0.002 245), oklch(0.2 0.015 245)));
    --_sunken: var(--hyperion-surface-sunken, light-dark(oklch(0.97 0.005 245), oklch(0.24 0.015 245)));
    --_accent: var(--hyperion-accent, light-dark(oklch(0.5 0.15 255), oklch(0.74 0.12 250)));
    --_good: var(--hyperion-good, light-dark(oklch(0.48 0.12 155), oklch(0.76 0.13 155)));
    --_bad: var(--hyperion-bad, light-dark(oklch(0.5 0.18 27), oklch(0.74 0.14 25)));
    --_radius: var(--hyperion-radius, 8px);
    display: block;
    color-scheme: light dark;
    color: var(--_ink);
    font: inherit;
    font-size: var(--hyperion-font-size, 14px);
    line-height: 1.45;
    container-type: inline-size;
  }

  :host([hidden]) {
    display: none;
  }

  * {
    box-sizing: border-box;
  }

  .panel {
    background: var(--_surface);
    border: 1px solid var(--_line);
    border-radius: var(--_radius);
    padding: 16px;
  }

  h2 {
    margin: 0 0 12px;
    font-size: 1.07em;
    font-weight: 650;
    line-height: 1.3;
  }

  .muted {
    color: var(--_ink-2);
  }

  .num {
    font-variant-numeric: tabular-nums;
  }

  .good {
    color: var(--_good);
  }

  .bad {
    color: var(--_bad);
  }

  .state {
    padding: 24px 8px;
    color: var(--_ink-2);
    text-align: center;
  }

  .state[role="alert"] {
    color: var(--_ink);
  }

  button {
    font: inherit;
    color: inherit;
    cursor: pointer;
  }

  button:focus-visible,
  textarea:focus-visible {
    outline: 2px solid var(--_accent);
    outline-offset: 2px;
  }

  .button {
    border: 1px solid var(--_line);
    background: var(--_surface);
    border-radius: calc(var(--_radius) - 2px);
    padding: 6px 12px;
    min-height: 32px;
  }

  .button:hover {
    background: var(--_sunken);
  }

  .button[disabled] {
    cursor: default;
    opacity: 0.6;
  }

  table {
    width: 100%;
    border-collapse: collapse;
  }

  th {
    text-align: left;
    font-weight: 600;
    color: var(--_ink-2);
    font-size: 0.86em;
    padding: 6px 8px;
    border-bottom: 1px solid var(--_line);
    white-space: nowrap;
  }

  td {
    padding: 8px;
    border-bottom: 1px solid var(--_line);
    vertical-align: middle;
  }

  tr:last-child td {
    border-bottom: 0;
  }

  .scroll {
    overflow-x: auto;
  }

  @media (prefers-reduced-motion: no-preference) {
    .button {
      transition: background 120ms ease-out;
    }
  }
`;
