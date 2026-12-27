// The embed page of a Block, from the site's own player.
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { BlockPlayer } from "../../site/src/components/block-player";
import "../../site/src/site.css";
import { projectNow } from "./trial";

const project = projectNow();
const SAYS = {
  lamp: "A lamp you set with your hand. It goes off in a bright room, and when it falls over.",
  "lamp-perf": "A lamp you set with your hand. It goes off in a bright room, and when it falls over.",
  level: "Tilt the board, and the marble rolls.",
  reach: "Slide the block closer, and the bar fills.",
} as const;
createRoot(document.getElementById("root") as HTMLElement).render(
  <StrictMode>
    <div className="h-dvh min-w-0 bg-screen">
      <BlockPlayer folded={new URLSearchParams(window.location.search).has("folded")} buildPage={`block.html?project=${project}&view=build`} name={project} registry="registry/" summary={SAYS[project]} wasm="orbe-wasm/" />
    </div>
  </StrictMode>,
);
