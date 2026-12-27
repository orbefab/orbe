/** What `act` gives, or null on a page that keeps nothing, such as a sandboxed frame, where the
 * viewer works the same. */
function tried<T>(act: () => T): T | null {
  try {
    return act();
  } catch {
    return null;
  }
}

/** Reads and writes one key of the page's storage. */
export const stored = {
  get: (key: string) => tried(() => window.localStorage.getItem(key)),
  set: (key: string, value: string) => void tried(() => window.localStorage.setItem(key, value)),
};

/** `orbe open` serves each session on a port of its own, and a browser keeps storage by port. It
 * shares a cookie between them. */
const eachPort = () => window.location.hostname === "127.0.0.1";

/** The same for one word, which every session of `orbe open` shares. */
export const storedWord = {
  get: (key: string) => tried(() => (eachPort() ? (document.cookie.match(`${key}=([a-z]+)`)?.[1] ?? null) : window.localStorage.getItem(key))),
  set: (key: string, word: string) =>
    void tried(() => (eachPort() ? (document.cookie = `${key}=${word}; path=/; max-age=31536000; samesite=strict`) : window.localStorage.setItem(key, word))),
};
