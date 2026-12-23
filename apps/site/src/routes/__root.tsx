import { ThemeHead } from "@orbe/brand/theme";
import { createRootRoute, HeadContent, Outlet, Scripts, useRouterState } from "@tanstack/react-router";
import type { ReactNode } from "react";
import { NotFoundPage } from "../pages/not-found";
import { Shell } from "../pages/layout";
import { at, sitePath } from "../paths";
import css from "../site.css?url";

/** With no script, a Block's files show in full under its picture, and nothing stretches beside them. */
const NO_SCRIPT = `[data-nojs],[data-nojs-tall]{display:block!important;height:auto!important}
[data-nojs-tall],[data-nojs-tall]+*{align-self:start}
[data-nojs-tall] [data-testid=block-stage]{height:400px;flex:none}
[data-nojs] pre{height:auto;max-height:400px}`;

/** The embed is the player alone, so the home page can frame it. */
const isEmbed = (pathname: string) => /^\/blocks\/[^/]+\/embed\/?$/.test(sitePath(pathname));

export const Route = createRootRoute({
  head: () => ({
    meta: [
      { charSet: "utf-8" },
      { name: "viewport", content: "width=device-width, initial-scale=1, viewport-fit=cover" },
      { property: "og:type", content: "website" },
      { property: "og:site_name", content: "Orbefab" },
      { property: "og:image", content: `https://orbefab.com${at.asset("logo.png")}` },
    ],
    links: [
      { rel: "stylesheet", href: css },
      { rel: "icon", href: at.asset("favicon.ico"), sizes: "any" },
      { rel: "icon", href: at.asset("favicon.svg"), type: "image/svg+xml" },
      { rel: "apple-touch-icon", href: at.asset("apple-touch-icon.png"), sizes: "180x180" },
    ],
  }),
  shellComponent: Document,
  component: RootView,
  notFoundComponent: NotFoundPage,
});

function RootView() {
  const pathname = useRouterState({ select: (state) => state.location.pathname });
  if (isEmbed(pathname)) return <Outlet />;
  return (
    <Shell>
      <Outlet />
    </Shell>
  );
}

function Document({ children }: { children: ReactNode }) {
  return (
    <html lang="en" suppressHydrationWarning>
      <head>
        <HeadContent />
        <ThemeHead />
        <noscript>
          <style>{NO_SCRIPT}</style>
        </noscript>
      </head>
      <body>
        {children}
        <Scripts />
      </body>
    </html>
  );
}
