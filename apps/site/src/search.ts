// `orbe search`'s rule, from `search_index` in apps/orbe/src/registry_client.rs. The site's
// Playwright suite, which scripts/check-site.sh runs, compares the two on the same queries.

/** The fields `orbe search` reads of a part. */
export interface Searchable {
  readonly name: string;
  readonly title: string;
  readonly maker?: string | null;
  readonly number?: string | null;
  readonly description?: string;
  readonly categories?: readonly string[];
}

export const wordsOf = (text: string) =>
  text
    .split(/[^A-Za-z0-9]/)
    .filter((word) => word !== "")
    .map((word) => word.toLowerCase());

const wordsIn = (query: string) =>
  query
    .split(/\s+/)
    .filter((word) => word !== "")
    .map((word) => word.toLowerCase());

const compact = (text: string) => text.toLowerCase().replace(/[^a-z0-9]/g, "");

const hyphenTokens = (text: string) =>
  text
    .split(/[^A-Za-z0-9_-]/)
    .filter((tok) => tok.includes("-") || tok.includes("_"))
    .map(compact)
    .filter((tok) => tok !== "");

const pairsOf = (words: readonly string[]) => words.slice(0, -1).map((word, index) => `${word}${words[index + 1] ?? ""}`);

/** 0 for an exact id, 1 when every word is a whole word of the id, the title or a tag, 2 for
 * the rest, or undefined when a word is in none of the fields, or there is no word. */
export function rank(part: Searchable, query: string): number | undefined {
  const words = wordsIn(query);
  if (words.length === 0) return undefined;
  const joined = words.join(" ");
  const categories = part.categories ?? [];
  const fields = [part.name, part.title, part.maker ?? "", part.number ?? "", part.description ?? "", ...categories];
  const haystack = fields.join("\n").toLowerCase();
  const titleWords = wordsOf(part.title);
  const nameWords = wordsOf(part.name);
  const normTokens = [
    ...fields.flatMap(hyphenTokens),
    compact(part.name),
    compact(part.maker ?? ""),
    compact(part.number ?? ""),
    ...categories.map(compact),
    ...categories.flatMap(wordsOf),
    ...nameWords,
    ...titleWords,
    ...pairsOf(titleWords),
    ...pairsOf(nameWords),
  ];
  const matches = words.every((word) => {
    if (haystack.includes(word)) return true;
    const c = compact(word);
    return c !== "" && normTokens.some((tok) => tok.startsWith(c));
  });
  if (!matches) return undefined;
  const id = part.name.toLowerCase();
  const cid = compact(part.name);
  const cjoined = compact(joined);
  if (id === joined || words.includes(id) || (cjoined !== "" && cid === cjoined) || words.some((word) => { const c = compact(word); return c !== "" && c === cid; })) {
    return 0;
  }
  const whole = [
    ...nameWords,
    ...titleWords,
    ...categories.flatMap(wordsOf),
    ...categories.map(compact),
    ...pairsOf(titleWords),
    ...pairsOf(nameWords),
  ];
  return words.every((word) => {
    if (whole.includes(word)) return true;
    const c = compact(word);
    return c !== "" && whole.includes(c);
  })
    ? 1
    : 2;
}

/** The parts whose id, title, maker, number, summary or tags hold every word of `query`, best
 * first, ids breaking ties. No words find nothing, as `orbe search` does. */
export function search<P extends Searchable>(parts: readonly P[], query: string): P[] {
  return parts
    .flatMap((part) => {
      const at = rank(part, query);
      return at === undefined ? [] : [{ at, part }];
    })
    .sort((a, b) => a.at - b.at || (a.part.name < b.part.name ? -1 : a.part.name > b.part.name ? 1 : 0))
    .map(({ part }) => part);
}

const singular = (word: string) => {
  if (/[a-z]{2}ies$/.test(word)) return `${word.slice(0, -3)}y`;
  if (/(?:ch|sh|ss|x)es$/.test(word)) return word.slice(0, -2);
  return /[a-z0-9]{2}[a-rt-z0-9]s$/.test(word) ? word.slice(0, -1) : word;
};
const plural = (word: string) => {
  if (/[a-z][^aeiou]y$/.test(word)) return `${word.slice(0, -1)}ies`;
  return /(?:ch|sh|s|x|z)$/.test(word) ? `${word}es` : `${word}s`;
};

/** The words of a search as typed, then each for one thing, then each for several. */
export const forms = (query: string): string[] => {
  const words = wordsIn(query);
  if (words.length === 0) return [];
  return [...new Set([words, words.map(singular), words.map((word) => plural(singular(word)))].map((each) => each.join(" ")))];
};

/** The parts a search on a page answers with: those `orbe search` finds, or else the parts of a group
 * by that name, such as "screens", or of the same words for one thing or for several. */
export function answer<P extends Searchable & { readonly section: string }>(parts: readonly P[], query: string): readonly P[] {
  const exact = search(parts, query);
  if (exact.length > 0) return exact;
  const grouped = parts.map((part) => ({ ...part, categories: [...(part.categories ?? []), part.section] }));
  for (const text of forms(query)) {
    const found = search(grouped, text);
    if (found.length > 0) return found.map(({ name }) => parts.find((part) => part.name === name) as P);
  }
  return [];
}
