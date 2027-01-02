// Generated from the viewer messages in packages/session. Edit those, then run scripts/bless.sh.
import type { Vec3, View } from "./view";
export type * from "./view";

/** An axis-aligned box. */
export interface Bounds {
  readonly max: Vec3;
  readonly min: Vec3;
}

/** The scene as a viewer draws it. */
export interface Built {
  /** In the viewer's world, one box per top-level instance that draws anything, then one per
   * wire, for the camera, the lights and the floor. */
  readonly boxes: readonly Bounds[];
  /** Each milky body with an LED behind it. */
  readonly diffuse?: readonly BuiltDiffuse[];
  /** One line per instance or wire that could not be drawn as the scene says, each starting with
   * its ref. The rest of the scene still draws. */
  readonly errors?: readonly string[];
  /** Each instance at every depth, each before its own children, in the order the scene and each
   * part list them. */
  readonly instances: readonly BuiltInstance[];
  /** Each node that slides with a param, such as a slide switch's knob. */
  readonly sliders: readonly BuiltSlider[];
  /** Each node that slides while a switch is closed, such as a button's plunger. */
  readonly slides: readonly BuiltSlide[];
  /** Each node a param or a servo's horn turns, in the order a frame turns them, so two turns of
   * one node compose. */
  readonly turns: readonly BuiltTurn[];
  /** What the viewer drew another way than the part data asks, such as a resistance no colour
   * code shows, one line each. */
  readonly warnings?: readonly string[];
  /** Each jumper the viewer draws. */
  readonly wires: readonly BuiltWire[];
}

/** A colour on every mesh under a node, as CSS text such as `#d12b2b`. */
export interface BuiltColour {
  readonly colour: string;
  readonly node: string;
}

/** A milky body that shows the light of the LEDs behind it. Positions are in mm in the frame of
 * its instance's group. */
export interface BuiltDiffuse {
  /** The index in `instances` of the instance whose body holds the node. */
  readonly instance: number;
  readonly lamps: readonly BuiltLamp[];
  readonly node: string;
  /** The share of an LED's colour the body shows where its light lands, so that every LED at one
   * colour gives the body that colour where it is brightest. */
  readonly share: number;
}

/** A node that glows, and what lights it. */
export interface BuiltGlow {
  readonly by: GlowDrive;
  readonly node: string;
}

/** One instance, as its group, which holds its model's body and its children's groups. */
export interface BuiltInstance {
  /** Colours set on nodes, such as a choice's tint or a resistor's bands, in order. */
  readonly colours?: readonly BuiltColour[];
  /** Why its model draws as the GLB has it, with nothing below applied. */
  readonly error?: string;
  /** Each node that glows with an LED's light. */
  readonly glows?: readonly BuiltGlow[];
  /** Printed label on a remote key, for the viewer's key list. */
  readonly label?: string;
  /** The nodes each lead's hover names. */
  readonly leads?: readonly BuiltLead[];
  /** The group's transform in the frame of what it hangs under, a 4x4 matrix in column order, as
   * three's `Matrix4.elements`. */
  readonly matrix: readonly number[];
  /** What its group hangs under. Absent at the top of the scene. */
  readonly on?: Hang;
  /** A key of the scene message's `parts`, whose `model` the body draws. */
  readonly part: string;
  /** Its path of role names from the scene, joined by dots, such as `nano.r_tx`. Its ref is `@`
   * and this. */
  readonly path: string;
  /** The part has a press control. */
  readonly pressable: boolean;
  /** A printed part checked by its mesh, such as a case, which draws see-through. */
  readonly printed?: boolean;
  /** Each node that shows a screen's glass. */
  readonly screens?: readonly BuiltScreen[];
  /** Why the part is not simulated, for hover. */
  readonly why?: string;
}

/** One LED behind a milky body. */
export interface BuiltLamp {
  /** The middle of where its light lands on the body. */
  readonly at: Vec3;
  /** The index in `instances` of the LED, and its node that glows. */
  readonly instance: number;
  readonly node: string;
  /** How far from there its light has fallen to 61 percent, in mm: the part's `spread`, and more
   * the further the LED sits from the body. */
  readonly reach: number;
  /** The unit direction its light takes to there. */
  readonly way: Vec3;
}

/** The ref a lead's nodes show on hover. */
export interface BuiltLead {
  /** Where a lead that shares its node with others is, in mm in its part's frame, so hover finds
   * it in the one mesh they are drawn as. Such a lead names no node here. */
  readonly at?: readonly number[];
  readonly nodes: readonly string[];
  readonly ref: Ref;
  /** Why its net is not simulated. */
  readonly why?: string;
}

/** A node that shows the glass of the screen on its `channels.screens` channel. */
export interface BuiltScreen {
  readonly channel: number;
  readonly node: string;
  /** The touch controller a finger on the glass presses. */
  readonly touch?: Ref;
}

/** A node that moves by `delta` from where the model draws it while its switch is closed. */
export interface BuiltSlide {
  /** Its switch, per `channels.switches`. */
  readonly channel: number;
  /** In the frame of the node's parent. */
  readonly delta: Vec3;
  /** The index in `instances` of the instance whose body holds the node. */
  readonly instance: number;
  readonly node: string;
}

/** A node that slides with a param, between two ends. */
export interface BuiltSlider {
  /** The param's index in a frame's `params`, or -1 when none runs it. */
  readonly channel: number;
  /** From the node's place at `min` to its place at `max`, in the frame of its parent. The model
   * draws it halfway. */
  readonly delta: Vec3;
  /** The index in `instances` of the instance whose body holds the node. */
  readonly instance: number;
  readonly max: number;
  readonly min: number;
  readonly node: string;
  /** The value that poses the node when no frame says more, the instance's own. */
  readonly value: number;
}

/** A node that turns with a param or a servo's horn. */
export interface BuiltTurn {
  /** The turn axis in the frame of the node's parent, a unit vector. */
  readonly axis: Vec3;
  /** The param's index in a frame's `params`, or the servo's in `horn_deg`. -1 when neither runs
   * it. */
  readonly channel: number;
  /** Radians the node turns for one step of its param, when a drag turns it a step at a time, as
   * a knob's ring. The param is the scene message's `params` at `sets`, else at `channel`. */
  readonly dial?: number;
  /** The value comes from a frame's `horn_deg`, in degrees, rather than its `params`. */
  readonly horn: boolean;
  /** The index in `instances` of the instance whose body holds the node, the owner or one of its
   * children. */
  readonly instance: number;
  readonly node: string;
  /** The index in `instances` of the instance whose part has the joint. */
  readonly owner: number;
  /** The turn in radians from where the model draws the node is `per` times the value plus
   * `zero`. */
  readonly per: number;
  /** The index in `params` of the param a drag sets, on a turn that follows something else, as
   * an encoder's shaft follows its angle in `horn_deg`. */
  readonly sets?: number;
  /** The node goes back to the middle of its param's range when a hand lets go. */
  readonly spring?: boolean;
  /** The value that poses the node when no frame says more, the instance's own, or 90 for a
   * horn. */
  readonly value: number;
  readonly zero: number;
}

/** A jumper, its route in the viewer's world. */
export interface BuiltWire {
  /** The scene's names for its two ends, such as `bb.a12`, in the order of `ends`. */
  readonly between: readonly string[];
  /** CSS text, the wire's own or the next of the palette. */
  readonly colour: string;
  /** Each lead's tip the wire plugs onto. */
  readonly ends: readonly WireEnd[];
  /** The tube's points, from the housing at one end to the housing at the other. */
  readonly points: readonly Vec3[];
}

/** The refs each frame array follows, in order. */
export interface Channels {
  /** Each servo, by its reading `"of": "angle"`. A frame's `horn_deg` follows this. */
  readonly horns: readonly Ref[];
  readonly leds: readonly Ref[];
  readonly pins: readonly Ref[];
  /** Each addressable LED part, by its reading `"of": "rgb"`. */
  readonly pixels: readonly Ref[];
  /** Each screen part, by its reading `"of": "screen"`. Absent when the scene has none. */
  readonly screens?: readonly Ref[];
  readonly switches: readonly Ref[];
  /** Per `screens`, the touch controller a finger on that glass presses, as `orbe press <ref>
   * <x> <y>` names it, else null. A screen's controller is the one touch controller in the
   * nearest part that holds the screen and any touch controller, or in the scene when no part
   * does. A point is a pixel of the glass, from 0 at the left and top. Absent when no screen has
   * one. */
  readonly touch?: readonly (Ref | null)[];
}

/** The session ended, with why, such as ``It was closed with `orbe close`.`` Nothing follows. */
export interface ClosedMessage {
  readonly reason: string;
  readonly type: "closed";
}

/** A command the viewer sends. The session reads it through the CLI's own table, as `orbe press
 * @btn1` would be. */
export type Command =
  | { readonly cmd: "press"; readonly ref: Ref }
  /** A finger at a point on a touch controller, such as `@tp`, in its own coordinates, as `orbe
   * press @tp 180 90`. A press while the finger is down moves it there. `release` lifts it. */
  | { readonly cmd: "press"; readonly ref: Ref; readonly x: number; readonly y: number }
  | { readonly cmd: "release"; readonly ref: Ref }
  | { readonly cmd: "play" }
  | { readonly cmd: "pause" }
  | { readonly cmd: "set"; readonly quantity: WorldName; readonly value: WorldValue }
  /** A part's live param, such as `@pot1.position`, as `orbe set @pot1.position 0.8`. */
  | { readonly cmd: "set"; readonly drag?: number; readonly ref: Ref; readonly rest?: number; readonly value: ParamValue }
  /** The hand let go of what it dragged, and the circuit has the drag's last value. It changes
   * nothing. */
  | { readonly cmd: "let_go" }
  /** Shows this viewer the current in each wire from now on, or stops. The reply to `on` carries
   * `currents`, and frames carry it while any viewer shows it. Each `scene` starts with it off.
   * It changes no result. */
  | { readonly cmd: "currents"; readonly on: boolean }
  /** Reads one part or pin now, as `orbe get @ldr` does. The reply's `data` is what `orbe get
   * --json` prints. */
  | { readonly cmd: "get"; readonly ref: Ref }
  /** The session's parts, serial and diagnostics now, as `orbe get --json` prints them. */
  | { readonly cmd: "snapshot" };

/** A command as the viewer sends it on a session's WebSocket. `id` is the viewer's own and comes
 * back on its reply. */
export type CommandMessage = Command & {
  readonly id: number;
};

/** One link of the scene that carries current. */
export interface CurrentLink {
  /** Pin refs. A leg and a pin end at the part itself, such as `@led1`. */
  readonly ends: readonly Ref[];
  readonly kind: LinkKind;
  /** Where a strip, a leg or a pin runs, from its first end to its second, in the viewer's
   * world. A line inside a part joins its legs, and is not the path the current takes there.
   * Absent for a wire, and for what is not drawn. */
  readonly points?: readonly Vec3[];
  /** It is one of several ways to one place, such as round a loop of its net, so how much of the
   * current takes it is not known. */
  readonly splits?: boolean;
  /** The one of `built.wires` that draws it. Absent for what is no wire, and for a wire that is
   * not drawn. */
  readonly wire?: number;
}

/** Each wire, strip and leg some part's current can take, and what it carries now. */
export interface CurrentLinks {
  readonly links: readonly CurrentLink[];
  readonly now: CurrentsNow;
}

/** What each of [`CurrentLinks`]'s links carries, in amperes, positive from its first end to its
 * second. Null where that is not known, as `splits` says, or because the link is on a bus whose
 * bytes the session passes on whole. */
export interface CurrentsNow {
  readonly mean: readonly (number | null)[];
  /** The simulated time the means cover, since the frame before. 0 on the first, which gives the
   * present current. */
  readonly over_ps: number;
  /** The root of the mean square. It is the size of `mean` for a steady current, and above it
   * for one that switches or turns round. */
  readonly rms: readonly (number | null)[];
}

/** The circuit at `t_ps`, indexed by the scene's `channels`. */
export interface FrameMessage {
  /** What each link carries, while a viewer shows it. Absent until the circuit moves on from the
   * frame before, and in the middle of a `play` tick. */
  readonly currents?: CurrentsNow;
  /** How many diagnostics the session has, warnings and the fault. */
  readonly diagnostics: number;
  /** The diagnostic that faulted the session, as `orbe get` prints it, such as
   * `error[solver.convergence] Newton did not converge ...`, then the `hint:` line a refused
   * command prints. Absent unless `state` is `faulted`. */
  readonly fault?: string;
  /** The shaft angle in degrees, per `channels.horns`. Absent when the scene has no servo. */
  readonly horn_deg?: readonly number[];
  /** Mean current in amperes since the previous frame, per `channels.leds`. The frame after a
   * page joins carries the present current. A frame sent in the middle of a `play` tick repeats
   * the one before, and the tick's own frame gives the mean over the whole tick. */
  readonly led_a: readonly number[];
  /** Network lines new since the previous frame, at most 256, or the bounded log a join shows.
   * Absent when none arrived and this frame is not a join's view of lines the session already
   * has. */
  readonly network?: NetworkText;
  /** Each value per the scene's `params`: the value from `t_ps` on, or from where the param's
   * last `set` lands when that is later. Absent when the scene has none. */
  readonly params?: readonly number[];
  /** 0 for low, 1 for high, per `channels.pins`. */
  readonly pins: readonly (0 | 1)[];
  /** Red, green and blue from 0 to 255, per `channels.pixels`: the colour that part's first LED
   * last latched, black before its first latch. */
  readonly pixel_rgb: readonly (readonly number[])[];
  /** On a frame from a `play` tick: simulated time over wall time in that tick, as the session
   * achieved it. Under 1 when the engine runs slower than real time. */
  readonly ratio?: number;
  /** How much of its full light each screen's glass gives, per `channels.screens`, from 0, dark,
   * to 1, full. A panel lit from behind gives its backlight's PWM duty, the share of each period
   * its backlight pin is high, so a page dims the glass by it. Every other screen gives 1,
   * because its glass already shows its light. Absent when the scene has no screen. */
  readonly screen_light?: readonly number[];
  /** Per `channels.screens`, whether that screen's picture will likely look wrong on the real
   * part, because it came with a setting its glass needs missing or different, as
   * `chip.glass_settings` tells once a start. It holds until the settings are right or the
   * screen goes dark. Absent when no screen's will. */
  readonly screen_wrong?: readonly boolean[];
  /** Per `channels.screens`, the glass of each screen that shows something new since the
   * previous frame, else null. Absent when no screen changed. The first frame a page gets
   * carries every screen. */
  readonly screens?: readonly (ScreenImage | null)[];
  readonly seq: number;
  /** What each serial port sent since the previous frame, at most 4096 bytes a port, or the
   * bounded logs a join shows. A port that sent nothing new is left out. Absent when none sent. */
  readonly serial?: readonly SerialText[];
  readonly state: FrameState;
  /** 1 for closed, 0 for open, per `channels.switches`. */
  readonly switches: readonly (0 | 1)[];
  readonly t_ps: number;
  readonly type: "frame";
  /** The newest warning nothing accepted. Absent while there is none. */
  readonly warning?: OpenWarning;
  /** Each value per the scene's `world`: the value from `t_ps` on, or from where the quantity's
   * last `set` lands when that is later, so a `set` shows while paused. Absent when the scene
   * declares none. */
  readonly world?: readonly number[];
}

/** A frame's `state`: the session's, or `stepping` for a frame read while a `step` runs, which
 * no reply says. A frame needs an open scene, so it is never `closed`. */
export type FrameState = "paused" | "playing" | "stopped" | "faulted" | "stepping";

/** Everything a session's WebSocket sends. */
export type FromSession = ToViewer | ReplyMessage;

/** What lights a glow, an LED's current on its `channels.leds` channel, with `full` the current
 * that is intensity 1, or an addressable LED's colour on its `channels.pixels` channel. */
export type GlowDrive =
  | { readonly channel: number; readonly full: number; readonly kind: "current" }
  | { readonly channel: number; readonly kind: "pixel" };

/** Where an instance's group hangs. */
export interface Hang {
  /** The index in `instances` of the instance it hangs under. */
  readonly instance: number;
  /** A node of that instance's body, the node of the joint it sits on. Absent when it hangs on
   * the group itself. */
  readonly node?: string;
}

/** What a link is made of. */
export type LinkKind =
  /** A jumper wire. */
  | "wire"
  /** The metal inside a breadboard, between two used holes of one strip. */
  | "strip"
  /** A part's leg in a hole. */
  | "leg"
  /** Where a wire meets a part's own pin, from the pin into the part. */
  | "pin";

/** A part's live param, as a page shows it: a slider or toggle, and the joint the param poses. */
export interface LiveParam {
  /** The value stays above this, the param's `min_exclusive`. */
  readonly above?: number;
  /** The value stays below this, the param's `max_exclusive`. */
  readonly below?: number;
  /** True for a boolean param (`0` or `1` in frames; `set` takes `true` or `false`). Absent when
   * false. */
  readonly bool?: boolean;
  /** The value stays at or below this, the param's `max`. */
  readonly max?: number;
  /** The value stays at or above this, the param's `min`. */
  readonly min?: number;
  /** The param, such as `@pot1.position`, as `orbe set` names it. */
  readonly ref: Ref;
  /** The value the scene gives it at t = 0 (`0` or `1` for a bool param). */
  readonly start: number;
  /** The param's `step`: from one count to the next with unit `1`, else how far a slider moves. */
  readonly step?: number;
  /** The unit of the bounds, `step`, `start` and a frame's values, as the part file writes it,
   * such as `1` or `m`. Empty for a bool param. */
  readonly unit: string;
}

/** One thing the network did. */
export interface NetworkLine {
  /** When the network did it, in picoseconds since t = 0. */
  readonly t_ps: number;
  /** The line as `step` lists it, such as `dhcp board 192.168.4.2`. At most 1024 UTF-8 bytes: a
   * longer line is cut there and ends in `…`. */
  readonly text: string;
}

/** Network lines since the previous frame, at most 256: what the scene's network did, each as
 * the line `step` lists and `network contains` searches, such as `mqtt broker pub cmd/relay on`. */
export interface NetworkText {
  /** Index of the first of `lines` in the session's network lines, which count from 0 at `open`. */
  readonly from: number;
  /** The lines to append, or, when `replace` is true, the lines to show instead. At most 256.
   * More new lines than that are these now and the rest on later frames. */
  readonly lines: readonly NetworkLine[];
  /** True when `lines` is not an append onto the lines already sent before `from`. A new scene
   * opened, or this is the bounded log a viewer that just joined should show. */
  readonly replace?: boolean;
  /** True when `lines` leaves out earlier lines the session still has: a joined view of a log
   * longer than 256 lines. Absent when nothing before `lines` was left out. */
  readonly trimmed?: boolean;
}

/** The newest warning nothing accepted, and how many there are. */
export interface OpenWarning {
  /** How many warnings nothing accepted the session has, this one too. */
  readonly count: number;
  /** What it says, with no code, such as `led1.i averages 54 mA ...`. */
  readonly message: string;
  /** The part or pin it names first, such as `@led1.i`. Absent when it names none. */
  readonly ref?: Ref;
}

/** The value a viewer sends in `set` for a part's live param: a number in the param's unit, a
 * boolean for a `bool` param, or the text a person typed for the session to parse as `orbe set`
 * does. */
export type ParamValue = number | boolean | string;

/** `@` and a dotted scene name, such as `@btn1` or `@nano.D13`. */
export type Ref = `@${string}`;

/** A command's reply: the envelope `orbe <command> --json` prints. `data` is what the command
 * returned, and is absent for a command with nothing to return. */
export type Reply = {
  readonly data?: unknown;
  readonly session: string;
  readonly state: State;
  /** The session's time, in ms. */
  readonly t_ms: number;
} & ({ readonly ok: true } | { readonly error: ReplyError; readonly ok: false });

/** A refused command's error, as the CLI prints it: `error[<code>]: <message>`, then the hint. */
export interface ReplyError {
  readonly code: string;
  /** Empty when there is none. */
  readonly hint: string;
  readonly message: string;
}

/** The reply to the viewer's command `id`. Only the viewer that sent the command gets it. `id`
 * is null when the command was not JSON with a number `id`. */
export interface ReplyMessage {
  /** On the reply to `currents` with `on`: every link and its present current, so a page can
   * draw them before the next frame. Absent on a session that ended before anyone asked, whose
   * currents are not known. */
  readonly currents?: CurrentLinks;
  readonly id: number | null;
  readonly reply: Reply;
  readonly type: "reply";
}

/** How a page's thumb walks a quantity's range. */
export type Scale =
  /** Even steps of `step` from `min` to `max`. */
  | { readonly kind: "linear"; readonly step: number }
  /** Round values: 0, then 1, 2, 3 and 5 times each power of ten, up to `max`. */
  | { readonly kind: "log" };

/** The scene a session opened, sent once per `open`, with the refs each frame array follows. */
export type SceneMessage = View & {
  /** The scene as the viewer draws it, built from the view below and the parts' models. */
  readonly built: Built;
  readonly channels: Channels;
  /** Each live param of the scene's parts, such as a potentiometer's position, which each
   * frame's `params` follows. A page shows a slider for each and poses any joint `by` it. Absent
   * when the scene has none. */
  readonly params?: readonly LiveParam[];
  /** The project's name, the folder that holds the scene file. Absent for a scene with no
   * folder, such as a Block a page runs itself. */
  readonly project?: string;
  /** The command that opens this scene again from its project's folder, such as `orbe open
   * --headed`. Absent for a scene no `orbe` opened. */
  readonly reopen?: string;
  readonly session: string;
  readonly type: "scene";
  /** Each world quantity the scene declares, in table order, which each frame's `world` follows.
   * Absent when the scene declares none. */
  readonly world?: readonly WorldQuantity[];
};

/** What a screen's glass shows: `width` by `height` pixels, rows top to bottom and each row left
 * to right, red, green, blue and alpha a byte each, in base64, and whether any pixel reads lit
 * under the engine's display rule. */
export interface ScreenImage {
  readonly height: number;
  readonly lit: boolean;
  readonly rgba: string;
  readonly width: number;
}

/** Text one serial port sent since the previous frame, at most 4096 UTF-8 bytes. The session
 * keeps one tail for each port, decoded as UTF-8 the way `serial contains` searches it. */
export interface SerialText {
  /** UTF-8 byte index in the port's text where `text` starts. */
  readonly from: number;
  /** The port on its chip, such as `USART0`. */
  readonly port: string;
  /** The scene's part that sent it, such as `left`. */
  readonly ref: string;
  /** True when `text` is not an append onto the bytes already sent at `from`. The session's text
   * was shortened or replaced, including after `open`, or this is the bounded log a viewer that
   * just joined should show. */
  readonly replace?: boolean;
  /** The bytes to append, or, when `replace` is true, the text to show instead. At most 4096
   * bytes. A continuation longer than that is this many bytes now and the rest on later frames. */
  readonly text: string;
  /** True when `text` leaves out earlier bytes. The session trimmed them before this frame,
   * including bytes a viewer never received. A page says "earlier output trimmed" at that cut.
   * Absent when nothing before `text` was left out. */
  readonly trimmed?: boolean;
}

/** The session's state in a reply. `closed` is a session with no scene open. */
export type State =
  | "paused" | "faulted"
  /** No session is open. */
  | "closed"
  /** Time runs at real speed, since a `play`. */
  | "playing"
  /** The session reached its 2-hour stop. */
  | "stopped";

/** Lines of the verdict of one kind. */
export interface TestedList {
  readonly lines: readonly string[];
  readonly title: string;
}

/** What the last `orbe test` run says of the project the page shows. Sent after each `scene`,
 * and again when it changes: a test begins or ends, or a file it rests on is no longer the same.
 * Only the process `orbe open` starts sends one, so a Block a page runs itself has none. */
export interface TestedMessage {
  /** When the run ended, in seconds since 1970. */
  readonly at_s?: number;
  /** The state in a few words, such as `3 tests passed`, `1 of 3 tests failed` or `led1 not
   * checked`. */
  readonly label: string;
  /** What else the verdict lists, such as its problems. */
  readonly lists?: readonly TestedList[];
  /** Each part no `expect` read, by its path, such as `led1` or `ring (10 of its 16 outputs)`. */
  readonly never_checked?: readonly string[];
  /** What brings a result that holds. */
  readonly next?: string;
  readonly state: TestedState;
  /** Each test, the ones that did not pass first and the ones left out last. */
  readonly tests?: readonly TestedTest[];
  readonly type: "tested";
  /** Why there is no result that holds, or why it is less than sure. */
  readonly why?: string;
}

/** How a test ended. */
export type TestedOutcome =
  | "passed"
  /** A line failed, or the test could not run. */
  | "failed"
  /** Every line passed, and the build has a problem nothing accepts or expects. */
  | "problem"
  /** It came to something orbe cannot run. */
  | "stopped"
  /** The last run left it out. */
  | "not_run";

/** How a page shows the word. */
export type TestedState =
  /** Every test ran and passed on the files as they are now, and there is nothing to know. */
  | "tested"
  /** A test failed, or the build has a problem. */
  | "failed"
  /** Neither, for the reason the label gives. */
  | "unsure"
  /** The scene is outside a project, where `orbe test` keeps no result. */
  | "no_project";

/** How one test ended in the last run. */
export interface TestedTest {
  /** The comment it starts with. */
  readonly about?: string;
  /** Its path from the project's folder, such as `tests/button.test`. */
  readonly file: string;
  readonly outcome: TestedOutcome;
  /** Where and why it did not pass. */
  readonly why?: string;
}

/** Everything a viewer gets from its session's source. */
export type ToViewer = SceneMessage | FrameMessage | TestedMessage | ClosedMessage;

/** A lead's tip and the unit direction the lead points, out of its part. */
export interface WireEnd {
  readonly at: Vec3;
  readonly axis: Vec3;
}

/** A world quantity's name: `temperature`, `humidity`, `light` or `pressure`. */
export type WorldName = "temperature" | "humidity" | "light" | "pressure";

/** A world quantity the scene declares, as a page shows it. */
export interface WorldQuantity {
  readonly max: number;
  readonly min: number;
  readonly name: WorldName;
  readonly scale: Scale;
  /** The value the scene gives it at t = 0. */
  readonly start: number;
  /** The unit of `min`, `max`, `start` and a frame's values, as the CLI writes it, such as `lx`. */
  readonly unit: string;
}

/** The value a viewer sends in `set` for a world quantity: a number in the quantity's unit, or
 * the text a person typed for the session to parse as `orbe set` does. */
export type WorldValue = number | string;
