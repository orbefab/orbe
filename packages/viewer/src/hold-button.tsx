import { type KeyboardEvent, type PointerEvent, type ReactNode, useEffect, useRef } from "react";
import { type HoldGesture, holdGesture, type HoldTarget } from "./hold-gesture";

/** Holds the circuit's button while a pointer, Space or Enter is down on this control, and
 * releases when that gesture ends, a key loses the control, the window blurs, the page is hidden or
 * `scope` changes. A gesture presses the `target` of the latest render, and releases the one it
 * pressed. */
export function HoldButton({
  target,
  scope,
  className,
  label,
  children,
}: {
  target: HoldTarget;
  /** What the button belongs to, such as one scene's buttons. */
  scope: unknown;
  className: string;
  label: string;
  children: ReactNode;
}) {
  const latest = useRef(target);
  latest.current = target;
  const gesture = useRef<HoldGesture | null>(null);
  const button = useRef<HTMLButtonElement>(null);
  /** Where the pointer last was. */
  const at = useRef({ x: 0, y: 0 });
  if (gesture.current === null) {
    let pressed = target;
    gesture.current = holdGesture({
      press: () => {
        pressed = latest.current;
        pressed.press();
      },
      release: () => pressed.release(),
    });
  }
  useEffect(() => () => gesture.current?.drop(), [scope]);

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
      const onControl = event.type === "pointerup" && under instanceof Node && (button.current?.contains(under) ?? false);
      current.pointerEnd(event.pointerId, onControl, event.timeStamp);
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
  // The gesture holds for the key, so the key makes no click, which some browsers fire as it lifts.
  const onKeyUp = (event: KeyboardEvent<HTMLButtonElement>) => {
    if (event.key === " ") event.preventDefault();
  };
  const onPointerDown = (event: PointerEvent<HTMLButtonElement>) => {
    at.current = { x: event.clientX, y: event.clientY };
    gesture.current?.pointerDown(event.pointerId, event.button, event.nativeEvent.timeStamp);
  };
  const onPointerMove = (event: PointerEvent<HTMLButtonElement>) => {
    at.current = { x: event.clientX, y: event.clientY };
  };
  const onPointerLeave = (event: PointerEvent<HTMLButtonElement>) => {
    // The control moved from under a still pointer, as when the bar beside it grows. The person
    // still holds it.
    if (event.clientX === at.current.x && event.clientY === at.current.y) return;
    gesture.current?.pointerLeave(event.pointerId);
  };

  return (
    <button
      aria-label={label}
      className={`touch-none select-none ${className}`}
      data-testid="hold-to-press"
      ref={button}
      onBlur={() => gesture.current?.blur()}
      onClick={(event) => gesture.current?.click(event.detail, event.nativeEvent.timeStamp)}
      onKeyDown={onKeyDown}
      onKeyUp={onKeyUp}
      onPointerDown={onPointerDown}
      onPointerLeave={onPointerLeave}
      onPointerMove={onPointerMove}
      type="button"
    >
      {children}
    </button>
  );
}
