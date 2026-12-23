import { AGENTS } from "@orbe/brand/agents";
import { GITHUB } from "@orbe/brand/links";
import { agentMessage, INSTALL_STEPS } from "@orbe/brand/message";
import {
  ABOUT,
  AGENTS_SECTION,
  BOARDS,
  HERO,
  ORBE_LINKS,
  PROJECTS,
  SEARCH,
  START,
} from "./orbe";

const PARTS = "https://orbefab.com/orbe/parts/";
const BLOCKS = "https://orbefab.com/orbe/blocks/";

const [first, ...others] = START.ideas;
const message = agentMessage(first.text, first.text);

const projects = PROJECTS.items.map(
  ({ name, wish, checks, block }) =>
    `### ${name}\n\nI want ${wish}\n\n${checks.map((check) => `- ${check}`).join("\n")}\n\nIt is the Block [${block}](${BLOCKS}${block}/).`,
);

const boards = BOARDS.items.map(({ id, name, about }) => `- [${name}](${PARTS}${id}/): ${about}`);

/** The home page for agents, which get it from src/server.ts. */
export const HOME_MARKDOWN = `# orbe

${SEARCH.description}

${ABOUT}

## Install

${INSTALL_STEPS}

## ${START.title}

${START.lead}

\`\`\`text
${message.before}${message.idea}${message.after}
\`\`\`

Put your own idea in the first line. Some others:

${others.map(({ text }) => `- ${text}`).join("\n")}

## What it works with

${AGENTS_SECTION.lead} Some of them:

${AGENTS.map(({ name }) => `- ${name}`).join("\n")}

${START.computer}

## Projects we tested in orbe

Each list is what the project's own test checks. A theremin, the Block
[${HERO.block}](${BLOCKS}${HERO.block}/), is the project at the top of the page.

${projects.join("\n\n")}

## ${BOARDS.title}

${boards.join("\n")}

${BOARDS.more} [${BOARDS.all}](${PARTS})

## Links

${ORBE_LINKS}
- [GitHub](${GITHUB}): the source, under MIT or Apache-2.0
`;
