// Generated from a prepared pql query (pql-prepare). Do not edit.

import { pqlQuery, type PqlTypedQuery } from "psio/pql-runtime";

/** The variables of the query: what `request` takes. */
export interface SnapshotVariables {
  /** `$owner: AccountNumber!` */
  owner: {
    value: bigint | number;
  };
  /** `$zone: String!` */
  zone: string;
  /** `$label: String!` */
  label: string;
}

/** The data of the answer: what `read` gives as `data`. */
export interface SnapshotData {
  snapshot: {
    serial: number;
    primary: string;
    secondary: string;
    mailbox: string;
    ttl: number;
    recordTtl: number;
    records: {
      kind: string;
      value: string;
    }[];
  } | null;
}

/** The prepared query as `pqlQuery` takes it (for a page that reads scalars of its own: `pqlQuery(snapshotArtifact, { scalars })`). */
export const snapshotArtifact =
  "cHFsYQEyAAAAcAEAAw8AAAAAMAoAAAMBBwKLAAABAAIAAwAEAAUABhACAAAAAQABAAAAAQAAAAEAAAAzbsH6YXN4bMICAAB7ImsiOlsic25hcHNob3QiLCJzZXJpYWwiLCJwcmltYXJ5Iiwic2Vjb25kYXJ5IiwibWFpbGJveCIsInR0bCIsInJlY29yZFR0bCIsInJlY29yZHMiLCJraW5kIiwidmFsdWUiXSwidSI6WzAsNSw2LDcsOCw5LDEwLDExLDEzLDE0XSwicCI6WzEsNjYsMSwxMTUsMSwxMjIsMSwxMzAsMSwxNDAsMSwxNDgsMSwxNTIsMSwxNjIsMSwxNzIsMSwxNzddLCJ2IjpbWyJvd25lciIsMSw5LDhdLFsiem9uZSIsMSw0LC0xXSxbImxhYmVsIiwxLDQsLTFdXSwibiI6W3siayI6InIiLCJ3Ijo0LCJtIjpbWyJzbmFwc2hvdCIsMSwtMSwxXV0sImgiOjF9LHsiayI6Im8iLCJ0IjoyfSx7ImsiOiJyIiwidyI6NCwibSI6W1sic2VyaWFsIiwzLDQsMF0sWyJwcmltYXJ5Iiw0LC0xLDBdLFsic2Vjb25kYXJ5Iiw0LC0xLDBdLFsibWFpbGJveCIsNCwtMSwwXSxbInR0bCIsMyw0LDBdLFsicmVjb3JkVHRsIiwzLDQsMF0sWyJyZWNvcmRzIiw1LC0xLDBdXSwiaCI6MX0seyJrIjoiaSIsInMiOjR9LHsiayI6InMifSx7ImsiOiJsIiwidCI6NiwidyI6NCwiZiI6LTF9LHsiayI6InIiLCJ3Ijo0LCJtIjpbWyJraW5kIiw0LC0xLDBdLFsidmFsdWUiLDQsLTEsMF1dLCJoIjoxfSx7ImsiOiJyIiwidyI6MSwibSI6W1sidmFsdWUiLDgsOCwwXV19LHsiayI6ImkiLCJzIjo4fSx7ImsiOiJjIiwiaSI6IkFjY291bnROdW1iZXIiLCJ0Ijo3fV0sImQiOjAsImgiOjM3NzI3MjY2NzZ9";

/**
 * The query, prepared:
 *
 *     query($owner: AccountNumber!, $zone: String!, $label: String!) { snapshot(owner:$owner,zone:$zone,label:$label) { serial primary secondary mailbox ttl recordTtl records { kind value } } }
 */
export const snapshotQuery: PqlTypedQuery<SnapshotVariables, SnapshotData> = /* @__PURE__ */ pqlQuery(snapshotArtifact);
