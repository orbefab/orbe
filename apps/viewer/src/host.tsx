// Somebody else's page with a Block in a frame, at three widths.
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "./host.css";
import { ways } from "@orbe/viewer/way";
import { projectNow, Strip } from "./trial";

const params = new URLSearchParams(window.location.search);
const project = projectNow();
// The frames keep the address they opened with. A switch reaches them as a message.
const src = `embed.html?project=${project}&level=${ways().level}`;
const only = params.get("only");
const FRAMES = [
  ["760", 760, 480, "In a wide article, 760 px", ""],
  ["folded", 760, 480, "The same frame, with the controls folded away from the start", "&folded"],
  ["480", 480, 400, "In a narrow column, 480 px", ""],
  ["phone", 358, 400, "As a phone shows it, 358 px", ""],
] as const;

function Page() {
  // A phone has room for one width: its own.
  const phone = window.innerWidth < 520;
  const shown = FRAMES.filter(([id]) => (only !== null ? id === only : phone ? id === "phone" : true));
  return (
    <>
      <Strip place="host.html" project={project} />
      <main>
        <h1>A weekend with a breadboard and a sensor</h1>
        <p>This stands for a page that is not ours. Somebody put the circuit into their article with one line of HTML.</p>
        {shown.map(([id, width, height, name, more]) => (
          <figure key={id}>
            <figcaption>{name}</figcaption>
            <iframe height={height} loading="lazy" src={src + more} style={{ width: phone ? "100%" : width }} title={`The circuit, ${id}`} />
          </figure>
        ))}
        <p>And the article goes on. On a phone, one finger on the picture still scrolls this page.</p>
        <p className="fill" />
      </main>
    </>
  );
}
createRoot(document.getElementById("root") as HTMLElement).render(<StrictMode><Page /></StrictMode>);
