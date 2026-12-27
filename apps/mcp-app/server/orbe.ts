// Runs the `orbe` program on a project's folder. The address of a session's page holds that session's
// token, so it stays in this process: no tool answers with it and nothing prints it.
import { execFile } from "node:child_process";
import { existsSync } from "node:fs";
import { basename, isAbsolute, join, resolve } from "node:path";
import { promisify } from "node:util";

const run = promisify(execFile);

// An AI app starts a server with few of the person's variables. Without this one orbe looks for its
// sessions in another folder, and opens a second one beside the one the person's agent runs.
const RUNTIME = `/run/user/${process.getuid?.()}`;
const env = { ...process.env, ...(process.env.XDG_RUNTIME_DIR === undefined && existsSync(RUNTIME) ? { XDG_RUNTIME_DIR: RUNTIME } : {}) };

export interface Circuit {
  readonly name: string;
  readonly folder: string;
}

/** Where a session's process serves its page and its WebSocket. */
export interface Address {
  readonly host: string;
  readonly token: string;
}

interface Envelope {
  readonly ok: boolean;
  readonly state?: string;
  readonly data?: { readonly url?: string };
  readonly error?: { readonly code: string; readonly message: string; readonly hint?: string };
}

export class OrbeError extends Error {}

export interface OrbeOptions {
  /** The program, `orbe` on the PATH unless named. */
  readonly bin: string;
  /** The session's name in each project. Without one it is orbe's own default, the session a
   * person's agent already uses. */
  readonly session?: string;
  /** Folders whose subfolders may be named without a path. */
  readonly projects: readonly string[];
}

export class Orbe {
  readonly #of: OrbeOptions;
  readonly #opening = new Map<string, Promise<Address>>();
  constructor(of: OrbeOptions) {
    this.#of = of;
  }

  /** The project `named`: a folder's path, or a name in one of the projects folders. */
  circuit(named: string): Circuit {
    const at = [...this.#of.projects.map((root) => join(root, named)), ...(isAbsolute(named) ? [resolve(named)] : [])];
    const inside = !named.includes("..");
    const folder = at.find((each) => inside && existsSync(join(each, "scene.jsonc")));
    if (folder === undefined) throw new OrbeError(`no circuit \`${named}\`: give the full path of a folder that holds scene.jsonc`);
    return { name: basename(folder), folder };
  }

  /** The text a command prints, or an error with what it printed instead. */
  async #text(circuit: Circuit, args: readonly string[]): Promise<string> {
    const session = this.#of.session === undefined ? [] : ["--session", this.#of.session];
    try {
      const { stdout } = await run(this.#of.bin, [...args, ...session], { cwd: circuit.folder, env, timeout: 40_000, maxBuffer: 8 << 20 });
      return stdout.trim();
    } catch (error) {
      const { stdout = "", stderr = "", message } = error as { stdout?: string; stderr?: string; message: string };
      throw new OrbeError((`${stdout}\n${stderr}`.trim() || message).slice(0, 4000));
    }
  }

  /** The running session's address, or null when none runs. */
  async address(circuit: Circuit): Promise<Address | null> {
    const text = await this.#text(circuit, ["show", "--no-browser", "--json"]).catch((error: Error) => error.message);
    const line = text.split("\n").find((each) => each.startsWith("{"));
    const envelope = line === undefined ? undefined : (JSON.parse(line) as Envelope);
    if (envelope?.ok === true && envelope.data?.url !== undefined) {
      const url = new URL(envelope.data.url);
      const token = new URLSearchParams(url.hash.slice(1)).get("t");
      if (url.hostname !== "127.0.0.1" || token === null) throw new OrbeError("orbe gave an address this server does not know");
      return { host: url.host, token };
    }
    if (envelope?.error?.code === "no_session") return null;
    throw new OrbeError(envelope?.error?.message ?? "orbe did not say where its page is");
  }

  /** Opens the scene again from its files, in the session that runs or a new one, and runs time. An
   * open page follows it. */
  async open(circuit: Circuit): Promise<string> {
    const said = await this.#text(circuit, ["open"]);
    await this.#text(circuit, ["play"]);
    return said;
  }

  /** The session's address, after opening the scene when nothing runs. Two calls at once open it once. */
  ensure(circuit: Circuit): Promise<Address> {
    const going = this.#opening.get(circuit.folder);
    if (going !== undefined) return going;
    const opening = this.#ensure(circuit).finally(() => this.#opening.delete(circuit.folder));
    this.#opening.set(circuit.folder, opening);
    return opening;
  }

  async #ensure(circuit: Circuit): Promise<Address> {
    const running = await this.address(circuit);
    if (running !== null) return running;
    await this.open(circuit);
    const opened = await this.address(circuit);
    if (opened === null) throw new OrbeError("the session closed as soon as it opened");
    return opened;
  }

  snapshot(circuit: Circuit): Promise<string> {
    return this.#text(circuit, ["snapshot"]);
  }

  close(circuit: Circuit): Promise<string> {
    return this.#text(circuit, ["close"]);
  }
}
