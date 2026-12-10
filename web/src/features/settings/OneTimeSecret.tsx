import { Copy } from "lucide-react";
import { Dialog } from "../../components/Dialog";
import { useToast } from "../../components/Toast";

/** A credential shown exactly once, right after it is created. The server keeps only its hash. */
export function OneTimeSecret({
  title,
  secret,
  children,
  onClose,
}: {
  title: string;
  secret: string;
  children?: React.ReactNode;
  onClose: () => void;
}) {
  const toast = useToast();
  return (
    <Dialog
      open
      onClose={onClose}
      title={title}
      footer={
        <button type="button" className="btn btn-primary" onClick={onClose}>
          I saved it
        </button>
      }
    >
      <div className="form-grid">
        <p>Copy it now. It will not be shown again; if it is lost, revoke it and create another.</p>
        <div className="secret-box">
          <span style={{ flex: 1 }}>{secret}</span>
          <button
            type="button"
            className="icon-btn"
            aria-label="Copy to clipboard"
            onClick={() =>
              navigator.clipboard.writeText(secret).then(
                () => toast("Copied"),
                () => toast("Copy failed. Select the text and copy it instead.", "error"),
              )
            }
          >
            <Copy size={14} />
          </button>
        </div>
        {children}
      </div>
    </Dialog>
  );
}
