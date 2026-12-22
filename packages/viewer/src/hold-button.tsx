import { type KeyboardEvent, type PointerEvent, type ReactNode, useEffect, useRef } from "react";
import { type HoldGesture, holdGesture, type HoldTarget } from "./hold-gesture";

/** Holds the circuit's button while a pointer, Space or Enter is down on this control, and
 * releases when that gesture ends, the control blurs, the window blurs, or the page is hidden.
 * The gesture acts on the `target` of its latest render. */
export function HoldButton({ target, className, children = "Hold to press" }: { target: HoldTarget; className: string; children?: ReactNode }) {
  const latest = useRef(target);
  latest.current = target;
  const gesture = useRef<HoldGesture | null>(null);
  const button = useRef<HTMLButtonElement>(null);
  if (gesture.current === null) {
    gesture.current = holdGesture({
      press: () => latest.current.press(),
      release: () => latest.current.release(),
    });
  }

  useEffect(() => {
    const current = gesture.current;
    if (current === null) return;
    const onWindowBlur = () => current.drop();
    const onVisibility = () => {
      if (document.visibilityState === "hidden") current.drop();
    };
    // keyup and pointerup can land on another element after this control blurs.
    const onKeyUp = (event: globalThis.KeyboardEvent) => current.keyUp(event.key);
    const onPointerUp = (event: globalThis.PointerEvent) => {
      const under = event.target;
      current.pointerEnd(event.pointerId, under instanceof Node && (button.current?.contains(under) ?? false));
    };
    window.addEventListener("blur", onWindowBlur);
    document.addEventListener("visibilitychange", onVisibility);
    window.addEventListener("keyup", onKeyUp);
    window.addEventListener("pointerup", onPointerUp);
    window.addEventListener("pointercancel", onPointerUp);
    return () => {
      window.removeEventListener("blur", onWindowBlur);
      document.removeEventListener("visibilitychange", onVisibility);
      window.removeEventListener("keyup", onKeyUp);
      window.removeEventListener("pointerup", onPointerUp);
      window.removeEventListener("pointercancel", onPointerUp);
      current.drop();
    };
  }, []);

  const onKeyDown = (event: KeyboardEvent<HTMLButtonElement>) => {
    if (event.key !== " " && event.key !== "Enter") return;
    event.preventDefault();
    gesture.current?.keyDown(event.key, event.repeat);
  };
  const onPointerDown = (event: PointerEvent<HTMLButtonElement>) => {
    gesture.current?.pointerDown(event.pointerId, event.button);
  };
  const onPointerLeave = (event: PointerEvent<HTMLButtonElement>) => {
    gesture.current?.pointerLeave(event.pointerId);
  };

  return (
    <button
      className={`touch-none select-none ${className}`}
      data-testid="hold-to-press"
      ref={button}
      onBlur={() => gesture.current?.drop()}
      onClick={() => gesture.current?.click()}
      onKeyDown={onKeyDown}
      onPointerDown={onPointerDown}
      onPointerLeave={onPointerLeave}
      type="button"
    >
      {children}
    </button>
  );
}
