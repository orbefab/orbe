/** The files in a pack build/pack.ts wrote, by their path in the registry. The first line lists each path
 * and its size, and the files follow in that order. */
export function readPack(pack: Uint8Array<ArrayBuffer>): ReadonlyMap<string, Uint8Array<ArrayBuffer>> {
  let from = pack.indexOf(0x0a) + 1;
  const list = JSON.parse(new TextDecoder().decode(pack.subarray(0, from))) as readonly (readonly [string, number])[];
  return new Map(list.map(([path, size]) => [path, pack.slice(from, (from += size))]));
}
