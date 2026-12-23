import { cn } from "./classes";
import antigravity from "./logos/antigravity.svg";
import claude from "./logos/claude.svg";
import cursor from "./logos/cursor.svg";
import copilot from "./logos/github-copilot.svg";
import openai from "./logos/openai.svg";
import opencode from "./logos/opencode.svg";

/** `mono` marks are drawn in one color, black on light and white on dark. */
export const AGENTS = [
  { name: "Claude Code", logo: claude, mono: false },
  { name: "Codex", logo: openai, mono: true },
  { name: "Cursor", logo: cursor, mono: true },
  { name: "OpenCode", logo: opencode, mono: true },
  { name: "Antigravity", logo: antigravity, mono: false },
  { name: "GitHub Copilot", logo: copilot, mono: true },
] as const;

/** An agent's logo. Give `alt` where the name is not beside it or on the button around it. */
export function AgentMark({
  agent,
  alt = "",
  className,
}: {
  agent: (typeof AGENTS)[number];
  alt?: string;
  className?: string;
}) {
  return (
    <img alt={alt} className={cn(agent.mono && "dark:invert", className)} loading="lazy" src={agent.logo} />
  );
}
