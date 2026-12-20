import { PartSearch } from "../components/part-search";
import type { Listed } from "../data";
import type { WireKind } from "../records";
import { Section, Table } from "./layout";

export function PartsPage({ parts, wires }: { parts: readonly Listed[]; wires: readonly WireKind[] }) {
  return (
    <>
      <h1 className="font-semibold text-3xl tracking-tight md:text-4xl">Parts</h1>
      <p className="mt-3 max-w-2xl text-muted-foreground text-lg">
        Real parts with their pins, ratings and 3D models.
      </p>
      <div className="mt-10">
        <PartSearch parts={parts} />
      </div>
      <Wires wires={wires} />
    </>
  );
}

/** The wire card: what each kind of scene wire adds to a net's load in the edge check, and what
 * that rests on. */
function Wires({ wires }: { wires: readonly WireKind[] }) {
  if (wires.length === 0) return null;
  return (
    <Section id="wires" title="Wires">
      <p className="max-w-2xl text-muted-foreground text-sm">
        A scene's wires are not parts. Each kind adds a wiring allowance to the load of the net it joins, which only the
        edge check counts, never the circuit's solve. A breadboard's card gives what each strip adds.
      </p>
      <p className="mt-2 max-w-2xl text-muted-foreground text-sm">
        The edge check holds an I2C line's rise, from 30% to 70% of the supply, to the most the I2C-bus specification
        allows for its speed, which is 1000 ns in Standard-mode up to 100 kHz, 300 ns in Fast-mode up to 400 kHz, and
        120 ns in Fast-mode Plus up to 1 MHz (NXP UM10204, Rev. 7.0, Table 11). It holds any other clocked line's edge, to 70% of
        the supply, to a quarter of the shortest time between its clock's edges. A line that passes but would fail with
        twice its wiring reads near.
      </p>
      <div className="mt-4">
        <Table
          head={["Kind", "Adds", "Basis"]}
          rows={wires.map((wire) => [
            <span className="font-mono" key="kind">
              {wire.kind}
            </span>,
            <span key="adds">{wire.allowance}</span>,
            <span className="text-muted-foreground" key="basis">
              {wire.basis}
            </span>,
          ])}
        />
      </div>
    </Section>
  );
}
