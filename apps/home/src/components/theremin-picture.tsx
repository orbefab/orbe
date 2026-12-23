import { cn } from "@orbe/brand/classes";
import { Picture } from "@orbe/brand/picture";
import type { ComponentProps } from "react";
import type { Lights } from "../lib/theremin";

const FADED_EDGES =
  "[mask-composite:intersect] [mask-image:linear-gradient(90deg,transparent,#000_10%,#000_90%,transparent),linear-gradient(transparent,#000_14%,#000_94%,transparent)]";

/**
 * One frame of a strip of lights, over the picture it belongs to. All the frames are one file, so
 * none is missing while the hand moves. Before the file is there, the picture under it still shows.
 */
export function LightStrip({
  className,
  frame,
  lights,
  ...picture
}: ComponentProps<"img"> & { frame: number | null; lights: Lights }) {
  return (
    <div
      aria-hidden="true"
      className={cn("absolute overflow-hidden", FADED_EDGES, frame === null && "opacity-0", className)}
      style={{
        left: `${lights.x}%`,
        top: `${lights.y}%`,
        width: `${lights.width}%`,
        height: `${lights.height}%`,
      }}
    >
      <Picture
        alt=""
        className="absolute top-0 left-0 w-full max-w-none"
        draggable={false}
        style={{
          height: `${lights.frames * 100}%`,
          transform: `translateY(${(-(frame ?? 0) / lights.frames) * 100}%)`,
        }}
        {...picture}
      />
    </div>
  );
}
