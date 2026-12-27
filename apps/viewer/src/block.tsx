// A Block's page for the trial, made of the site's own parts: its header, its window and its cards.
import { cn, COLUMN } from "@orbe/brand/classes";
import { Header } from "@orbe/brand/header";
import { GITHUB, MENU } from "@orbe/brand/links";
import { MessageCard } from "@orbe/brand/message-card";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import type { SourceFile } from "../../site/src/circuit";
import { CircuitStage } from "../../site/src/components/circuit-stage";
import { LiveCircuit } from "../../site/src/components/live-circuit";
import { Crumb, PageTitle, Section } from "../../site/src/pages/layout";
import "../../site/src/site.css";
import { projectNow, Strip } from "./trial";

/** A file of the build, as its registry has it. */
interface Entry {
  readonly path: string;
  readonly url: string;
}
const json = (url: string) => fetch(`registry/${url}`).then((response) => response.json());
const project = projectNow();
const { items } = (await json("index.json")) as { items: { name: string; url: string }[] };
const { files } = (await json(items.find(({ name }) => name === project.id)?.url ?? "")) as { files: Entry[] };
const sources = await Promise.all(
  files
    .filter(({ path }) => path === "scene.jsonc" || (path.startsWith("firmware/") && path.endsWith(".ino")))
    .map(async ({ path, url }): Promise<SourceFile> => {
      const text = await fetch(`registry/${url}`).then((response) => response.text());
      return { path, text, group: path === "scene.jsonc" ? "Scene" : "Sketch", bytes: text.length, license: "MIT", sha256: path };
    }),
);
const IDEAS = [{ name: "Best time", text: "a marble game that keeps my best time", picture: "" }] as const;

function Page() {
  return (
    <div className="flex min-h-screen flex-col overflow-x-clip text-[17px] leading-normal">
      <Strip place="block.html" project={project} />
      <Header github={GITHUB} home="index.html" links={MENU} />
      <main className={cn(COLUMN, "min-w-0 flex-1 pt-5 pb-[84px] lg:pt-11 lg:pb-[120px]")}>
        <article className="min-w-0">
          <Crumb group={{ href: "#", label: "Builds" }} list={{ href: "#", label: "Blocks" }} />
          <PageTitle>{project.title}</PageTitle>
          <div className="mt-5 grid grid-cols-[minmax(0,1fr)] gap-4 lg:mt-6 lg:grid-cols-[minmax(0,1fr)_464px] lg:gap-5">
            <CircuitStage sources={sources} steps={project.guide}>
              {(shown) => <LiveCircuit alt={project.title} name={project.id} picture={null} registry="registry/" shown={shown} wasm="orbe-wasm/" />}
            </CircuitStage>
            <MessageCard block={project.id} ideas={IDEAS}>
              <h2 className="font-[650] text-[23px] leading-[1.15] tracking-[-0.025em]">Make it yours</h2>
              <p className="mt-[5px] mb-4 text-[15.5px] text-muted-foreground leading-[1.45]">Paste this into your agent. It installs orbe, a free simulator, and starts from this circuit.</p>
            </MessageCard>
          </div>
          <Section title="How it works">
            <p className="max-w-[760px]">{project.says}</p>
            <p className="mt-3 max-w-[760px] text-muted-foreground">The rest of the page follows here, so a phone has something to scroll past the circuit.</p>
            <div className="mt-4 h-96 rounded-[20px] bg-card shadow-[inset_0_0_0_1px_var(--border)]" />
          </Section>
        </article>
      </main>
    </div>
  );
}
createRoot(document.getElementById("root") as HTMLElement).render(<StrictMode><Page /></StrictMode>);
