import type { ReactNode } from "react";
import { size } from "../format";
import { at } from "../paths";
import type { FileEntry } from "../records";
import { Fold, LINK, Table } from "./layout";

/** Every file of a record, each as a download. The license column stays when a file's license
 * differs from the box's expression. */
export function Files({ files, expression }: { files: readonly FileEntry[]; expression: string }) {
  const showLicense = files.some((file) => file.license !== expression);
  return (
    <Table
      bare
      head={showLicense ? ["File", "Size", "License"] : ["File", "Size"]}
      rows={files.map((file) => {
        const cells = [
          <a className={LINK} download={file.path.split("/").pop()} href={at.file(file.sha256)} key="path">
            <code className="wrap-anywhere text-[0.88em]">{file.path}</code>
          </a>,
          <span className="whitespace-nowrap text-muted-foreground" key="size">
            {size(file.bytes)}
          </span>,
        ];
        if (showLicense) cells.push(<span key="license">{file.license}</span>);
        return cells;
      })}
    />
  );
}

/** The closed fold of a page's files, under their license. Parts show the SPDX expression in the
 * summary. Blocks pass a shorter one and show the full expression once opened. A link to `#files`
 * opens it. */
export function LicenseBox({ expression, summary, children }: { expression: string; summary?: string; children: ReactNode }) {
  const heading = summary ?? expression;
  return (
    <Fold data-testid="license-files" flush side={heading} title="Files and license">
      <div className="scroll-mt-20" id="files">
        {heading === expression ? null : (
          <p className="wrap-anywhere border-b px-5 py-3 text-[15px] text-muted-foreground" data-testid="license-expression">
            {expression}
          </p>
        )}
        {children}
      </div>
    </Fold>
  );
}
