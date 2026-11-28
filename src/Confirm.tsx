import { useCallback, useEffect, useId, useRef, useState, type ReactNode } from "react";

export interface ConfirmRequest {
  title: string;
  message?: ReactNode;
  confirmLabel: string;
  /** Destructive actions get a red button, and focus starts on Cancel. */
  danger?: boolean;
  wide?: boolean;
}

/**
 * In-app replacement for `window.confirm`, which the macOS WebView does not
 * implement (it returns `false` without showing anything). Render the
 * returned element; `confirm(...)` resolves when the user chooses.
 */
export function useConfirm(): [(request: ConfirmRequest) => Promise<boolean>, ReactNode] {
  const [pending, setPending] = useState<{ request: ConfirmRequest; resolve: (confirmed: boolean) => void }>();
  const confirm = useCallback((request: ConfirmRequest) => new Promise<boolean>(resolve => setPending({ request, resolve })), []);
  const settle = useCallback((confirmed: boolean) => {
    setPending(current => { current?.resolve(confirmed); return undefined; });
  }, []);
  const dialog = pending ? <ConfirmDialog {...pending.request} onCancel={() => settle(false)} onConfirm={() => settle(true)} /> : null;
  return [confirm, dialog];
}

export function ConfirmDialog({ title, message, confirmLabel, danger = false, wide = false, onCancel, onConfirm }: ConfirmRequest & { onCancel: () => void; onConfirm: () => void }) {
  const titleId = useId();
  const safe = useRef<HTMLButtonElement>(null);
  const proceed = useRef<HTMLButtonElement>(null);
  useEffect(() => { (danger ? safe : proceed).current?.focus(); }, [danger]);
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => { if (event.key === "Escape") { event.preventDefault(); onCancel(); } };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onCancel]);
  return <div className="modal-backdrop" onMouseDown={event => { if (event.target === event.currentTarget) onCancel(); }}>
    <div className={wide ? "modal wide" : "modal"} role="alertdialog" aria-modal="true" aria-labelledby={titleId}>
      <div className="modal-heading"><h2 id={titleId}>{title}</h2></div>
      {typeof message === "string" ? <p>{message}</p> : message}
      <div className="modal-actions">
        <button ref={safe} className="button ghost" onClick={onCancel}>Cancel</button>
        <button ref={proceed} className={danger ? "button danger-fill" : "button primary"} onClick={onConfirm}>{confirmLabel}</button>
      </div>
    </div>
  </div>;
}
