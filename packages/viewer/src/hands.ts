// The styles of the hand that goes over a sensor, and which one a person picked. Wood comes with the
// page. Another style is a file of its own that loads the first time a hand wears it.

import { useEffect, useState, useSyncExternalStore } from "react";
import type { Group } from "three";
import { smooth, woodHand } from "./props";

export const HANDS = [
  { id: "wood", name: "Wood" },
  { id: "robot", name: "Robot" },
  { id: "skin", name: "Skin" },
  { id: "glove", name: "Glove" },
] as const;
export type HandId = (typeof HANDS)[number]["id"];

/** Skin from light to deep. None of them is the usual one. */
export const TONES = ["#efc9ad", "#dba57d", "#c08457", "#9a6340", "#6d432b", "#472c1f"] as const;

export interface HandChoice {
  readonly id: HandId;
  /** The place in {@link TONES}. */
  readonly tone: number;
  /** A person picked the tone. Until then each page shows another. */
  readonly own: boolean;
}

const KEY = "orbe-viewer-hand";
const listeners = new Set<() => void>();
let current: HandChoice | undefined;

const known = (id: string | null | undefined): HandId | undefined => HANDS.find((each) => each.id === id)?.id;
const toned = (text: string | null | undefined): number | undefined => (text != null && /^\d$/.test(text) && Number(text) < TONES.length ? Number(text) : undefined);

/** The one in the address, else the one this browser kept, else wood. */
function first(): HandChoice {
  let kept: string | null = null;
  try {
    kept = window.localStorage.getItem(KEY);
  } catch {
    // A private window keeps nothing.
  }
  const [id, tone] = kept?.split(" ") ?? [];
  const asked = new URLSearchParams(window.location.search);
  const own = toned(asked.get("tone")) ?? toned(tone);
  return { id: known(asked.get("hand")) ?? known(id) ?? "wood", tone: own ?? Math.floor(Math.random() * TONES.length), own: own !== undefined };
}

export function handChoice(): HandChoice {
  current ??= first();
  return current;
}

function choose(next: Partial<HandChoice>): void {
  current = { ...handChoice(), ...next };
  // What the address asked for would win over this pick after a reload.
  const page = new URL(window.location.href);
  if (page.searchParams.has("hand") || page.searchParams.has("tone")) {
    page.searchParams.delete("hand");
    page.searchParams.delete("tone");
    window.history.replaceState(window.history.state, "", page);
  }
  try {
    window.localStorage.setItem(KEY, current.own ? `${current.id} ${current.tone}` : current.id);
  } catch {
    // A private window or a sandboxed frame keeps nothing, and the hand changes the same.
  }
  for (const listener of listeners) listener();
}

export function setHand(id: string): void {
  const next = known(id);
  if (next !== undefined) choose({ id: next });
}

export function setTone(tone: number): void {
  if (TONES[tone] !== undefined) choose({ tone, own: true });
}

export function useHandChoice(): HandChoice {
  return useSyncExternalStore((listener) => {
    listeners.add(listener);
    return () => listeners.delete(listener);
  }, handChoice);
}

const LOAD: Readonly<Record<Exclude<HandId, "wood">, () => Promise<(tone: string) => Group | Promise<Group>>>> = {
  robot: () => import("./hand-robot").then(({ robotHand }) => robotHand),
  skin: () => import("./hand-skin").then(({ skinHand }) => skinHand),
  glove: () => import("./hand-glove").then(({ gloveHand }) => gloveHand),
};
const made = new Map<string, Group>();
const nameOf = ({ id, tone }: HandChoice) => (id === "skin" ? `${id} ${tone}` : id);

function keep(name: string, hand: Group): Group {
  const ready = made.get(name) ?? smooth(hand);
  made.set(name, ready);
  return ready;
}
const wooden = () => made.get("wood") ?? keep("wood", woodHand());

/** The hand to wear, or null before the first one is here. While another loads the last one stays. */
export function useHandModel(): Group | null {
  const choice = useHandChoice();
  const { id, tone } = choice;
  const name = nameOf(choice);
  const [model, setModel] = useState<Group | null>(() => (id === "wood" ? wooden() : (made.get(name) ?? null)));
  useEffect(() => {
    if (id === "wood") return setModel(wooden());
    const ready = made.get(name);
    if (ready !== undefined) return setModel(ready);
    let here = true;
    LOAD[id]()
      .then((make) => make(TONES[tone] as string))
      .then((hand) => keep(name, hand))
      // Offline, or after a newer page took the file's place, the wooden one is still there.
      .catch(wooden)
      .then((next) => {
        if (here) setModel(next);
      });
    return () => {
      here = false;
    };
  }, [id, name, tone]);
  return model;
}
