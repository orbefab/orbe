import { cn, FOCUS } from "@orbe/brand/classes";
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
import { CARD, CARD_LINK, CliComing, Crumb, Fold, Install, Lead, LINK, PageTitle, ROWS, Section, Table } from "./layout";

export interface PartView {
  readonly item: Item<PartRecord>;
  readonly links: Readonly<Record<string, Linked>>;
  readonly use: PartUse;
  readonly where: string;
  /** Its picture, drawn ahead of time from its 3D model, or null when it has none. */
  readonly picture: string | null;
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
      <code className="text-[0.88em]" key={index}>
        {run}
      </code>
    ) : (
      run
    ),
  );
}

/** A name as the files write it. It breaks where a phone needs it to. */
function Name({ text }: { text: string }) {
  return <code className="wrap-anywhere text-[0.88em]">{text}</code>;
}

/** The mark after a value the sheet does not give. */
function Estimate() {
  return (
    <>
      {" "}
      <abbr className="text-[15px] text-muted-foreground no-underline" data-testid="estimate" title="estimate: the sheet does not give this value">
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
          <a className={LINK} href={url} rel="noopener" target="_blank">
            {doc}
          </a>
        )}
        <span className="ml-2 text-[15px] text-muted-foreground">{basis.replaceAll("_", " ")}</span>
        <span className="mt-1 block text-muted-foreground">{where}</span>
      </span>
    );
  }
  const [label, note] = "estimate" in source ? ["Estimate", source.estimate.note] : ["Closed form", source.closed_form.note];
  return (
    <span>
      <span className="text-[15px] text-muted-foreground">{label}</span>
      <span className="mt-1 block text-muted-foreground">{note}</span>
    </span>
  );
}

function ValueCell({ value }: { value: PartValue }) {
  return (
    <span className="whitespace-nowrap">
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
          <Name key="path" text={value.path} />,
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
      <div className={ROWS}>
        <Fold data-testid="sources" flush title={sourcesTitle(listed.length, estimates)}>
          <Table
            bare
            head={["Name", "Value", "Source"]}
            rows={listed.map((value) => [
              <Name key="path" text={value.path} />,
              <ValueCell key="value" value={value} />,
              <SourceText docs={record.docs} key="source" source={value.source} />,
            ])}
          />
        </Fold>
      </div>
    </Section>
  );
}

function sourcesTitle(count: number, estimates: number): string {
  if (count === 1) return `Where its one value comes from${estimates === 0 ? "" : ", an estimate"}`;
  const estimated = estimates === 0 ? "" : estimates === 1 ? ", one of them an estimate" : `, ${estimates} of them estimates`;
  return `Where each of ${count} values comes from${estimated}`;
}

/** The title of each note of each part inside this one, closed until opened. */
function InnerNoteList({ inner }: { inner: readonly InnerNotes[] }) {
  const count = inner.reduce((sum, child) => sum + child.notes.length, 0);
  return (
    <Fold data-testid="inner-notes" title={`${count} ${count === 1 ? "note" : "notes"} on the parts inside`}>
      <ul className="grid gap-3">
        {inner.map((child) => (
          <li key={child.id}>
            <a className={cn(LINK, "text-foreground")} href={at.part(child.id)}>
              {child.title}
            </a>
            <ul className="mt-1 grid gap-1">
              {child.notes.map((what) => (
                <li key={what}>{what}</li>
              ))}
            </ul>
          </li>
        ))}
      </ul>
    </Fold>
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
    <dl className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-6 gap-y-1.5 text-base">
      {pins.length === 0 ? null : (
        <>
          <dt className="text-muted-foreground">Pins</dt>
          <dd>{pinNames(pins)}</dd>
        </>
      )}
      {place === undefined ? null : (
        <>
          <dt className="text-muted-foreground">{ratingName(place.label)}</dt>
          <dd>
            {place.href === undefined ? (
              place.value
            ) : (
              <a className={LINK} href={place.href}>
                {place.value}
              </a>
            )}
          </dd>
        </>
      )}
    </dl>
  );
}

/** How many of a part's Blocks show before the rest fold. */
const FIRST_BLOCKS = 3;

function BlockList({ blocks }: { blocks: PartUse["blocks"] }) {
  const card = (block: PartUse["blocks"][number]) => (
    <li key={block.id}>
      <a className={cn(CARD_LINK, "block h-full px-5 py-4")} href={block.href}>
        <span className="font-semibold leading-[1.3]">{block.title}</span>
        {block.refs.map((ref) => (
          <span className="mt-1 block text-[15px] text-muted-foreground" key={ref.ref}>
            {[ref.ref, ...ref.values].join(", ")}
          </span>
        ))}
      </a>
    </li>
  );
  const list = "grid gap-3 sm:grid-cols-2 lg:grid-cols-3 lg:gap-3.5";
  const rest = blocks.slice(FIRST_BLOCKS);
  return (
    <div data-testid="used-in">
      <ul className={list}>{blocks.slice(0, FIRST_BLOCKS).map(card)}</ul>
      {rest.length === 0 ? null : (
        <details className="group/all mt-3 lg:mt-3.5">
          <summary
            className={cn(
              "w-max cursor-pointer list-none rounded-full px-5 py-[9px] font-semibold text-base shadow-[inset_0_0_0_1.5px_currentColor] hover:bg-foreground/8 group-open/all:hidden [&::-webkit-details-marker]:hidden",
              FOCUS,
            )}
          >
            Show all {blocks.length}
          </summary>
          <ul className={list}>{rest.map(card)}</ul>
        </details>
      )}
    </div>
  );
}

function UsedIn({ part }: { part: PartView }) {
  const { use } = part;
  const blocks =
    use.blocks.length === 0 ? null : (
      <Section id="used" title="Used in Blocks">
        <BlockList blocks={use.blocks} />
      </Section>
    );
  const boards =
    use.boards.length > 0 ? (
      <Section id="boards" title="On boards">
        <ul className="grid gap-1" data-testid="on-boards">
          {use.boards.map((board) => (
            <li key={board.id}>
              On the{" "}
              <a className={LINK} href={board.href}>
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
              <a className={LINK} href={parent.href}>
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
  return <h2 className="font-semibold leading-[1.3]">{children}</h2>;
}

function Pins({ pins }: { pins: readonly Pin[] }) {
  if (pins.length === 0) return null;
  const reaches = pins.some((pin) => (pin.refs?.length ?? 0) > 0);
  if (reaches) {
    return (
      <Section title="Pins">
        <ul className={cn(CARD, "grid grid-cols-[repeat(auto-fill,minmax(84px,1fr))] gap-x-4 gap-y-1.5 px-5 py-4 font-medium font-mono text-[15px]")}>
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
          <Name key="name" text={pin.name} />,
          <span className="text-muted-foreground" key="at">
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
      <Crumb group={{ href: at.part(record.name), label: record.name }} list={{ href: at.parts, label: "Parts" }} />
      <PageTitle>{record.title}</PageTitle>
      {record.description === undefined ? null : <Lead>{record.description}</Lead>}
      {record.categories === undefined ? null : (
        <p className="mt-4 flex flex-wrap gap-2 text-[14.5px]">
          {record.categories.map((tag) => (
            <a
              className={cn("rounded-full bg-secondary px-3 py-[3px] text-muted-foreground hover:text-foreground", FOCUS)}
              href={`${at.parts}?q=${encodeURIComponent(tag)}`}
              key={tag}
            >
              {tag}
            </a>
          ))}
        </p>
      )}

      <div className="mt-6 grid grid-cols-[minmax(0,1fr)] items-start gap-7 lg:mt-7 lg:grid-cols-[minmax(0,3fr)_minmax(0,2fr)] lg:gap-10">
        <div className="min-w-0">
          <PartModel picture={part.picture} shown={part.shown} url={at.partView(record.name)} />
        </div>
        <div className="grid min-w-0 grid-cols-[minmax(0,1fr)] gap-7">
          <div>
            <Label>Add it yourself</Label>
            <div className="mt-2.5">{__ORBE_SITE_INSTALL__ ? <Install line={`orbe add ${record.name}`} /> : <CliComing />}</div>
          </div>
          {showGlance ? (
            <div>
              <Label>At a glance</Label>
              <div className="mt-2.5">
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
          <p className="max-w-[760px] text-muted-foreground">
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
              <Name key="name" text={param.name} />,
              <span key="takes">
                <Coded text={part.described.params[index] ?? ""} />
                {param.choices?.map((choice) => (
                  <span className="mt-1 flex items-center gap-2 text-[15px] text-muted-foreground" key={choice.name}>
                    {choice.tint === undefined ? null : (
                      <span className="inline-block size-3 rounded-full border border-muted-foreground/50" style={{ background: choice.tint }} />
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
                  <span className="whitespace-nowrap">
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
                  <a className={LINK} href={url} key="source" rel="noopener" target="_blank">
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
          <div className={ROWS}>
            {record.notSimulated.map((entry) => (
              <Fold key={entry.what} title={entry.what}>
                <p className="max-w-[760px]">{entry.why}</p>
              </Fold>
            ))}
            {part.card.inner.length === 0 ? null : <InnerNoteList inner={part.card.inner} />}
          </div>
        </Section>
      )}

      {children.length === 0 ? null : (
        <Section title="Built from">
          <ul className="grid gap-1 sm:grid-cols-2">
            {[...new Set(children)].map((name) => (
              <li key={name}>
                <a className={LINK} href={links[name]?.href ?? at.part(name)}>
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
                  <a className={LINK} href={doc.url} rel="noopener" target="_blank">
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
              <a className={LINK} href={entry.url} key="seller" rel="noopener" target="_blank">
                {entry.seller}
              </a>,
              <span className="text-muted-foreground" key="checked">
                {entry.checked}
              </span>,
            ])}
          />
        </Section>
      )}

      <div className={cn(ROWS, "mt-11 lg:mt-[60px]")}>
        <LicenseBox expression={record.license}>
          <Files expression={record.license} files={record.files} />
        </LicenseBox>
      </div>
    </article>
  );
}
