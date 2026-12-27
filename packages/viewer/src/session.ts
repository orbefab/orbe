import type { Command, CurrentLinks, Reply, ReplyError, ToViewer } from "./protocol";

/** A command's reply. The one to `currents` with `on` also gives each wire and what it carries. */
export type Answer = Reply & { readonly currents?: CurrentLinks };

/** Where the viewer's messages come from and its commands go: a WebSocket to the session
 * process, or orbe-wasm's Worker. */
export interface SessionSource {
  /** Calls `listener` with every message from now on, and returns the unsubscribe. A source
   * sends the current scene, then the last test result if it has one, then the latest frame, to
   * each new listener. That frame carries
   * the serial text already delivered, bounded to 4096 bytes, and the network lines already
   * delivered, bounded to 256. */
  subscribe(listener: (message: ToViewer) => void): () => void;
  /** Rejects when the command never reached the session. */
  send(command: Command): Promise<Answer>;
  /** Frees what the source holds, such as its Worker and object URLs or its socket. Listeners
   * get nothing more, and commands reject. A page calls it when it shows another session or
   * unmounts. */
  close(): void;
}

/** The reply's error as the CLI prints it, such as `error[ended]: …` with its hint below. */
export function errorText(error: ReplyError): string {
  const head = `error[${error.code}]: ${error.message}`;
  return error.hint === "" ? head : `${head}\n  hint: ${error.hint}`;
}

/** The command as the CLI writes it, such as `press @btn1`. */
export function commandLine(command: Command): string {
  switch (command.cmd) {
    case "press":
      return "x" in command ? `press ${command.ref} ${command.x} ${command.y}` : `press ${command.ref}`;
    case "release":
      return `release ${command.ref}`;
    case "play":
    case "pause":
    case "let_go":
      return command.cmd;
    case "currents":
      return `currents ${command.on ? "on" : "off"}`;
    case "set":
      return `set ${"ref" in command ? command.ref : command.quantity} ${command.value}`;
    case "get":
      return `get ${command.ref}`;
    case "snapshot":
      return "snapshot";
  }
}
