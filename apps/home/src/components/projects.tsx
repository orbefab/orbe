import { cn, COLUMN, FOCUS } from "@orbe/brand/classes";
import { Ring } from "@orbe/brand/mark";
import { Picture } from "@orbe/brand/picture";
import { useState } from "react";
import { blockPage, PROJECTS } from "../lib/orbe";
import { PillLink, Verdict } from "./controls";
import { Title } from "./section";

type Project = (typeof PROJECTS.items)[number];

/** One window, and a thumbnail for each project. */
export function Projects() {
  const [picked, setPicked] = useState<Project["id"]>(PROJECTS.items[0].id);

  return (
    <section className={cn(COLUMN, "pt-[92px] lg:pt-[136px]")} id="play">
      <Title>{PROJECTS.title}</Title>
      <div
        aria-live="polite"
        className="relative mt-[22px] h-[720px] overflow-hidden rounded-3xl bg-screen text-screen-foreground shadow-window sm:max-lg:h-[720px] lg:mt-9 lg:h-[600px]"
        data-projects
      >
        {PROJECTS.items.map((project) => (
          <ProjectView key={project.id} project={project} shown={project.id === picked} />
        ))}
      </div>
      <div className="mt-4 grid grid-cols-2 gap-3 lg:grid-cols-4 lg:gap-4" data-js>
        {PROJECTS.items.map((project) => (
          <button
            aria-pressed={project.id === picked}
            className={cn(
              "group flex cursor-pointer flex-col overflow-hidden rounded-[18px] bg-screen text-left sm:h-[92px] sm:flex-row-reverse sm:items-end shadow-[0_0_0_1px_var(--border)] aria-pressed:shadow-[0_0_0_3px_var(--brand)] lg:h-[116px]",
              FOCUS,
            )}
            key={project.id}
            onClick={() => setPicked(project.id)}
            type="button"
          >
            <Picture
              alt=""
              className="h-[84px] w-full min-w-0 object-cover opacity-75 transition-opacity group-hover:opacity-100 group-aria-pressed:opacity-100 sm:h-full sm:flex-1 sm:[mask-image:linear-gradient(90deg,transparent,#000_30%)]"
              src={`/home/project-${project.id}-small.webp`}
            />
            <span className="flex-none px-3.5 pt-1.5 pb-3 font-semibold text-[14.5px] text-screen-foreground leading-[1.2] sm:w-[104px] sm:pr-0 lg:w-[128px] lg:pb-[15px] lg:pl-[18px] lg:text-[15.5px]">
              {project.name}
            </span>
          </button>
        ))}
      </div>
    </section>
  );
}

function ProjectView({ project, shown }: { project: Project; shown: boolean }) {
  return (
    <div
      className={cn(
        "absolute inset-0 transition-[opacity,visibility] duration-[450ms] motion-reduce:transition-none",
        !shown && "invisible opacity-0",
      )}
      data-project
    >
      <div className="absolute inset-x-[26px] top-[18px] z-10 flex items-center justify-between text-[14.5px] text-screen-muted">
        <p className="flex items-center gap-2 font-semibold text-screen-foreground">
          <Ring className="size-6" />
          {project.name}
        </p>
        <span>Tested</span>
      </div>
      <div className="absolute inset-x-0 top-10 h-[284px] sm:max-lg:h-[400px] lg:top-0 lg:left-auto lg:h-full lg:w-[67.6%]">
        <Picture
          {...project.picture}
          alt={project.alt}
          className={cn(
            "size-full object-contain lg:[mask-image:linear-gradient(90deg,transparent,#000_24%)]",
            project.whole ? "lg:pt-10 lg:pb-2.5" : "lg:object-cover",
          )}
          src={`/home/project-${project.id}.webp`}
        />
      </div>
      <div className="absolute top-[326px] right-5 left-6 sm:max-lg:top-[450px] lg:top-28 lg:right-auto lg:left-11 lg:w-[400px]">
        <h3 className="font-[650] text-[29px] leading-[1.08] tracking-[-0.035em] lg:text-[42px]">
          I want <span className="text-[#ff7a26]">{project.wish}</span>
        </h3>
        <ul className="mt-3 lg:mt-[26px] lg:w-[364px]">
          {project.checks.map((check) => (
            <li className="flex gap-[13px] text-balance py-1.5 text-[#d5d6da] text-[15.5px] lg:py-[11px] lg:text-[16.5px]" key={check}>
              <Verdict ok />
              {check}
            </li>
          ))}
        </ul>
        <PillLink className="mt-3 max-lg:py-[9px] lg:mt-[26px]" href={blockPage(project.block)} look="line">
          {PROJECTS.play}
        </PillLink>
      </div>
    </div>
  );
}
