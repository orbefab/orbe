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
import scene from "../../../try/blocks/level/scene.jsonc?raw";
import sketch from "../../../try/blocks/level/firmware/level/level.ino?raw";
import test from "../../../try/blocks/level/tests/level.test?raw";
import reachScene from "../../../try/blocks/reach/scene.jsonc?raw";
import reachSketch from "../../../try/blocks/reach/firmware/reach/reach.ino?raw";
import lampScene from "../../../try/blocks/lamp/scene.jsonc?raw";
import lampSketch from "../../../try/blocks/lamp/firmware/lamp/lamp.ino?raw";
import perfScene from "../../../try/blocks/lamp-perf/scene.jsonc?raw";
import { projectNow, Strip } from "./trial";

const file = (path: string, text: string, group: SourceFile["group"]): SourceFile => ({ path, text, group, bytes: text.length, license: "MIT", sha256: path });
const project = projectNow();
const PAGE =
  project === "lamp" || project === "lamp-perf"
    ? {
        title: project === "lamp" ? "Desk lamp you set with a hand" : "Desk lamp you set with a hand, soldered",
        group: "Lights",
        facts: project === "lamp" ? "Arduino Nano · on a breadboard" : "Arduino Nano · on a perfboard",
        how: "The HC-SR04 feels how high a hand is above the lamp, and that is how bright it gets. Hold still for a second and it stays. In a bright room it is off, and it goes off when it falls over.",
        sources: [file("firmware/lamp/lamp.ino", lampSketch, "Sketch"), file("scene.jsonc", project === "lamp" ? lampScene : perfScene, "Scene")],
      }
    : project === "level"
    ? {
        title: "Marble game with a tilt sensor",
        group: "Games",
        facts: "Arduino Nano · 9 wires · tested in orbe",
        how: "A GY-521 feels which way is down, and a marble on the 8 x 8 light matrix rolls that way. Roll it onto the blinking hole and the next hole opens.",
        sources: [file("firmware/level/level.ino", sketch, "Sketch"), file("scene.jsonc", scene, "Scene"), file("tests/level.test", test, "Test")],
      }
    : {
        title: "Distance bar with an HC-SR04",
        group: "Sensors",
        facts: "Arduino Nano · 19 wires · tested in orbe",
        how: "The HC-SR04 measures how far away the thing in front of it stands, and the stick of lights fills as it comes closer. The knob sets how far it looks.",
        sources: [file("firmware/reach/reach.ino", reachSketch, "Sketch"), file("scene.jsonc", reachScene, "Scene")],
      };
const IDEAS = project.startsWith("lamp")
  ? ([{ name: "Good night", text: "a desk lamp that dims by itself when I go to bed", picture: "" }] as const)
  : ([{ name: "Best time", text: "a marble game that keeps my best time", picture: "" }] as const);

function Page() {
  return (
    <div className="flex min-h-screen flex-col overflow-x-clip text-[17px] leading-normal">
      <Strip place="block.html" project={project} />
      <Header github={GITHUB} home="index.html" links={MENU} />
      <main className={cn(COLUMN, "min-w-0 flex-1 pt-5 pb-[84px] lg:pt-11 lg:pb-[120px]")}>
        <article className="min-w-0">
          <Crumb group={{ href: "#", label: PAGE.group }} list={{ href: "#", label: "Blocks" }} />
          <PageTitle>{PAGE.title}</PageTitle>
          <p className="mt-2 text-muted-foreground">{PAGE.facts}</p>
          <div className="mt-5 grid grid-cols-[minmax(0,1fr)] gap-4 lg:mt-6 lg:grid-cols-[minmax(0,1fr)_464px] lg:gap-5">
            <CircuitStage sources={PAGE.sources} steps={project === "level" || project === "reach"} tries>
              {(shown) => <LiveCircuit alt={PAGE.title} name={project} picture={null} registry="registry/" shown={shown} wasm="orbe-wasm/" />}
            </CircuitStage>
            <MessageCard block={project} ideas={IDEAS}>
              <h2 className="font-[650] text-[23px] leading-[1.15] tracking-[-0.025em]">Make it yours</h2>
              <p className="mt-[5px] mb-4 text-[15.5px] text-muted-foreground leading-[1.45]">Paste this into your agent. It installs orbe, a free simulator, and starts from this circuit.</p>
            </MessageCard>
          </div>
          <Section title="How it works">
            <p className="max-w-[760px]">{PAGE.how}</p>
            <p className="mt-3 max-w-[760px] text-muted-foreground">The rest of the page follows here, so a phone has something to scroll past the circuit.</p>
            <div className="mt-4 h-96 rounded-[20px] bg-card shadow-[inset_0_0_0_1px_var(--border)]" />
          </Section>
        </article>
      </main>
    </div>
  );
}
createRoot(document.getElementById("root") as HTMLElement).render(<StrictMode><Page /></StrictMode>);
