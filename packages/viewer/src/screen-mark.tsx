// The mark on a screen whose glass will likely look wrong on the real part, because the firmware
// never sent the settings that glass needs. The picture under it stays as the session draws it.

import { useFrame } from "@react-three/fiber";
import { type RefObject, useMemo } from "react";
import { Box3, type BufferAttribute, Mesh, type Object3D, Vector3 } from "three";
import type { DrawnScene } from "./draw";

/** The channels of the screens that will likely look wrong, from a frame's `screen_wrong`, as one
 * string, so the same screens again are no change. */
export const wrongScreens = (wrong: readonly boolean[] | undefined): string =>
  (wrong ?? []).flatMap((now, channel) => (now ? [channel] : [])).join(" ");

/** The marks, one per channel of `wrong`. {@link ScreenMarkPlaces} moves them. */
export function ScreenMarks({ wrong, nodes }: { wrong: string; nodes: RefObject<Map<string, HTMLElement>> }) {
  if (wrong === "") return null;
  return wrong.split(" ").map((channel) => (
    <div
      className="pointer-events-none absolute left-0 top-0 z-[4] flex w-max items-center gap-1.5 rounded-full bg-orbe-panel py-1 pl-1 pr-2.5 font-orbe text-xs font-semibold leading-none text-orbe-fg shadow-orbe"
      data-channel={channel}
      data-testid="screen-wrong"
      key={channel}
      ref={(node) => {
        if (node === null) nodes.current.delete(channel);
        else nodes.current.set(channel, node);
      }}
      style={{ visibility: "hidden" }}
    >
      <span aria-hidden="true" className="grid size-[1.125rem] shrink-0 place-items-center rounded-full bg-orbe-warn text-xs font-bold leading-none text-black">
        !
      </span>
      Likely wrong on the real screen
    </div>
  ));
}

/** The points of a glass's outline and surface, its middle and the way it faces, in the scene. */
function faceOf(glass: Object3D): { readonly points: readonly Vector3[]; readonly middle: Vector3; readonly out: Vector3 } {
  glass.updateWorldMatrix(true, true);
  const points: Vector3[] = [];
  glass.traverse((object) => {
    if (!(object instanceof Mesh)) return;
    const at = object.geometry.getAttribute("position") as BufferAttribute;
    for (let k = 0; k < at.count; k += 1) points.push(new Vector3().fromBufferAttribute(at, k).applyMatrix4(object.matrixWorld));
  });
  return { points, middle: new Box3().setFromPoints(points).getCenter(new Vector3()), out: new Vector3(0, 0, 1).transformDirection(glass.matrixWorld) };
}

const spot = new Vector3();

/** Moves each mark onto the lower edge of its glass, as the camera draws it, each frame. A glass
 * that faces away or is out of the picture has none. */
export function ScreenMarkPlaces({ built, wrong, nodes }: { built: DrawnScene | null; wrong: string; nodes: RefObject<Map<string, HTMLElement>> }) {
  const faces = useMemo(() => {
    const channels = wrong === "" ? [] : wrong.split(" ");
    return channels.flatMap((channel) => {
      const glass = built?.screens.find((screen) => screen.channel === Number(channel))?.glass;
      return glass === undefined ? [] : [{ channel, ...faceOf(glass) }];
    });
  }, [built, wrong]);
  useFrame(({ camera, size }) => {
    for (const { channel, points, middle, out } of faces) {
      const node = nodes.current.get(channel);
      if (node === undefined) continue;
      const front = spot.copy(camera.position).sub(middle).dot(out) > 0;
      const seen = points.map((at) => spot.copy(at).project(camera).toArray());
      const [xs, ys] = [seen.map(([x]) => ((x + 1) / 2) * size.width), seen.map(([, y]) => ((1 - y) / 2) * size.height)];
      const [left, right, top, bottom] = [Math.min(...xs), Math.max(...xs), Math.min(...ys), Math.max(...ys)];
      if (!front || seen.some(([, , z]) => z > 1) || right < 0 || left > size.width || bottom < 0 || top > size.height) {
        node.style.visibility = "hidden";
        continue;
      }
      const [width, height] = [node.offsetWidth, node.offsetHeight];
      const x = Math.max(4, Math.min((left + right - width) / 2, size.width - width - 4));
      const y = Math.max(4, Math.min(bottom - height / 2, size.height - height - 4));
      node.style.transform = `translate(${x}px, ${y}px)`;
      node.style.visibility = "visible";
    }
  });
  return null;
}
