// The quiet marks on what a hand can touch: a ring around a button or a stick, a gauge around a
// knob, and one outline around a keypad or a touch panel. Each is a flat piece of the scene just
// above its part, so whatever stands in front of the part hides its mark too. A mark is a light
// line over a wider dark one, so it reads on a white breadboard and on a black part.

import { useFrame, useThree } from "@react-three/fiber";
import { type RefObject, useEffect, useMemo, useRef } from "react";
import { BackSide, Color, Matrix4, Mesh, PlaneGeometry, ShaderMaterial, Vector2, Vector3 } from "three";
import { type Control, cornerOf, type Place, placeAround } from "./controls";
import type { HoverStore } from "./hover";
import type { FrameMessage, Ref } from "./protocol";

/** How far above its part a mark floats, in mm, so the part never cuts it. */
const ABOVE_MM = 0.15;
/** The room between a part and its mark: a share of the part's size, within these mm. */
const ROOM = 0.12;
const ROOM_MM = [0.4, 1.5] as const;
/** The least a mark measures from its middle, in CSS px. */
const LEAST_PX = 6;
/** How strongly a mark shows: before a person has touched the board, after, and under a hand. */
const FRESH = 0.85;
const USED = 0.5;
const LIT = 1;
/** How long the marks take to bloom once as the scene opens, and one pulse of the first button. */
const HELLO_S = 1.4;
const PULSE_S = 2;
/** How long after a picture a wave asks for its next, in ms. A 60 Hz screen draws that at its third
 * turn, 50 ms after the last, for 20 pictures a second. This is midway between its second and third
 * turn, so a picture that starts a little late does not slip to the fourth. */
const WAVE_MS = 42;
/** How long the first button pulses before it rests, until the pointer moves or a finger lands. */
const CALL_S = 10;

const vertexShader = `
varying vec2 vAt;
void main() {
  vAt = position.xy;
  gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.0);
}`;

const fragmentShader = `
varying vec2 vAt;
uniform vec2 uHalf;
uniform float uCorner;
uniform float uOpen;
uniform vec2 uFilled;
uniform vec3 uInk;
uniform vec3 uAccent;
uniform float uShow;
uniform float uFill;
uniform float uHalo;
uniform float uLine;

const float HALF_TURN = 3.141592653589793;

// The distance to a box with round corners, which is a circle when its corner is its half width.
float box(vec2 at, vec2 half_size, float corner) {
  vec2 q = abs(at) - half_size + corner;
  return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - corner;
}

// The distance to an arc of radius r from its middle direction, half_angle to each side.
float arc(vec2 at, float middle, float half_angle, float r) {
  float s = sin(middle);
  float c = cos(middle);
  vec2 p = vec2(abs(c * at.y - s * at.x), c * at.x + s * at.y);
  vec2 end = vec2(sin(half_angle), cos(half_angle));
  return end.y * p.x > end.x * p.y ? length(p - end * r) : abs(length(p) - r);
}

void main() {
  float edge = box(vAt, uHalf, uCorner);
  float px = max(length(vec2(dFdx(edge), dFdy(edge))), 1e-5);
  float line = uOpen > 0.0 ? arc(vAt, HALF_TURN / 2.0, HALF_TURN - uOpen, uCorner) : abs(edge);
  float ink = 1.0 - smoothstep(uLine - 0.6, uLine + 0.6, line / px);
  float under = (1.0 - smoothstep(uLine + 0.9, uLine + 2.4, line / px)) * 0.75;
  vec3 colour = uInk;
  float show = max(ink, under);
  colour *= ink / max(show, 1e-4);
  if (uFilled.y > 0.0) {
    float turned = 1.0 - smoothstep(uLine + 0.1, uLine + 1.3, arc(vAt, uFilled.x, uFilled.y, uCorner) / px);
    colour = mix(colour, uAccent, turned);
    show = max(show, turned);
  }
  float inside = (1.0 - smoothstep(-0.5, 0.5, edge / px)) * uFill;
  colour = mix(uAccent, colour, show / max(show + inside * (1.0 - show), 1e-4));
  show = show + inside * (1.0 - show);
  show *= uShow;
  // One wave that leaves the line and fades.
  float wave = (1.0 - smoothstep(0.0, 2.0, abs(edge / px - uHalo * 12.0))) * (1.0 - uHalo) * step(0.0, uHalo) * 0.8;
  colour = mix(colour, uInk, wave * (1.0 - show));
  show = max(show, wave);
  if (show < 0.004) discard;
  gl_FragColor = vec4(colour, show);
  #include <colorspace_fragment>
}`;

const LIGHT = new Color("#f3f2ee");

/** One mark, what it says of, and how a frame changes it. */
interface Mark {
  readonly mesh: Mesh<PlaneGeometry, ShaderMaterial>;
  readonly place: Place;
  /** Null for the outline around a part's keys. */
  readonly control: Control | null;
  /** Shows only under a hand, as a key does inside the outline of its keypad. */
  readonly shy: boolean;
  /** The switch's index in a frame's `switches`, or -1. */
  readonly channel: number;
  /** Half the gap of a knob's gauge at its foot, in radians, or 0 for a whole ring. */
  readonly open: number;
  /** For a stick, whose mark tilts with it: where the mark lies seen from the cap. */
  readonly under: Matrix4 | undefined;
}

/** The matrix that lays a mark's plane on `place`. The plane's own +X runs across the part and +Y
 * up it. */
function lay({ middle, axis, across }: Place): Matrix4 {
  const up = new Vector3().crossVectors(axis, across);
  return new Matrix4().makeBasis(across, up, axis).setPosition(middle.clone().addScaledVector(axis, ABOVE_MM));
}

function markOf(name: string, place: Place, control: Control | null, shy: boolean, channels: readonly Ref[]): Mark {
  // The composer's depth passes draw front faces. This face looks down, and draws from behind, so
  // an outline or a bloom never takes a mark for a surface.
  const geometry = new PlaneGeometry(2, 2);
  geometry.setIndex([0, 1, 2, 2, 1, 3]);
  const material = new ShaderMaterial({
    vertexShader,
    fragmentShader,
    uniforms: {
      uHalf: { value: new Vector2() },
      uCorner: { value: 0 },
      uOpen: { value: 0 },
      uFilled: { value: new Vector2() },
      uInk: { value: new Color() },
      uAccent: { value: new Color() },
      uShow: { value: 0 },
      uFill: { value: 0 },
      uHalo: { value: -1 },
      uLine: { value: 1 },
    },
    side: BackSide,
    transparent: true,
    depthWrite: false,
    toneMapped: false,
  });
  const mesh = new Mesh(geometry, material);
  mesh.name = `mark:${name}`;
  mesh.matrixAutoUpdate = false;
  mesh.frustumCulled = false;
  mesh.raycast = () => {};
  mesh.renderOrder = 1;
  const at = lay(place);
  mesh.matrix.copy(at);
  const cap = control?.kind === "stick" ? control.stick.node : undefined;
  const sweep = control?.kind === "dial" ? control.dial.sweep : undefined;
  return {
    mesh,
    place,
    control,
    shy,
    channel: control?.press === undefined ? -1 : channels.indexOf(control.press),
    open: sweep === undefined ? 0 : Math.max(0.2, Math.PI - sweep / 2),
    under: cap === undefined ? undefined : new Matrix4().copy(cap.matrixWorld).invert().multiply(at),
  };
}

const eye = new Vector3();
/** Whether the person asks for less motion, which may change while the page is open. */
const lessMotion = () => (typeof window.matchMedia === "function" ? window.matchMedia("(prefers-reduced-motion: reduce)") : null);

/** The marks of `controls`. The one under the pointer turns to the brand's colour, and a
 * switch that is closed fills its own. */
export function Marks({
  controls,
  channels,
  frame,
  hover,
  first,
  used,
}: {
  controls: readonly Control[];
  /** The scene's `channels.switches`. */
  channels: readonly Ref[];
  frame: RefObject<FrameMessage | null>;
  hover: HoverStore;
  /** The button that asks for a hand until there is one, or null for the first thing to touch. */
  first: Ref | null;
  /** A person has touched the board, so the marks step back. */
  used: boolean;
}) {
  const marks = useMemo(() => {
    const groups = new Map<string, Place[]>();
    for (const { group, place } of controls) if (group !== undefined) groups.set(group, [...(groups.get(group) ?? []), place]);
    return [
      ...controls.map((control) => markOf(control.ref, control.place, control, control.group !== undefined, channels)),
      ...[...groups].map(([name, places]) => markOf(`@${name}`, placeAround(places) as Place, null, false, channels)),
    ];
  }, [channels, controls]);
  useEffect(
    () => () => {
      for (const { mesh } of marks) {
        mesh.geometry.dispose();
        mesh.material.dispose();
      }
    },
    [marks],
  );
  const orange = useMemo(() => new Color(getComputedStyle(document.documentElement).getPropertyValue("--brand").trim() || "#ff6a13"), []);
  const motion = useMemo(lessMotion, []);
  const since = useRef<number | null>(null);
  const invalidate = useThree((state) => state.invalidate);
  /** The wave's next picture. Any picture before it shows the wave too, and puts it off. */
  const next = useRef<ReturnType<typeof setTimeout>>(undefined);
  useEffect(() => () => clearTimeout(next.current), []);
  /** When the first button's pulses began, and after when no further one begins, in seconds. */
  const call = useRef({ from: 0, until: 0 });
  /** How far the pulse at `now` has gone, from 0 to 1, or -1 while the button rests. */
  const pulse = (now: number) => {
    const { from, until } = call.current;
    const gone = (now - from) / PULSE_S;
    return from + Math.floor(gone) * PULSE_S < until ? gone % 1 : -1;
  };
  const asks = first ?? controls[0]?.ref;
  useEffect(() => {
    if (used) return;
    const wake = () => {
      const now = performance.now() / 1000;
      if (pulse(now) < 0) call.current.from = now;
      call.current.until = now + CALL_S;
    };
    window.addEventListener("pointermove", wake);
    window.addEventListener("pointerdown", wake);
    return () => {
      window.removeEventListener("pointermove", wake);
      window.removeEventListener("pointerdown", wake);
    };
  }, [used]);
  useFrame(({ camera, size }) => {
    const now = performance.now() / 1000;
    if (since.current === null) {
      since.current = now;
      call.current = { from: now, until: now + CALL_S };
    }
    const age = now - since.current;
    const hot = hover.get()?.control;
    const switches = frame.current?.switches;
    const params = frame.current?.params;
    // What the projection takes one mm to, in CSS px, a mm in front of the camera. The top view's
    // camera draws every depth at one size.
    const { elements } = camera.projectionMatrix;
    const scale = ((elements[5] as number) * size.height) / 2;
    const flat = elements[15] === 1;
    let waves = false;
    for (const { mesh, place, control, shy, channel, open, under } of marks) {
      const uniforms = mesh.material.uniforms as Record<string, { value: never }> & { [name: string]: { value: unknown } };
      const down = channel >= 0 && switches?.[channel] === 1;
      const lit = control !== null && (control.ref === hot || down);
      const calls = !used && asks !== undefined && (control?.press === asks || control?.ref === asks);
      mesh.visible = !shy || lit;
      if (!mesh.visible) continue;
      if (under !== undefined && control?.kind === "stick") {
        control.stick.node.updateWorldMatrix(true, false);
        mesh.matrix.multiplyMatrices(control.stick.node.matrixWorld, under);
      }
      mesh.matrixWorldNeedsUpdate = true;
      // How big one CSS px is here, in mm.
      const px = (flat ? 1 : -eye.copy(place.middle).applyMatrix4(camera.matrixWorldInverse).z) / scale;
      const wide = (half: number) => Math.max(half + Math.min(ROOM_MM[1], Math.max(ROOM_MM[0], half * ROOM)), LEAST_PX * px);
      const [x, y] = place.radius === undefined ? place.half.map(wide) : [wide(place.radius), wide(place.radius)];
      const half = [x as number, y as number] as const;
      const corner = place.radius === undefined ? cornerOf(half, place.half) : half[0];
      // Room for the line, its dark edge and a wave.
      const reach = 16 * px;
      const position = mesh.geometry.getAttribute("position");
      [-1, 1, 1, 1, -1, -1, 1, -1].forEach((sign, k) => {
        position.array[Math.floor(k / 2) * 3 + (k % 2)] = sign * ((k % 2 === 0 ? half[0] : half[1]) + reach);
      });
      position.needsUpdate = true;
      const set = (name: string, value: unknown) => {
        (uniforms[name] as { value: unknown }).value = value;
      };
      (uniforms.uHalf as { value: Vector2 }).value.set(half[0], half[1]);
      set("uCorner", corner);
      set("uOpen", open);
      set("uAccent", orange);
      set("uInk", open === 0 && (lit || calls) ? orange : LIGHT);
      set("uLine", lit ? 1.1 : 0.8);
      // A cap as big as a stick's stays its own colour under the fill.
      set("uFill", !down ? 0 : control?.kind === "button" ? 0.6 : 0.3);
      set("uShow", lit || calls ? LIT : used ? USED : FRESH);
      const halo = motion?.matches === true ? -1 : age < HELLO_S ? age / HELLO_S : calls ? pulse(now) : -1;
      set("uHalo", halo);
      if (halo >= 0) waves = true;
      const filled = uniforms.uFilled as { value: Vector2 };
      filled.value.set(0, 0);
      if (lit && open > 0 && control?.kind === "dial") {
        const { param, channel: index, axis, node, sweep = 0 } = control.dial;
        const low = param.min ?? param.above ?? 0;
        const high = param.max ?? param.below ?? 1;
        const share = ((params?.[index] ?? param.start) - low) / (high - low);
        // From above, a knob whose value rises right-handed about the way out of the part turns
        // anticlockwise.
        const rises = eye.copy(axis).transformDirection((node.parent ?? node).matrixWorld).dot(place.axis) > 0 ? 1 : -1;
        const from = Math.PI / 2 - (rises * sweep) / 2;
        filled.value.set(from + (rises * share * sweep) / 2, Math.max(0.01, (share * sweep) / 2));
      }
    }
    clearTimeout(next.current);
    if (waves) next.current = setTimeout(invalidate, WAVE_MS);
  });
  return (
    <group name="marks">
      {marks.map(({ mesh }) => (
        <primitive key={mesh.uuid} object={mesh} />
      ))}
    </group>
  );
}
