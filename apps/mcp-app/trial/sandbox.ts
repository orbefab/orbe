// The frame around a view, as the MCP Apps specification asks for: another origin than the chat, and
// only the addresses the view named. `rules` picks how strict the pretend app is.

/** `may-reach`: the view may talk to the addresses it named, with an origin of its own.
 * `strict`: the same, with no origin at all and nothing but inline script, the strictest app we read.
 * `through-app`: no address, so everything goes through tool calls. */
export type Rules = "may-reach" | "strict" | "through-app";

const domains = (text: string | null): string => {
  const list: unknown = JSON.parse(text ?? "[]");
  return Array.isArray(list) ? list.filter((each): each is string => typeof each === "string" && /^(https?|wss?):\/\/[\w.*-]+(:\d+)?$/.test(each)).join(" ") : "";
};

export function sandbox(asked: URLSearchParams, chat: string): { html: string; policy: string } {
  const rules = asked.get("rules") as Rules;
  const connect = rules === "through-app" ? "" : domains(asked.get("connect"));
  const own = rules === "strict" ? "" : "'self' ";
  const policy = [
    "default-src 'none'",
    `script-src ${own}'unsafe-inline'`,
    `style-src ${own}'unsafe-inline'`,
    `img-src ${own}data:`,
    `connect-src ${connect || "'none'"}`,
    "frame-src 'none'",
    "object-src 'none'",
    "base-uri 'none'",
    `frame-ancestors ${chat}`,
  ].join("; ");
  const flags = rules === "strict" ? "allow-scripts allow-forms" : "allow-scripts allow-same-origin allow-forms";
  const html = `<!doctype html><style>html,body,iframe{margin:0;width:100%;height:100%;border:0;display:block;overflow:hidden;background:transparent}html{color-scheme:light dark}</style><script>
const chat = ${JSON.stringify(chat)};
addEventListener("DOMContentLoaded", () => {
  const view = document.createElement("iframe");
  view.setAttribute("sandbox", ${JSON.stringify(flags)});
  view.setAttribute("allow", "clipboard-write");
  addEventListener("message", ({ source, origin, data }) => {
    if (source === parent && origin === chat) {
      if (data?.method === "ui/notifications/sandbox-resource-ready") {
        view.srcdoc = data.params.html;
        document.body.append(view);
      } else view.contentWindow?.postMessage(data, "*");
    } else if (source === view.contentWindow) parent.postMessage(data, chat);
  });
  parent.postMessage({ jsonrpc: "2.0", method: "ui/notifications/sandbox-proxy-ready", params: {} }, chat);
});
</script>`;
  return { html, policy };
}
