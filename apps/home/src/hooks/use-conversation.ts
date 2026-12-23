import { AGENTS } from "@orbe/brand/agents";
import { type RefObject, useEffect, useState } from "react";
import { SCENES, STILL_SCENE } from "../lib/conversation";
import { useOnScreen } from "./use-on-screen";
import { usePrefersReducedMotion } from "./use-prefers-reduced-motion";

/**
 * Plays the chat scene by scene while `section` is on screen, once with each agent until the
 * visitor picks one. Without JavaScript or with reduced motion it shows the end.
 */
export function useConversation(section: RefObject<HTMLElement | null>) {
  const reduced = usePrefersReducedMotion();
  const onScreen = useOnScreen(section, 0.3);
  const [mounted, setMounted] = useState(false);
  const [paused, setPaused] = useState(false);
  const [agent, setAgent] = useState(0);
  const [picked, setPicked] = useState(false);
  const [index, setIndex] = useState(0);

  const moves = mounted && !reduced;
  const scene = (moves && SCENES[index]) || STILL_SCENE;
  const ended = index === SCENES.length - 1;

  useEffect(() => setMounted(true), []);

  useEffect(() => {
    if (!(moves && onScreen) || paused || (ended && picked)) {
      return;
    }
    const timer = window.setTimeout(() => {
      setIndex(ended ? 0 : index + 1);
      if (ended) {
        setAgent((agent + 1) % AGENTS.length);
      }
    }, scene.lasts);
    return () => window.clearTimeout(timer);
  }, [moves, onScreen, paused, picked, ended, scene, index, agent]);

  return {
    scene,
    agent: AGENTS[agent] ?? AGENTS[0],
    moves,
    /** Someone has seen it start, so its pictures are worth loading. */
    begun: index > 0,
    paused,
    togglePaused: () => setPaused(!paused),
    pick: (next: number) => {
      setAgent(next);
      setPicked(true);
      setPaused(false);
      setIndex(0);
    },
  };
}
