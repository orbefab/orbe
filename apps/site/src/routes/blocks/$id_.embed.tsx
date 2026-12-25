import { Ring } from "@orbe/brand/mark";
import { createFileRoute } from "@tanstack/react-router";
import { LiveCircuit } from "../../components/live-circuit";
import { getBlockPlayer } from "../../data";
import { head } from "../../head";
import { at } from "../../paths";

// A trailing underscore keeps this off the Block page's layout. The path is still
// /blocks/$id/embed. The line a Block page's Embed box gives frames it, and the build lists each one.
export const Route = createFileRoute("/blocks/$id_/embed")({
  loader: ({ params }) => getBlockPlayer({ data: params.id }),
  head: ({ loaderData, params }) =>
    head({
      title: loaderData?.title ?? params.id,
      description: loaderData?.description ?? loaderData?.title ?? "",
      path: at.blockEmbed(params.id),
      noindex: true,
    }),
  component: EmbedPage,
});

/** The circuit, and a strip under it with its name and where it comes from. */
function EmbedPage() {
  const { name, title, short, description, picture } = Route.useLoaderData();
  return (
    <div className="scheme-dark flex h-dvh min-w-0 flex-col bg-screen text-screen-foreground" data-testid="block-embed">
      <div className="min-h-0 flex-1">
        <LiveCircuit alt={description ?? title} name={name} onPress picture={picture} registry={at.registry} wasm={at.wasm} />
      </div>
      <div className="flex h-10 flex-none items-center gap-3 border-screen-border border-t px-3.5 text-[14px]">
        <span className="min-w-0 flex-1 truncate text-screen-muted" data-testid="embed-title">
          {short}
        </span>
        <a
          className="flex flex-none items-center gap-1.5 rounded-full py-1 font-semibold underline-offset-3 outline-offset-3 hover:underline focus-visible:outline-3 focus-visible:outline-screen-foreground"
          data-testid="embed-badge"
          href={at.block(name)}
          rel="noopener"
          target="_blank"
        >
          <Ring className="size-[18px]" />
          Runs on orbe
        </a>
      </div>
    </div>
  );
}
