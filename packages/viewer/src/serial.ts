/** The most UTF-8 bytes of serial text a page holds. A frame sends at most this many. */
export const SERIAL_HOLD = 4096;

/** Shown above the kept bytes when earlier output was dropped. */
export const SERIAL_TRIMMED = "earlier output trimmed";

/** The text of one serial port a page shows, and how far it has read. */
export interface SerialView {
  readonly text: string;
  /** UTF-8 bytes of the port's text this view has caught up to. */
  readonly end: number;
  /** True when `text` leaves out earlier bytes, so the strip says {@link SERIAL_TRIMMED}. */
  readonly trimmed: boolean;
}

export const EMPTY_SERIAL: SerialView = { text: "", end: 0, trimmed: false };

/** Each serial port that has sent, by {@link portKey}, in the order they first did. */
export type SerialViews = ReadonlyMap<string, SerialView>;

export const EMPTY_VIEWS: SerialViews = new Map();

/** What one port sent, in a frame's `serial`. `text` is at most {@link SERIAL_HOLD} bytes. */
export interface SerialUpdate {
  /** The scene's part, such as `left`. */
  readonly ref: string;
  /** The port on its chip, such as `USART0`. */
  readonly port: string;
  readonly from: number;
  readonly text: string;
  /** True when `text` is not an append onto bytes already shown at `from`. */
  readonly replace?: boolean;
  /** True when `text` leaves out earlier bytes the session still has. */
  readonly trimmed?: boolean;
}

/** What a page calls a port, such as `left USART0`. */
export function portKey(update: SerialUpdate): string {
  return `${update.ref} ${update.port}`;
}

/** Applies each port's update in a frame to that port's own text. */
export function applyPorts(views: SerialViews, updates: readonly SerialUpdate[]): SerialViews {
  const next = new Map(views);
  for (const update of updates) next.set(portKey(update), applySerial(next.get(portKey(update)) ?? EMPTY_SERIAL, update));
  return next;
}

/** Applies one port's update. A `from` other than `view.end`, or `replace`, drops what
 * the page shows and keeps `text`. The page then holds at most {@link SERIAL_HOLD} bytes, and
 * `trimmed` is set when that cut, or the frame, left earlier bytes out. */
export function applySerial(view: SerialView, update: Omit<SerialUpdate, "ref" | "port">): SerialView {
  const added = utf8Length(update.text);
  const replace = update.replace === true || update.from !== view.end;
  let text = replace ? update.text : view.text + update.text;
  let trimmed = replace ? update.trimmed === true : view.trimmed;
  if (utf8Length(text) > SERIAL_HOLD) {
    text = takeTail(text, SERIAL_HOLD);
    trimmed = true;
  }
  return { text, end: update.from + added, trimmed };
}

/** The strip's text. The trim note sits on its own line where earlier bytes were dropped. */
export function serialShown(view: SerialView): string {
  if (view.text === "") return "";
  return view.trimmed ? `${SERIAL_TRIMMED}\n${view.text}` : view.text;
}

/** The `serial` a late listener should see: the bytes this page still holds of each port, as one
 * replace each. Absent when it holds none. */
export function serialReplay(views: SerialViews): SerialUpdate[] | undefined {
  const updates = [...views]
    .filter(([, view]) => view.text !== "")
    .map(([key, view]) => {
      const [ref = "", port = ""] = key.split(" ");
      const from = view.end - utf8Length(view.text);
      return { ref, port, from, text: view.text, replace: true, ...(view.trimmed ? { trimmed: true } : {}) };
    });
  return updates.length === 0 ? undefined : updates;
}

function utf8Length(text: string): number {
  return new TextEncoder().encode(text).length;
}

/** The end of `text`, at most `max` UTF-8 bytes, on a character boundary. */
function takeTail(text: string, max: number): string {
  const bytes = new TextEncoder().encode(text);
  if (bytes.length <= max) return text;
  let start = bytes.length - max;
  while (start < bytes.length) {
    const byte = bytes[start];
    if (byte === undefined || (byte & 0xc0) !== 0x80) break;
    start += 1;
  }
  return new TextDecoder().decode(bytes.subarray(start));
}
