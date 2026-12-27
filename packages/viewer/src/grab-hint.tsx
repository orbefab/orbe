// What a hand can take hold of on the bench, said once at the thing itself. Each word goes when its
// thing has been worked, on the bench or in the bar.

import { useFrame } from "@react-three/fiber";
import { Hand } from "lucide-react";
import { Box3, Vector3 } from "three";
import { type DrawnScene, drawnBoxes } from "./draw";
import type { Box } from "./camera-frame";
import type { Grip } from "./grips";
import type { Ref } from "./protocol";
import { unstack } from "./readings";
import { airRef, LIGHT, objectOf, type Room, shareOf, sunAt } from "./room";
import type { Takes } from "./scene-view";

export interface Hint {
  readonly kind: Grip["kind"];
  readonly words: string;
  /** What a drag on the words moves, as a drag on the thing itself does. */
  readonly takes: "lean" | Ref | null;
  /** Where it points, on the build as it lies flat, or on the bench: the lowest of these in the
   * picture for a hint below its thing, and over the middle of them for one above. */
  readonly at: () => readonly Vector3[];
  readonly onBuild: boolean;
  /** It hangs under its point, and not over it. */
  readonly below: boolean;
}

const top = (box: Box3) => new Vector3((box.min.x + box.max.x) / 2, box.max.y, (box.min.z + box.max.z) / 2);

/** A hint for each kind of thing in `grips`, as two buttons need no two. The first that applies shows. */
export function hintsOf(built: DrawnScene, room: Room, grips: readonly Grip[]): readonly Hint[] {
  const hints: Hint[] = [];
  // The agent's own line stands at the first of them.
  const say = (words: string) => (hints.length === 0 ? (room.story.say ?? words) : words);
  const has = (kind: Grip["kind"]) => hints.some((hint) => hint.kind === kind);
  for (const grip of grips) {
    if (has(grip.kind)) continue;
    if (grip.kind === "lean") {
      // The breadboard or the base plate, which covers the most of the bench.
      if (room.alone !== null) {
        // Only the sensor is in the hand, so the words go over it.
        const { min, max } = room.alone;
        const at = [new Vector3((min.x + max.x) / 2, max.y, min.z)];
        hints.push({ kind: "lean", words: say("Drag the sensor to tilt it"), takes: "lean", at: () => at, onBuild: true, below: false });
        continue;
      }
      const wide = ({ min, max }: Box) => (max[0] - min[0]) * (max[2] - min[2]);
      const { min, max } = drawnBoxes(built).reduce((most, each) => (wide(each) > wide(most) ? each : most));
      const [x, z] = [(min[0] + max[0]) / 2, (min[2] + max[2]) / 2];
      const at = [new Vector3(x, min[1], max[2]), new Vector3(x, min[1], min[2]), new Vector3(min[0], min[1], z), new Vector3(max[0], min[1], z)];
      hints.push({ kind: "lean", words: say("Drag the board to tilt it"), takes: "lean", at: () => at, onBuild: true, below: true });
    } else if (grip.kind === "air") {
      const { name } = grip.gauge;
      const at = [room.station?.object.localToWorld(new Vector3(0, room.station.size[1], 0)) ?? new Vector3()];
      hints.push({ kind: "air", words: say(name === "temperature" ? "Drag the red column" : "Drag the needle"), takes: airRef(name), at: () => at, onBuild: false, below: false });
    } else if (grip.kind === "reach" || grip.kind === "motion") {
      const { prop, hold, ref } = grip.reach;
      const corners = () => {
        const { min, max } = new Box3().setFromObject(prop);
        return [new Vector3(min.x, max.y, min.z), new Vector3(max.x, max.y, min.z), new Vector3(min.x, max.y, max.z), new Vector3(max.x, max.y, max.z)];
      };
      hints.push({ kind: grip.kind, words: say(`Move the ${hold}`), takes: ref, at: corners, onBuild: false, below: false });
    } else if (grip.kind === "light" && room.arc !== null) {
      const { arc } = room;
      hints.push({ kind: "light", words: say("Move the sun"), takes: LIGHT, at: () => [sunAt(arc, shareOf(arc, room.get().light ?? 0)).add(new Vector3(0, 8, 0))], onBuild: false, below: false });
    } else if (grip.kind === "knob" || grip.kind === "button") {
      const part = objectOf(built, grip.ref);
      if (part === null) continue;
      const at = [room.build.worldToLocal(top(new Box3().setFromObject(part)))];
      hints.push({ kind: grip.kind, words: say(grip.kind === "knob" ? "Turn" : "Press"), takes: null, at: () => at, onBuild: true, below: false });
    }
  }
  return hints;
}

const [point, each] = [new Vector3(), new Vector3()];
const AWAY_PX = 12;

/** Moves each hint to its thing, each frame, clear of the others. */
export function HintPlaces({ hints, nodes, room }: { hints: readonly Hint[]; nodes: ReadonlyMap<Grip["kind"], HTMLElement>; room: Room }) {
  useFrame(({ camera, size }) => {
    const labels: { node: HTMLElement; box: { x: number; y: number; width: number; height: number } }[] = [];
    for (const { kind, at, onBuild, below } of hints) {
      const node = nodes.get(kind);
      if (node === undefined) continue;
      point.set(0, below ? 2 : -2, 2);
      const places = at();
      let middle = 0;
      for (const from of places) {
        each.copy(from);
        if (onBuild) each.applyMatrix4(room.build.matrixWorld);
        each.project(camera);
        middle += each.x / places.length;
        if (below ? each.y < point.y : each.y > point.y) point.copy(each);
      }
      if (!below) point.x = middle;
      const { offsetWidth: width, offsetHeight: height } = node;
      const [x, y] = [((point.x + 1) / 2) * size.width - width / 2, ((1 - point.y) / 2) * size.height + (below ? AWAY_PX : -AWAY_PX - height)];
      if (point.z > 1 || x + width < 0 || x > size.width || y + height < 0 || y > size.height) {
        node.style.visibility = "hidden";
        continue;
      }
      labels.push({ node, box: { x: Math.max(6, Math.min(size.width - width - 6, x)), y, width, height } });
    }
    const down = unstack(labels.map(({ box }) => box));
    labels.forEach(({ node, box }, k) => {
      node.style.transform = `translate(${Math.round(box.x)}px, ${Math.round(box.y + (down[k] ?? 0))}px)`;
      node.style.visibility = "visible";
    });
  });
  return null;
}

/** The hints' words. `fill` is for a finger that a page scrolls with: the board needs the screen. */
export function GrabHints({ hints, nodes, fill, take }: { take: { readonly current: Takes | null }; hints: readonly Hint[]; nodes: Map<Grip["kind"], HTMLElement>; fill: (() => void) | null }) {
  return hints.map(({ kind, words, takes }) => {
    const look = "absolute left-0 top-0 z-[5] flex items-center gap-1.5 w-max max-w-[min(22rem,60%)] text-pretty rounded-2xl bg-orbe-fg px-3 py-1 font-orbe text-[0.8125rem] font-semibold leading-5 text-orbe-ground shadow-orbe";
    const ref = (node: HTMLElement | null) => void (node === null ? nodes.delete(kind) : nodes.set(kind, node));
    const inside = (
      <>
        <Hand aria-hidden="true" className="size-3.5 shrink-0" />
        {kind === "lean" && fill !== null ? "Fill the screen to tilt the board" : words}
      </>
    );
    return kind === "lean" && fill !== null ? (
      <button className={`${look} pointer-events-auto`} data-testid="hint-lean" key={kind} onClick={fill} ref={ref} style={{ visibility: "hidden" }} type="button">
        {inside}
      </button>
    ) : (
      <div
        className={`${look} ${takes === null ? "pointer-events-none" : "pointer-events-auto cursor-grab touch-none select-none"}`}
        data-testid={`hint-${kind}`}
        key={kind}
        onPointerDown={(event) => {
          if (takes === null || event.button !== 0) return;
          event.preventDefault();
          take.current?.(takes, { pointerId: event.pointerId, pointerType: event.pointerType, x: event.clientX, y: event.clientY });
        }}
        ref={ref}
        style={{ visibility: "hidden" }}
      >
        {inside}
      </div>
    );
  });
}
