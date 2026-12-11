import { Copy } from "lucide-react";
import { useCopy } from "./CopyValue";

/** Code to paste elsewhere, with a button that copies all of it. */
export function CodeBlock({ code, label }: { code: string; label: string }) {
  const copy = useCopy();
  return (
    <div className="code-block">
      <pre className="code">{code}</pre>
      <button
        type="button"
        className="btn btn-sm code-block-copy"
        aria-label={`Copy ${label}`}
        onClick={() => copy(code)}
      >
        <Copy size={14} aria-hidden="true" /> Copy
      </button>
    </div>
  );
}
