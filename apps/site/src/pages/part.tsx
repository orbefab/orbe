import type { ReactNode } from "react";
import { PartModel } from "../components/part-model";
import { glanceLine, type PartUse } from "../circuit";
import type { Linked } from "../data";
import { quantity, ratingName, si } from "../format";
import { at } from "../paths";
import {
  dependencyId,
  type InnerNotes,
  isEstimate,
  type Item,
  type PartCard,
  type PartRecord,
  type PartText,
  type PartValue,
  type Pin,
  type Rating,
  type Source,
} from "../records";
import { Files, LicenseBox } from "./files";
import { CliComing, Install, Section, Table } from "./layout";

export interface PartView {
  readonly item: Item<PartRecord>;
  readonly links: Readonly<Record<string, Linked>>;
  readonly use: PartUse;
  readonly where: string;
  /** The value the 3D view is drawn at, when the part file names one the view shows. */
  readonly shown?: string;
  /** Its params and ratings in the words `orbe part` prints. */
  readonly described: PartText;
  /** Its model values and the notes of each part inside it. */
  readonly card: PartCard;
}

/** Text with each `quoted` run set as code. */
function Coded({ text }: { text: string }) {
  return text.split("`").map((run, index) =>
    index % 2 === 1 ? (
      <code className="font-mono" key={index}>
        {run}
      </code>
    ) : (
      run
    ),
  );
}

/** The mark after a value the sheet does not give. */
function Estimate() {
  return (
    <>
      {" "}
      <abbr className="font-mono text-muted-foreground text-xs" data-testid="estimate" title="estimate: the sheet does not give this value">
        est.
      </abbr>
    </>
  );
}

/** Where one value comes from, in words. */
function SourceText({ source, docs }: { source: Source | undefined; docs: PartRecord["docs"] }) {
  if (source === undefined) return <span className="text-muted-foreground">No source given</span>;
  if (source === "user") return <span>Set by the scene</span>;
  if ("datasheet" in source) {
    const { doc, at: where, basis } = source.datasheet;
    const url = docs?.find((entry) => entry.name === doc)?.url;
    return (
      <span>
        {url === undefined ? (
          doc
        ) : (
          <a className="underline hover:text-brand" href={url} rel="noopener" target="_blank">
            {doc}
          </a>
        )}
        <span className="ml-2 font-mono text-muted-foreground text-xs">{basis.replaceAll("_", " ")}</span>
        <span className="mt-1 block text-muted-foreground">{where}</span>
      </span>
    );
  }
  const [label, note] = "estimate" in source ? ["Estimate", source.estimate.note] : ["Closed form", source.closed_form.note];
  return (
    <span>
      <span className="font-mono text-muted-foreground text-xs">{label}</span>
      <span className="mt-1 block text-muted-foreground">{note}</span>
    </span>
  );
}

function ValueCell({ value }: { value: PartValue }) {
  return (
    <span className="whitespace-nowrap font-mono">
      {quantity(value.value, value.unit)}
      {isEstimate(value.source) ? <Estimate /> : null}
    </span>
  );
}

/** Each model value outside the ratings, the card's face. */
function Values({ values }: { values: readonly PartValue[] }) {
  const shown = values.filter((value) => value.rated === undefined);
  if (shown.length === 0) return null;
  return (
    <Section title="Values">
      <Table
        head={["Name", "Value"]}
        rows={shown.map((value) => [
          <span className="font-mono" key="path">
            {value.path}
          </span>,
          <ValueCell key="value" value={value} />,
        ])}
      />
    </Section>
  );
}

/** Each value's source, ratings included, closed until opened. A part whose ratings come from
 * the parts inside it lists those ratings by name. */
function Sources({ record, values }: { record: PartRecord; values: readonly PartValue[] }) {
  const listed: PartValue[] = [...values];
  if (!values.some((value) => value.rated)) {
    for (const rating of record.ratings) {
      if (rating.value === null) continue;
      listed.push({ path: `ratings.${rating.name}`, value: rating.value, unit: rating.unit ?? "1", source: rating.source, rated: true });
    }
  }
  if (listed.length === 0) return null;
  const estimates = listed.filter((value) => isEstimate(value.source)).length;
  return (
    <Section title="Sources">
      <details data-testid="sources">
        <summary className="cursor-pointer">
          Where each of {listed.length} values comes from{estimates === 0 ? "" : `, ${estimates} of them estimates`}
        </summary>
        <div className="mt-4">
          <Table
            head={["Name", "Value", "Source"]}
            rows={listed.map((value) => [
              <span className="font-mono" key="path">
                {value.path}
              </span>,
              <ValueCell key="value" value={value} />,
              <SourceText docs={record.docs} key="source" source={value.source} />,
            ])}
          />
        </div>
      </details>
    </Section>
  );
}

/** The title of each note of each part inside this one, closed until opened. */
function InnerNoteList({ inner }: { inner: readonly InnerNotes[] }) {
  const count = inner.reduce((sum, child) => sum + child.notes.length, 0);
  return (
    <details data-testid="inner-notes">
      <summary className="cursor-pointer font-medium">
        {count} {count === 1 ? "note" : "notes"} on the parts inside
      </summary>
      <ul className="mt-3 grid gap-3">
        {inner.map((child) => (
          <li key={child.id}>
            <a className="underline hover:text-brand" href={at.part(child.id)}>
              {child.title}
            </a>
            <ul className="mt-1 grid gap-1 text-muted-foreground">
              {child.notes.map((what) => (
                <li key={what}>{what}</li>
              ))}
            </ul>
          </li>
        ))}
      </ul>
    </details>
  );
}

function pinNames(pins: readonly Pin[]): string {
  if (pins.length > 8) return `${pins.length} pins`;
  return pins.map((pin) => pin.name).join(", ");
}

/** The datasheet link a rating cites, when its doc has a URL. */
function sourceUrl(rating: Rating, docs: PartRecord["docs"]): string | undefined {
  const source = rating.source;
  if (source === undefined || source === "user" || !("datasheet" in source)) return undefined;
  return docs?.find((doc) => doc.name === source.datasheet.doc && doc.url !== undefined)?.url;
}

function datasheetDocs(record: PartRecord): Set<string> {
  const names = new Set<string>();
  for (const rating of record.ratings) {
    const source = rating.source;
    if (source === undefined || source === "user" || !("datasheet" in source)) continue;
    const name = source.datasheet.doc;
    if (record.docs?.some((doc) => doc.name === name && doc.url !== undefined)) names.add(name);
  }
  return names;
}

function Glance({ part }: { part: PartView }) {
  const { record } = part.item;
  const holes = new Set(record.holes?.strips.flat());
  const pins = record.pins.filter((pin) => !holes.has(pin.name));
  const place = glanceLine(part.use);
  if (pins.length === 0 && place === undefined) return null;
  return (
    <dl className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-4 gap-y-1.5 text-sm">
      {pins.length === 0 ? null : (
        <>
          <dt className="font-mono text-muted-foreground text-xs">pins</dt>
          <dd>{pinNames(pins)}</dd>
        </>
      )}
      {place === undefined ? null : (
        <>
          <dt className="font-mono text-muted-foreground text-xs">{place.label}</dt>
          <dd>
            {place.href === undefined ? (
              place.value
            ) : (
              <a className="underline hover:text-brand" href={place.href}>
                {place.value}
              </a>
            )}
          </dd>
        </>
      )}
    </dl>
  );
}

function UsedIn({ part }: { part: PartView }) {
  const { use } = part;
  const blocks =
    use.blocks.length === 0 ? null : (
      <Section id="used" title="Used in Blocks">
        <ul className="grid gap-3 sm:grid-cols-2" data-testid="used-in">
          {use.blocks.map((block) => (
            <li key={block.id}>
              <a className="block h-full border border-border p-4 transition-colors hover:border-brand" href={block.href}>
                <span className="font-medium">{block.title}</span>
                {block.refs.map((ref) => (
                  <span className="mt-1 block text-muted-foreground text-sm" key={ref.ref}>
                    <span className="font-mono text-brand">{ref.ref}</span>
                    {ref.values.length === 0 ? null : `, ${ref.values.join(", ")}`}
                  </span>
                ))}
              </a>
            </li>
          ))}
        </ul>
      </Section>
    );
  const boards =
    use.boards.length > 0 ? (
      <Section id="boards" title="On boards">
        <ul className="grid gap-1" data-testid="on-boards">
          {use.boards.map((board) => (
            <li key={board.id}>
              On the{" "}
              <a className="underline hover:text-brand" href={board.href}>
                {board.title}
              </a>
            </li>
          ))}
        </ul>
      </Section>
    ) : null;
  const inParts =
    (use.parts?.length ?? 0) > 0 ? (
      <Section id="in-parts" title="Used in parts">
        <ul className="grid gap-1" data-testid="in-parts">
          {(use.parts ?? []).map((parent) => (
            <li key={parent.id}>
              In{" "}
              <a className="underline hover:text-brand" href={parent.href}>
                {parent.title}
              </a>
            </li>
          ))}
        </ul>
      </Section>
    ) : null;
  return (
    <>
      {blocks}
      {boards}
      {inParts}
    </>
  );
}

function Label({ children }: { children: ReactNode }) {
  return <h2 className="font-mono text-muted-foreground text-xs uppercase tracking-[0.16em]">{children}</h2>;
}

function Pins({ pins }: { pins: readonly Pin[] }) {
  if (pins.length === 0) return null;
  const reaches = pins.some((pin) => (pin.refs?.length ?? 0) > 0);
  if (reaches) {
    return (
      <Section title="Pins">
        <ul className="grid grid-cols-4 gap-x-6 gap-y-1 font-mono text-sm sm:grid-cols-8">
          {pins.map((pin) => (
            <li key={pin.name}>{pin.name}</li>
          ))}
        </ul>
      </Section>
    );
  }
  return (
    <Section title="Pins">
      <Table
        head={["Pin", "Leads"]}
        rows={pins.map((pin) => [
          <span className="font-mono" key="name">
            {pin.name}
          </span>,
          <span className="font-mono text-muted-foreground" key="at">
            {(pin.leads ?? []).join(", ")}
          </span>,
        ])}
      />
    </Section>
  );
}

export function PartPage({ part }: { part: PartView }) {
  const { item, links } = part;
  const { record } = item;
  const children = record.registryDependencies.map(dependencyId);
  const holes = new Set(record.holes?.strips.flat());
  const pins = record.pins.filter((pin) => !holes.has(pin.name));
  const showGlance = pins.length > 0 || glanceLine(part.use) !== undefined;
  const linkedDocs = datasheetDocs(record);
  const sourced = record.ratings.some((rating) => sourceUrl(rating, record.docs) !== undefined);
  const docs = record.docs?.filter((doc) => !linkedDocs.has(doc.name));
  return (
    <article className="min-w-0">
      <p className="font-mono text-muted-foreground text-xs">
        <a className="hover:text-foreground" href={at.parts}>
          parts
        </a>{" "}
        / {record.name}
      </p>
      <h1 className="mt-3 font-semibold text-3xl tracking-tight md:text-4xl">{record.title}</h1>
      {record.description === undefined ? null : <p className="mt-6 max-w-3xl text-lg">{record.description}</p>}
      {record.categories === undefined ? null : (
        <p className="mt-3 flex flex-wrap gap-2 font-mono text-xs">
          {record.categories.map((tag) => (
            <a className="border border-border px-2 py-0.5 hover:border-foreground" href={`${at.parts}?q=${encodeURIComponent(tag)}`} key={tag}>
              {tag}
            </a>
          ))}
        </p>
      )}

      <div className="mt-8 grid grid-cols-[minmax(0,1fr)] items-start gap-8 lg:grid-cols-[minmax(0,3fr)_minmax(0,2fr)]">
        <div className="min-w-0">
          <PartModel shown={part.shown} url={at.partView(record.name)} />
        </div>
        <div className="grid min-w-0 grid-cols-[minmax(0,1fr)] gap-8">
          <div>
            <Label>Install</Label>
            <div className="mt-3">
              {__ORBE_SITE_INSTALL__ ? <Install lines={[`orbe add ${record.name}`]} /> : <CliComing />}
            </div>
          </div>
          {showGlance ? (
            <div>
              <Label>At a glance</Label>
              <div className="mt-3">
                <Glance part={part} />
              </div>
            </div>
          ) : null}
        </div>
      </div>

      <UsedIn part={part} />

      <Pins pins={pins} />

      {record.holes === undefined ? null : (
        <Section title="Holes">
          <p className="text-muted-foreground text-sm">
            Holes in a strip are connected.
            {part.card.values.some((value) => value.path === "holes.wiring")
              ? " Each strip a net reaches adds holes.wiring to that net's load in the edge check, never in the circuit's solve."
              : null}
          </p>
        </Section>
      )}

      {record.params.length === 0 ? null : (
        <Section title="Settings">
          <Table
            head={["Setting", "Takes"]}
            rows={record.params.map((param, index) => [
              <span className="font-mono" key="name">
                {param.name}
              </span>,
              <span key="takes">
                <Coded text={part.described.params[index] ?? ""} />
                {param.choices?.map((choice) => (
                  <span className="mt-1 flex items-center gap-2 font-mono text-muted-foreground text-xs" key={choice.name}>
                    {choice.tint === undefined ? null : (
                      <span className="inline-block size-3 border border-border" style={{ background: choice.tint }} />
                    )}
                    {choice.name}
                    {choice.number === undefined ? null : `, ${choice.number}`}
                  </span>
                ))}
              </span>,
            ])}
          />
        </Section>
      )}

      <Values values={part.card.values} />

      {record.ratings.length === 0 ? null : (
        <Section title="Ratings">
          <Table
            head={sourced ? ["Rating", "Value", "Source"] : ["Rating", "Value"]}
            rows={record.ratings.map((rating, index) => {
              const url = sourceUrl(rating, record.docs);
              const cells = [
                <span key="name">{ratingName(rating.name)}</span>,
                <span key="value">
                  <span className="whitespace-nowrap font-mono">
                    {rating.value === null ? "unrated" : si(rating.value, rating.unit)}
                    {isEstimate(rating.source) ? <Estimate /> : null}
                  </span>
                  <Coded text={part.described.ratings[index] ?? ""} />
                </span>,
              ];
              if (!sourced) return cells;
              return [
                ...cells,
                url === undefined ? null : (
                  <a className="underline hover:text-brand" href={url} key="source" rel="noopener" target="_blank">
                    Datasheet
                  </a>
                ),
              ];
            })}
          />
        </Section>
      )}

      <Sources record={record} values={part.card.values} />

      {record.notSimulated.length === 0 && part.card.inner.length === 0 ? null : (
        <Section title="Not simulated">
          {record.notSimulated.length === 0 ? null : (
            <ul className="grid gap-3">
              {record.notSimulated.map((entry) => (
                <li key={entry.what}>
                  <details>
                    <summary className="cursor-pointer font-medium">{entry.what}</summary>
                    <p className="mt-1 text-muted-foreground">{entry.why}</p>
                  </details>
                </li>
              ))}
            </ul>
          )}
          {part.card.inner.length === 0 ? null : (
            <div className={record.notSimulated.length === 0 ? undefined : "mt-3"}>
              <InnerNoteList inner={part.card.inner} />
            </div>
          )}
        </Section>
      )}

      {children.length === 0 ? null : (
        <Section title="Built from">
          <ul className="grid gap-1 sm:grid-cols-2">
            {[...new Set(children)].map((name) => (
              <li key={name}>
                <a className="underline hover:text-brand" href={links[name]?.href ?? at.part(name)}>
                  {links[name]?.title ?? name}
                </a>
              </li>
            ))}
          </ul>
        </Section>
      )}

      {docs === undefined || docs.length === 0 ? null : (
        <Section title="Docs">
          <ul className="grid gap-1">
            {docs.map((doc) => (
              <li key={doc.name}>
                {doc.url === undefined ? (
                  doc.name
                ) : (
                  <a className="underline hover:text-brand" href={doc.url} rel="noopener" target="_blank">
                    {doc.name}
                  </a>
                )}
              </li>
            ))}
          </ul>
        </Section>
      )}

      {record.buy === undefined ? null : (
        <Section title="Where to buy">
          <Table
            head={["Seller", "Checked"]}
            rows={record.buy.map((entry) => [
              <a className="underline hover:text-brand" href={entry.url} key="seller" rel="noopener" target="_blank">
                {entry.seller}
              </a>,
              <span className="font-mono text-muted-foreground" key="checked">
                {entry.checked}
              </span>,
            ])}
          />
        </Section>
      )}

      <LicenseBox expression={record.license}>
        <Files expression={record.license} files={record.files} />
      </LicenseBox>
    </article>
  );
}
