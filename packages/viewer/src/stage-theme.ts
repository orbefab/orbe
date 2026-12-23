import { useSyncExternalStore } from "react";

export interface StageTheme {
  readonly background: string;
  readonly mat: string;
  readonly line: string;
}

let current: StageTheme = { background: "", mat: "", line: "" };

/** The colours theme.css, or a page over it, sets on `<html>`. */
function read(): StageTheme {
  const style = getComputedStyle(document.documentElement);
  const value = (name: string) => style.getPropertyValue(name).trim();
  const next: StageTheme = { background: value("--stage"), mat: value("--stage-mat"), line: value("--stage-line") };
  if (current.background !== next.background || current.mat !== next.mat || current.line !== next.line) current = next;
  return current;
}

function subscribe(onChange: () => void): () => void {
  const observer = new MutationObserver(onChange);
  observer.observe(document.documentElement, { attributes: true, attributeFilter: ["class"] });
  return () => observer.disconnect();
}

/** The stage colours on `<html>`, read again when its class changes. */
export function useStageTheme(): StageTheme {
  return useSyncExternalStore(subscribe, read);
}
