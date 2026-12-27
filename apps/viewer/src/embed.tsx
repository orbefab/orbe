// The embed page of a Block, from the site's own player.
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { BlockPlayer } from "../../site/src/components/block-player";
import "../../site/src/site.css";
import { projectNow } from "./trial";

const project = projectNow();
createRoot(document.getElementById("root") as HTMLElement).render(
  <StrictMode>
    <div className="h-dvh min-w-0 bg-screen">
      <BlockPlayer buildPage={`block.html?project=${project}&view=build`} name={project} registry="registry/" summary={project === "level" ? "Tilt the board, and the marble rolls." : "Slide the block closer, and the bar fills."} wasm="orbe-wasm/" />
    </div>
  </StrictMode>,
);
