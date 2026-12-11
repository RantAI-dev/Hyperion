import { Copy } from "lucide-react";
import { useToast } from "./Toast";

/** Copies `text` and says whether it worked; a browser can refuse the clipboard. */
export function useCopy() {
  const toast = useToast();
  return (text: string, done = "Copied") =>
    navigator.clipboard.writeText(text).then(
      () => toast(done),
      () => toast("Copy failed. Select the text and copy it instead.", "error"),
    );
}

/** A value someone pastes elsewhere: shown in full, with a button that copies it. */
export function CopyValue({
  value,
  label = "Copy to clipboard",
}: {
  value: string;
  label?: string;
}) {
  const copy = useCopy();
  return (
    <div className="secret-box">
      <span style={{ flex: 1 }}>{value}</span>
      <button type="button" className="icon-btn" aria-label={label} onClick={() => copy(value)}>
        <Copy size={14} />
      </button>
    </div>
  );
}
