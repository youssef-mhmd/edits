// Keyboard focus for modal dialogs: Tab stays inside the dialog, and focus
// goes back to where it was (the button that opened it) when it closes.

const FOCUSABLE =
  'button:not([disabled]), input:not([disabled]):not([type="hidden"]), select:not([disabled]), textarea:not([disabled]), a[href], [tabindex]:not([tabindex="-1"])';

/** Remembers the focused element; the returned function gives focus back to it. */
export function returnFocus(): () => void {
  const back = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  return () => {
    // Only if nothing else took focus meanwhile and it is still there.
    if (back?.isConnected && (document.activeElement === document.body || document.activeElement === null)) {
      back.focus();
    }
  };
}

/** Handles Tab and Shift+Tab in `box` so focus cycles within it. */
export function trapTab(e: KeyboardEvent, box: HTMLElement | null) {
  if (e.key !== "Tab" || !box) return;
  const items = [...box.querySelectorAll<HTMLElement>(FOCUSABLE)].filter((el) => el.offsetParent !== null);
  if (!items.length) return;
  const first = items[0];
  const last = items[items.length - 1];
  const at = document.activeElement;
  if (e.shiftKey && (at === first || !box.contains(at))) {
    e.preventDefault();
    last.focus();
  } else if (!e.shiftKey && (at === last || !box.contains(at))) {
    e.preventDefault();
    first.focus();
  }
}
