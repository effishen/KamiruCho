import { useCallback, useLayoutEffect, useRef, useState } from "react";
import { TriangleAlert } from "lucide-react";

type Decision = {
  title: string;
  details: string;
  action: string;
};
type Pending = Decision & { resolve: (accepted: boolean) => void };

// Start the mutation only after this dialog resolves. Navigation, Escape,
// clicking outside and an overlapping request all default to cancellation.
export function useConfirmation(page: string) {
  const [show, display] = useState<Decision>();
  const pending = useRef<Pending | null>(null);
  const ask = useCallback(
    (title: string, details: string, action: string) =>
      new Promise<boolean>((resolve) => {
        if (pending.current) return resolve(false);
        pending.current = { title, details, action, resolve };
        display({ title, details, action });
      }),
    [],
  );
  const finish = useCallback((accepted: boolean) => {
    const request = pending.current;
    if (!request) return;
    pending.current = null;
    display(undefined);
    request.resolve(accepted);
  }, []);
  useLayoutEffect(() => () => finish(false), [page, finish]);
  return {
    ask,
    confirmation: show && <Confirmation {...show} finish={finish} />,
  };
}

function Confirmation({
  title,
  details,
  action,
  finish,
}: Decision & {
  finish: (accepted: boolean) => void;
}) {
  const ref = useRef<HTMLDialogElement>(null);
  const cancel = useRef<HTMLButtonElement>(null);
  const outside = useRef(false);
  useLayoutEffect(() => {
    const dialog = ref.current!;
    dialog.showModal();
    cancel.current?.focus({ preventScroll: true });
    return () => dialog.close();
  }, []);
  return (
    <dialog
      ref={ref}
      className="confirmation"
      aria-labelledby="confirmation-title"
      aria-describedby="confirmation-details"
      onCancel={(e) => {
        e.preventDefault();
        finish(false);
      }}
      onKeyDown={(e) => e.stopPropagation()}
      onPointerDown={(e) => {
        outside.current = e.target === e.currentTarget;
      }}
      onClick={(e) => {
        if (outside.current && e.target === e.currentTarget) finish(false);
      }}
    >
      <section>
        <h2 id="confirmation-title">
          <TriangleAlert aria-hidden />
          {title}
        </h2>
        <p id="confirmation-details">{details}</p>
        <div>
          <button type="button" ref={cancel} onClick={() => finish(false)}>
            Cancel
          </button>
          <button
            type="button"
            className="confirm-action"
            onClick={() => finish(true)}
          >
            {action}
          </button>
        </div>
      </section>
    </dialog>
  );
}
