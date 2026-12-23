/** The message a visitor pastes to their agent. This is the only copy of its text. */

export const INSTALL = "curl -fsSL https://orbefab.com/orbe/install.sh | sh";

/** How an agent gets orbe, in Markdown. */
export const INSTALL_STEPS = `Install it on Linux or on a Mac with Apple silicon:

    ${INSTALL}

Then run \`orbe skills get core\` and follow it. It tells an agent how to use orbe.`;

export interface Idea {
  /** On the idea's button. */
  name: string;
  /** What follows "I want to build". */
  text: string;
  /** The address of a small picture. */
  picture: string;
}

/**
 * Cut around the visitor's own words, so a page can mark them. `instead` takes their place when there
 * are none. `block` is the id of an orbe Block to start from.
 */
export function agentMessage(typed: string, instead: string, block?: string): { before: string; idea: string; after: string } {
  const idea = typed
    .replace(/\s+/g, " ")
    .trim()
    .replace(/^i (?:want|would like) to build\s*/i, "")
    .replace(/[\s.]+$/, "");
  return {
    before: "I want to build ",
    idea: idea || instead,
    after: `.${block === undefined ? "" : `\nStart from the orbe Block ${block}.`}
Use orbe to design and test it before I buy parts.
If orbe is not installed, run: ${INSTALL}
Then run \`orbe skills get core\` and follow it.`,
  };
}
