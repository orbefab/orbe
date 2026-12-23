import { useCallback, useEffect, useRef, useState } from "react";

const VOLUME = 0.04;

interface Tone {
  context: AudioContext;
  oscillator: OscillatorNode;
  gain: GainNode;
}

/** A buzzer's square wave at `hz`, silent at 0. It starts only from `toggle`. */
export function useTone(hz: number, allowed: boolean) {
  const tone = useRef<Tone | null>(null);
  const [on, setOn] = useState(false);

  const stop = useCallback(() => {
    void tone.current?.context.close();
    tone.current = null;
    setOn(false);
  }, []);

  const toggle = () => {
    if (tone.current) {
      stop();
      return;
    }
    const context = new AudioContext();
    const oscillator = context.createOscillator();
    const gain = context.createGain();
    oscillator.type = "square";
    gain.gain.value = 0;
    oscillator.connect(gain).connect(context.destination);
    oscillator.start();
    tone.current = { context, oscillator, gain };
    setOn(true);
  };

  useEffect(() => {
    if (!(on && tone.current)) {
      return;
    }
    const { context, oscillator, gain } = tone.current;
    if (hz > 0) {
      oscillator.frequency.setTargetAtTime(hz, context.currentTime, 0.015);
    }
    gain.gain.setTargetAtTime(hz > 0 ? VOLUME : 0, context.currentTime, 0.01);
  }, [hz, on]);

  useEffect(() => {
    if (!allowed) {
      stop();
    }
  }, [allowed, stop]);

  useEffect(() => stop, [stop]);

  return { on, toggle };
}
