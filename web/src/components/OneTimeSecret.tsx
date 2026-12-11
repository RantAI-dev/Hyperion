import { CopyValue } from "./CopyValue";
import { Dialog } from "./Dialog";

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
        <CopyValue value={secret} />
        {children}
      </div>
    </Dialog>
  );
}
