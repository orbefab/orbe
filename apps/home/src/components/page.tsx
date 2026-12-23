import { Footer } from "@orbe/brand/footer";
import { Header } from "@orbe/brand/header";
import type { ReactNode } from "react";
import { FOOTER, GITHUB, MENU } from "../lib/orbe";

/** The menu lies over the top of `children`, which leave it room. */
export function Page({ children }: { children: ReactNode }) {
  return (
    <div className="relative flex min-h-screen flex-col overflow-x-clip text-lg leading-normal">
      <Header className="absolute inset-x-0 top-0 z-20" github={GITHUB} home="/" links={MENU} />
      <main className="flex-1">{children}</main>
      <Footer lists={FOOTER} />
    </div>
  );
}
