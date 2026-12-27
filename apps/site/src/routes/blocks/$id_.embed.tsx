import { Ring } from "@orbe/brand/mark";
import { createFileRoute } from "@tanstack/react-router";
import { LiveCircuit } from "../../components/live-circuit";
import { getBlockPlayer } from "../../data";
import { head } from "../../head";
import { at } from "../../paths";

/** Runs before the page does. In a frame on another site's page the viewer finds no storage, so nothing is
 * saved in the reader's browser there. A press on Play before the page is ready counts. */
const FIRST = `try { void top.document } catch { Object.defineProperty(window, "localStorage", { value: null }) }
addEventListener("click", ({ target }) => {
  const start = target.closest("[data-start]");
  if (start) { window.orbePressed = true; start.dataset.busy = "" }
}, true)`;

// A trailing underscore keeps this off the Block page's layout. The path is still
// /blocks/$id/embed. Other people's pages frame it, so the address stays. The build lists each one.
export const Route = createFileRoute("/blocks/$id_/embed")({
  loader: ({ params }) => getBlockPlayer({ data: params.id }),
  head: ({ loaderData, params }) => {
    const page = head({
      title: loaderData?.title ?? params.id,
      description: loaderData?.description ?? loaderData?.title ?? "",
      path: at.blockEmbed(params.id),
      noindex: true,
    });
    return { ...page, scripts: [{ children: FIRST }] };
  },
  component: EmbedPage,
});

/** The circuit, and under it one line with its name and orbe's mark, a link to the Block's page. */
function EmbedPage() {
  const { name, title, short, description, picture, scene, pack } = Route.useLoaderData();
  return (
    <div className="scheme-dark flex h-dvh min-w-0 flex-col bg-screen text-screen-foreground" data-testid="block-embed">
      <div className="min-h-0 flex-1">
        <LiveCircuit alt={description ?? title} name={name} onPress pack={pack} picture={picture} registry={at.registry} scene={scene} wasm={at.wasm} />
      </div>
      <a
        aria-label={`${short} on orbe`}
        className="flex h-9 flex-none items-center gap-3 px-3.5 text-[14px] text-screen-muted -outline-offset-3 hover:text-screen-foreground focus-visible:outline-3 focus-visible:outline-screen-foreground"
        data-testid="embed-strip"
        href={at.block(name)}
        rel="noopener"
        target="_blank"
      >
        <span className="min-w-0 flex-1 truncate">{short}</span>
        <Ring className="size-[18px]" />
      </a>
    </div>
  );
}
