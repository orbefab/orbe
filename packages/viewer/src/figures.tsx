/** Text whose digits all have one width, so a value that runs does not shake. In the brand's type
 * that setting also widens dots and commas, so only the digits have it. */
export function Figures({ children }: { children: string }) {
  return children.split(/(\d+)/).map((part, k) =>
    k % 2 === 0 ? (
      part
    ) : (
      <span className="tabular-nums" key={k}>
        {part}
      </span>
    ),
  );
}
