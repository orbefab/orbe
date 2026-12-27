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
      <BlockPlayer buildPage={`block.html?project=${project.id}&view=build`} name={project.id} registry="registry/" summary={project.says} wasm="orbe-wasm/" />
    </div>
  </StrictMode>,
);
